import { fork } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { discoverCases } from "./cases.mjs";

const TOOLS = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(TOOLS, "../..");
const VENDOR = join(ROOT, "third_party/chromium-extension-tests");
const API_TEST = join(VENDOR, "api_test");
const APITEST = join(VENDOR, "apitest");
const WORKER = process.env.TINYBROWSER_EXTENSION_TEST_WORKER ?? join(TOOLS, "worker.mjs");
const STATUSES = [
  "PASS",
  "FAIL",
  "TIMEOUT",
  "CRASH",
  "MANIFEST_V2",
  "NO_BACKGROUND",
  "HARNESS_UNSUPPORTED",
  "MISSING_API",
  "HARNESS_FAILURE",
];

const activeWorkers = new Set();
let temporaryRoot = null;

function parsePositiveInteger(raw, name) {
  const value = Number(raw);
  if (!Number.isInteger(value) || value < 1) throw new Error(`${name} must be a positive integer`);
  return value;
}

function parseArguments(args) {
  const options = {
    all: false,
    jobs: null,
    list: false,
    patterns: [],
    timeoutMs: 15_000,
  };
  for (const argument of args) {
    if (argument === "--all") options.all = true;
    else if (argument === "--list") options.list = true;
    else if (argument.startsWith("--jobs=")) {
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

function globPattern(pattern) {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`^${escaped.replaceAll("*", ".*")}$`);
}

function selectCases(cases, options) {
  if (options.all && options.patterns.length === 0) return cases;
  if (options.patterns.length === 0) throw new Error("pass test path patterns or --all");
  const matchers = options.patterns.map(globPattern);
  const selected = cases.filter((test) => matchers.some((matcher) => matcher.test(test.id)));
  if (selected.length === 0) throw new Error(`no extension tests matched: ${options.patterns.join(", ")}`);
  return selected;
}

function stripComments(source) {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/(^|[^:"'`])\/\/[^\n]*/g, "$1");
}

function manifestFacts(directory) {
  const path = join(directory, "manifest.json");
  if (!existsSync(path)) return null;
  const source = stripComments(readFileSync(path, "utf8"));
  const version = /"manifest_version"\s*:\s*(\d+)/.exec(source);
  return {
    background: /"background"\s*:/.test(source),
    version: version ? Number(version[1]) : null,
  };
}

function filesBelow(directory) {
  const files = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) files.push(...filesBelow(path));
    else if (entry.isFile() && /\.(?:js|html?)$/i.test(entry.name)) files.push(path);
  }
  return files;
}

function hasTestEntryPoint(directory) {
  return filesBelow(directory).some((file) =>
    /chrome\.test\.(?:runTests|notifyPass|notifyFail)\b/.test(readFileSync(file, "utf8")),
  );
}

function usesServiceWorker(directory) {
  return filesBelow(directory).some((file) =>
    /navigator\.serviceWorker|serviceWorker\.register\s*\(/.test(readFileSync(file, "utf8")),
  );
}

function apiName(test) {
  if (test.dir !== null) return test.dir.split("/")[0];
  const file = test.file.slice(test.file.lastIndexOf("/") + 1);
  return file.replace(/_apitest\.cc$/i, "").replace(/\.cc$/i, "");
}

function classify(test) {
  const api = apiName(test);
  const withApi = { ...test, api };
  if (test.unsupported !== null) {
    return { ...withApi, status: "HARNESS_UNSUPPORTED", message: test.unsupported };
  }
  if (test.dir === null) {
    return { ...withApi, status: "HARNESS_UNSUPPORTED", message: "no extension directory literal" };
  }
  if (test.options.load_as_component === true) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: "load_as_component requires the component extension loader",
    };
  }
  const extensionRoot = join(API_TEST, test.dir);
  if (!existsSync(extensionRoot) || !statSync(extensionRoot).isDirectory()) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: `test data directory is missing: ${test.dir}`,
    };
  }
  const manifest = manifestFacts(extensionRoot);
  if (manifest === null) {
    return { ...withApi, status: "HARNESS_UNSUPPORTED", message: "the extension has no manifest.json" };
  }
  if (manifest.version === 2) {
    return { ...withApi, status: "MANIFEST_V2", message: "the extension uses manifest version 2" };
  }
  if (manifest.version !== 3) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: `unsupported manifest version: ${manifest.version ?? "missing"}`,
    };
  }
  const extensionUrl = test.options.extension_url ?? null;
  const pageUrl = test.options.page_url ?? null;
  if (pageUrl !== null) {
    return {
      ...withApi,
      status: manifest.background ? "NO_BACKGROUND" : "HARNESS_UNSUPPORTED",
      message: manifest.background
        ? "page_url cases expect the background service worker to report results"
        : "page_url cases have no extension context to report results",
    };
  }
  if (manifest.background) {
    return {
      ...withApi,
      status: "NO_BACKGROUND",
      message: "the test needs background service-worker script execution",
    };
  }
  if (extensionUrl === null) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: "RunExtensionTest has no extension_url to drive",
    };
  }
  const target = join(extensionRoot, extensionUrl.split(/[?#]/, 1)[0]);
  if (!existsSync(target)) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: `extension_url does not exist: ${extensionUrl}`,
    };
  }
  if (usesServiceWorker(extensionRoot)) {
    return {
      ...withApi,
      status: "NO_BACKGROUND",
      message: "the test registers a service worker to run its assertions",
    };
  }
  if (!hasTestEntryPoint(extensionRoot)) {
    return {
      ...withApi,
      status: "HARNESS_UNSUPPORTED",
      message: "the extension never calls chrome.test.runTests or notifies a result",
    };
  }
  return {
    ...withApi,
    extensionRoot,
    extensionUrl,
    status: "RUN",
  };
}

const MISSING_NAMESPACE =
  /(?:chrome|browser)\.([A-Za-z_$][\w$]*) is (?:not defined|undefined)/;
const MISSING_MEMBER =
  /cannot read propert(?:y|ies) (?:'([^']+)'(?: of| from) undefined|of undefined \(reading '([^']+)'\))/i;
const NOT_A_FUNCTION = /\bnot a function\b/i;
const TYPE_ERROR = /\bTypeError\b/;

function classifyResult(result) {
  if (result.status !== "FAIL") return result;
  const text = [result.message, result.detail].filter(Boolean).join("\n");
  const missing = MISSING_NAMESPACE.exec(text);
  if (missing !== null) {
    return {
      ...result,
      status: "MISSING_API",
      message: `the extension uses chrome.${missing[1]}, which is not exposed`,
    };
  }
  const member = MISSING_MEMBER.exec(text);
  if (member !== null) {
    return {
      ...result,
      status: "MISSING_API",
      message: `the test read ${member[1] ?? member[2]} from an undefined chrome.* object`,
    };
  }
  if (NOT_A_FUNCTION.test(text)) {
    return {
      ...result,
      status: "MISSING_API",
      message: "the test called a chrome.* function that is not exposed",
    };
  }
  if (TYPE_ERROR.test(text)) {
    return {
      ...result,
      status: "MISSING_API",
      message: "the test threw a TypeError, which usually means a chrome.* member is missing",
    };
  }
  return result;
}

function killWorker(worker) {
  if (worker.pid === undefined) return;
  for (const target of [-worker.pid, worker.pid]) {
    try {
      process.kill(target, "SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH" && error.code !== "EPERM") {
        console.error(`cannot signal ${target}: ${error.message}`);
      }
    }
  }
}

function runOne(test, input) {
  return new Promise((resolveResult) => {
    const worker = fork(WORKER, [], {
      detached: true,
      env: {
        ...process.env,
        TINYBROWSER_EXTENSION_TEST_INPUT: JSON.stringify({
          binary: input.binary,
          customArg: test.options.custom_arg ?? null,
          extensionRoot: test.extensionRoot,
          extensionUrl: test.extensionUrl,
          id: test.id,
          protocolTimeout: Math.max(100, Math.floor(input.timeoutMs * 0.8)),
          resolve: test.options.resolve ?? [],
          responses: input.responses,
          testDataRoot: API_TEST,
          testRoot: API_TEST,
          timeoutMs: Math.max(100, input.timeoutMs - 200),
        }),
        TMPDIR: input.temporaryRoot,
      },
      stdio: ["ignore", "pipe", "pipe", "ipc"],
    });
    activeWorkers.add(worker);
    let stderr = "";
    worker.stderr.on("data", (chunk) => {
      stderr = (stderr + chunk).slice(-4_000);
    });
    worker.stdout.resume();
    let finished = false;
    const timer = setTimeout(() => {
      finish({
        api: test.api,
        dir: test.dir,
        id: test.id,
        message: `${test.id} exceeded ${input.timeoutMs} ms`,
        status: "TIMEOUT",
      });
    }, input.timeoutMs);

    function describe(message) {
      const tail = stderr.trim().replaceAll(/\s+/g, " ").slice(-500);
      return tail ? `${message} (worker stderr: ${tail})` : message;
    }

    function finish(result) {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      activeWorkers.delete(worker);
      killWorker(worker);
      resolveResult(classifyResult({ api: test.api, dir: test.dir, ...result }));
    }

    worker.once("message", (message) => {
      if (message?.type === "result" && message.result?.id === test.id) {
        finish(message.result);
      } else {
        finish({ id: test.id, message: describe("worker returned an invalid result"), status: "CRASH" });
      }
    });
    worker.once("error", (error) => {
      finish({ id: test.id, message: describe(error.stack ?? String(error)), status: "CRASH" });
    });
    worker.once("exit", (code, signal) => {
      finish({
        id: test.id,
        message: describe(`worker exited before reporting (code=${code}, signal=${signal})`),
        status: "CRASH",
      });
    });
  });
}

async function runWorkers(tests, jobs, input) {
  const results = new Array(tests.length);
  let next = 0;
  async function worker() {
    while (next < tests.length) {
      const index = next++;
      const result = await runOne(tests[index], input);
      results[index] = result;
      const detail = result.status === "PASS" ? "" : ` ${result.message ?? ""}`;
      console.log(`${result.status.padEnd(20)} ${result.id}${detail}`.trimEnd());
    }
  }
  await Promise.all(Array.from({ length: Math.min(jobs, tests.length) }, worker));
  return results;
}

function printHarnessHistogram(classified) {
  const counts = new Map();
  for (const test of classified) {
    if (test.status !== "HARNESS_UNSUPPORTED") continue;
    const key = test.offending ?? test.message;
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  if (counts.size === 0) return;
  const rows = [...counts].sort((left, right) => right[1] - left[1]);
  console.log("\nHARNESS_UNSUPPORTED statements (top 30)");
  for (const [statement, count] of rows.slice(0, 30)) {
    console.log(`${String(count).padStart(5)} ${statement}`);
  }
  if (rows.length > 30) console.log(`      ... ${rows.length - 30} more statements`);
}

function printSummary(results) {
  const apis = [...new Set(results.map((result) => result.api))].sort();
  const counts = new Map();
  for (const result of results) {
    const row = counts.get(result.api) ?? new Map();
    row.set(result.status, (row.get(result.status) ?? 0) + 1);
    counts.set(result.api, row);
  }
  const statuses = STATUSES.filter((status) => results.some((result) => result.status === status));
  const width = Math.max(8, ...apis.map((api) => api.length));
  console.log("\nExtension API summary");
  console.log(`${"API".padEnd(width)} ${statuses.map((status) => status.padStart(18)).join(" ")}`);
  for (const api of apis) {
    const row = counts.get(api);
    console.log(
      `${api.padEnd(width)} ${statuses
        .map((status) => String(row.get(status) ?? 0).padStart(18))
        .join(" ")}`,
    );
  }
  const totals = new Map();
  for (const result of results) totals.set(result.status, (totals.get(result.status) ?? 0) + 1);
  console.log("\nTotals");
  for (const [status, count] of [...totals].sort()) console.log(`${status.padEnd(20)} ${count}`);
  const passed = results.filter((result) => result.status === "PASS").map((result) => result.id);
  console.log(`\nPASS (${passed.length})`);
  for (const id of passed) console.log(id);
}

async function main() {
  const options = parseArguments(process.argv.slice(2));
  const cases = discoverCases(APITEST);
  const selected = selectCases(cases, options);
  const classified = selected.map(classify);
  if (options.list) {
    for (const test of classified) {
      const detail = test.status === "RUN" ? "" : ` [${test.status}]`;
      console.log(`${test.id}${detail}`);
    }
    printHarnessHistogram(classified);
    return;
  }

  const binary = process.env.TINYBROWSER_BINARY;
  if (!binary) throw new Error("TINYBROWSER_BINARY is not set; run ./tools/extension-tests/run");
  const runnable = classified.filter((test) => test.status === "RUN");
  console.log(
    `Running ${runnable.length} of ${classified.length} Chromium extension API tests using ${options.jobs} worker(s)`,
  );
  temporaryRoot = join(ROOT, "target/extension-test-tmp");
  rmSync(temporaryRoot, { recursive: true, force: true });
  mkdirSync(temporaryRoot, { recursive: true });
  try {
    const results = await runWorkers(runnable, options.jobs, {
      binary,
      responses: {},
      temporaryRoot,
      timeoutMs: options.timeoutMs,
    });
    const skipped = classified
      .filter((test) => test.status !== "RUN")
      .map((test) => ({
        api: test.api,
        dir: test.dir,
        id: test.id,
        message: test.message,
        status: test.status,
      }));
    const all = [...skipped, ...results].sort((left, right) => left.id.localeCompare(right.id));
    printHarnessHistogram(classified);
    printSummary(all);
    const resultsFile =
      process.env.TINYBROWSER_EXTENSION_TEST_RESULTS ?? join(ROOT, "target/extension-test-results.json");
    writeFileSync(resultsFile, `${JSON.stringify(all, null, 2)}\n`);
    if (all.some((result) => result.status !== "PASS")) process.exitCode = 1;
  } finally {
    rmSync(temporaryRoot, { recursive: true, force: true });
  }
}

for (const [signal, exitCode] of [["SIGINT", 130], ["SIGTERM", 143]]) {
  process.once(signal, () => {
    for (const worker of activeWorkers) killWorker(worker);
    if (temporaryRoot) rmSync(temporaryRoot, { recursive: true, force: true });
    process.exit(exitCode);
  });
}

await main();
