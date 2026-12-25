import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { readdir } from "node:fs/promises";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

import {
  forkWorker,
  globPattern,
  installSignalHandlers,
  parsePositiveInteger,
  runWorkers,
  superviseWorker,
} from "../lib/test-runner.mjs";

const TOOLS = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(TOOLS, "../..");
const WORKER = process.env.TINYBROWSER_CDP_WORKER ?? join(TOOLS, "worker.mjs");
const VENDOR = join(ROOT, "third_party/blink-cdp");
const CORPORA = [
  {
    name: "plain",
    root: join(VENDOR, "inspector-protocol"),
  },
  {
    name: "http",
    root: join(VENDOR, "http-inspector-protocol"),
  },
];

let temporaryRoot = null;

function parseArguments(args) {
  const options = {
    all: false,
    binary: null,
    jobs: null,
    list: false,
    out: null,
    patterns: [],
    timeoutMs: 3_000,
    verbose: false,
  };
  const valueFor = (argument, name, index) => {
    if (argument.startsWith(`${name}=`)) {
      const value = argument.slice(name.length + 1);
      if (!value) throw new Error(`${name} needs a value`);
      return { value, index };
    }
    const next = args[index + 1];
    if (next === undefined || next.startsWith("-")) {
      throw new Error(`${name} needs a value`);
    }
    return { value: next, index: index + 1 };
  };
  for (let index = 0; index < args.length; index += 1) {
    const argument = args[index];
    if (argument === "--all") options.all = true;
    else if (argument === "--list") options.list = true;
    else if (argument === "--verbose") options.verbose = true;
    else if (argument === "--out" || argument.startsWith("--out=")) {
      const parsed = valueFor(argument, "--out", index);
      options.out = parsed.value;
      index = parsed.index;
    } else if (argument === "--binary" || argument.startsWith("--binary=")) {
      const parsed = valueFor(argument, "--binary", index);
      options.binary = parsed.value;
      index = parsed.index;
    } else if (argument.startsWith("--jobs=")) {
      options.jobs = parsePositiveInteger(argument.slice("--jobs=".length), "--jobs");
    } else if (argument.startsWith("--timeout=")) {
      options.timeoutMs = parsePositiveInteger(argument.slice("--timeout=".length), "--timeout");
    } else if (argument.startsWith("-")) {
      throw new Error(`unknown option: ${argument}`);
    } else {
      options.patterns.push(argument);
    }
  }
  options.jobs ??= options.all ? 4 : 1;
  return options;
}

async function filesBelow(directory) {
  const files = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) files.push(...await filesBelow(path));
    else if (entry.isFile()) files.push(path);
  }
  return files;
}

async function discoverTests() {
  const tests = [];
  for (const corpus of CORPORA) {
    for (const expectedFile of await filesBelow(corpus.root)) {
      if (!expectedFile.endsWith("-expected.txt")) continue;
      const testFile = expectedFile.slice(0, -"-expected.txt".length) + ".js";
      if (!existsSync(testFile)) continue;
      const path = relative(corpus.root, testFile).split(sep).join("/");
      tests.push({
        corpus,
        expectedFile,
        id: `${corpus.name}/${path}`,
        path,
        testFile,
      });
    }
  }
  return tests.sort((left, right) => left.id.localeCompare(right.id));
}

const ABSOLUTE_URL = /(?:https?|wss?):\/\/[^\s'"`\\<>]+/g;
const DOCUMENTATION_HOSTS = new Set([
  "bugs.webkit.org",
  "chromium-review.googlesource.com",
  "crbug.com",
  "developer.mozilla.org",
  "drafts.csswg.org",
  "github.com",
  "html.spec.whatwg.org",
  "issues.chromium.org",
  "source.chromium.org",
  "tc39.es",
  "w3c.github.io",
  "webkit.org",
  "www.w3.org",
]);

function stripComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/(^|[^:\\])\/\/[^\n]*/gm, "$1");
}

const HTML_REFERENCE = /['"`]([^'"`\s]*\.html[^'"`\s]*)['"`]/g;

function referencedHTML(test, source) {
  const files = new Set();
  for (const match of source.matchAll(HTML_REFERENCE)) {
    const raw = match[1];
    if (/^(?:https?:|\/\/)/.test(raw)) continue;
    let path;
    try {
      path = decodeURIComponent(raw.split(/[?#]/, 1)[0]);
    } catch {
      continue;
    }
    const file = resolve(dirname(test.testFile), path);
    if (file.startsWith(`${test.corpus.root}${sep}`) && existsSync(file)) files.add(file);
  }
  return files;
}

function blockedURL(test) {
  const source = stripComments(readFileSync(test.testFile, "utf8"));
  const sources = [source];
  for (const file of referencedHTML(test, source)) {
    sources.push(stripComments(readFileSync(file, "utf8")));
  }
  for (const content of sources) {
    for (const match of content.matchAll(ABSOLUTE_URL)) {
      let url;
      try {
        url = new URL(match[0]);
      } catch {
        continue;
      }
      if (!DOCUMENTATION_HOSTS.has(url.hostname)) return match[0];
    }
  }
  return null;
}

function selectTests(tests, options) {
  if (options.all && options.patterns.length === 0) return tests;
  if (options.patterns.length === 0) {
    throw new Error("pass test path patterns or --all");
  }
  const patterns = options.patterns;
  const matchers = patterns.map(globPattern);
  const selected = tests.filter((test) => matchers.some((matcher) => matcher.test(test.id)));
  if (selected.length === 0) throw new Error(`no CDP tests matched: ${patterns.join(", ")}`);
  return selected;
}

function runOne(test, input) {
  const blocked = blockedURL(test);
  if (blocked) {
    return Promise.resolve({
      id: test.id,
      message: `requires Chromium's fixed-port test servers (${blocked})`,
      status: "MISSING_FIXTURE",
    });
  }
  const worker = forkWorker(WORKER, {
    inputVariable: "TINYBROWSER_CDP_WORKER_INPUT",
    input: {
      all: input.all,
      binary: input.binary,
      corpus: test.corpus,
      expectedFile: test.expectedFile,
      id: test.id,
      deadline: Date.now() + Math.floor(input.timeoutMs * 0.9),
      testFile: test.testFile,
      testPath: test.path,
    },
    temporaryRoot: input.temporaryRoot,
    execArgv: ["--experimental-vm-modules"],
  });
  return superviseWorker(worker, {
    expectedId: test.id,
    timeoutMs: input.timeoutMs,
    timeoutResult: {
      id: test.id,
      message: `${test.id} exceeded ${input.timeoutMs} ms`,
      status: "TIMEOUT",
    },
  });
}

function printDetails(results, verbose) {
  const counts = new Map();
  for (const result of results) counts.set(result.status, (counts.get(result.status) ?? 0) + 1);
  console.log("\nCDP corpus summary");
  for (const [status, count] of [...counts].sort()) {
    console.log(`${status.padEnd(20)} ${count}`);
  }
  if (!verbose) return;
  for (const result of results) {
    if (result.status === "PASS" || result.actual === undefined) continue;
    console.log(`\n--- ${result.id}: expected`);
    console.log(result.expected);
    console.log(`\n+++ ${result.id}: actual`);
    console.log(result.actual);
  }
}

async function main() {
  const options = parseArguments(process.argv.slice(2));
  const tests = await discoverTests();
  const selected = selectTests(tests, options);
  if (options.list) {
    selected.forEach((test) => console.log(test.id));
    return;
  }

  const binary = options.binary ?? process.env.TINYBROWSER_BINARY;
  if (!binary) throw new Error("TINYBROWSER_BINARY is not set; run ./tools/cdp-tests/run");
  console.log(`Running ${selected.length} of ${tests.length} Blink CDP tests using ${options.jobs} worker(s)`);
  temporaryRoot = join(ROOT, "target/cdp-tmp");
  rmSync(temporaryRoot, { recursive: true, force: true });
  mkdirSync(temporaryRoot, { recursive: true });
  try {
    const input = {
      all: options.all,
      binary,
      temporaryRoot,
      timeoutMs: options.timeoutMs,
    };
    const results = await runWorkers(selected, options.jobs, (test) => runOne(test, input));
    printDetails(results, options.verbose);
    const resultsFile =
      options.out ?? process.env.TINYBROWSER_CDP_RESULTS ?? join(ROOT, "target/cdp-results.json");
    mkdirSync(dirname(resultsFile), { recursive: true });
    writeFileSync(resultsFile, `${JSON.stringify(results, null, 2)}\n`);
    if (results.some((result) => result.status !== "PASS")) process.exitCode = 1;
  } finally {
    rmSync(temporaryRoot, { recursive: true, force: true });
  }
}

installSignalHandlers(() => {
  if (temporaryRoot) rmSync(temporaryRoot, { recursive: true, force: true });
});

await main();
