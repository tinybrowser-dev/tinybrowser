import { readFileSync, readdirSync } from "node:fs";
import { join, relative, sep } from "node:path";

const TEST_MACRO = /IN_PROC_BROWSER_TEST(?:_F|_P)?\s*\(\s*([\w:]+)\s*,\s*(\w+)\s*\)/g;
const RUN_EXTENSION_TEST =
  /^(?:(?:ASSERT|EXPECT)_TRUE\s*\(\s*)?RunExtensionTest\s*\(([\s\S]*?)\)\s*\)?\s*(?:<<\s*[^;]+?)?;?\s*$/;
const TEST_WRAPPER = /^(?:ASSERT|EXPECT)_TRUE\s*\(\s*([\s\S]*)\s*\)$/;
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/test/result_catcher.h — ResultCatcher
const RESULT_CATCHER = /^(?:[\w:]+::)?ResultCatcher\s+[A-Za-z_]\w*(?:\s*,\s*[A-Za-z_]\w*)*$/;
// https://source.chromium.org/chromium/chromium/src/+/main:extensions/test/extension_apitest.h — SetCustomArg
const CUSTOM_ARG = /^SetCustomArg\s*\(\s*("(?:[^"\\]|\\.)*")\s*\)$/;
// https://source.chromium.org/chromium/chromium/src/+/main:net/dns/mock_host_resolver.h — AddRule
const HOST_RESOLVER =
  /^host_resolver\s*\(\s*\)\s*->\s*AddRule\s*\(\s*("(?:[^"\\]|\\.)*")\s*,\s*("(?:[^"\\]|\\.)*")\s*\)$/;
// https://source.chromium.org/chromium/chromium/src/+/main:content/public/test/browser_test_utils.h — StartEmbeddedTestServer
const START_SERVER = /^(?:StartEmbeddedTestServer\s*\(\s*\)|embedded_test_server\s*\(\s*\)\s*->\s*Start\s*\(\s*\))$/;

function filesBelow(directory) {
  const files = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) files.push(...filesBelow(path));
    else if (entry.isFile() && entry.name.endsWith(".cc")) files.push(path);
  }
  return files;
}

export function stripComments(source) {
  let output = "";
  let index = 0;
  while (index < source.length) {
    const current = source[index];
    const next = source[index + 1];
    const rawEnd = current === "R" && next === '"' ? rawStringEnd(source, index) : null;
    if (current === "/" && next === "/") {
      while (index < source.length && source[index] !== "\n") index++;
    } else if (current === "/" && next === "*") {
      index += 2;
      while (index < source.length && !(source[index] === "*" && source[index + 1] === "/")) index++;
      index += 2;
    } else if (rawEnd !== null) {
      output += source.slice(index, rawEnd);
      index = rawEnd;
    } else if (current === '"' || current === "'") {
      const quote = current;
      output += current;
      index++;
      while (index < source.length) {
        output += source[index];
        if (source[index] === "\\") {
          index++;
          if (index < source.length) output += source[index];
        } else if (source[index] === quote) {
          index++;
          break;
        }
        index++;
      }
    } else {
      output += current;
      index++;
    }
  }
  return output;
}

function rawStringEnd(source, start) {
  let index = start + 2;
  let delimiter = "";
  while (index < source.length && source[index] !== "(" && delimiter.length < 16) {
    delimiter += source[index];
    index++;
  }
  if (source[index] !== "(") return null;
  const terminator = `)${delimiter}"`;
  const end = source.indexOf(terminator, index + 1);
  return end < 0 ? null : end + terminator.length;
}

function matchingBrace(source, open) {
  let depth = 0;
  for (let index = open; index < source.length; index++) {
    if (source[index] === "{") depth++;
    else if (source[index] === "}") {
      depth--;
      if (depth === 0) return index;
    }
  }
  return -1;
}

function splitTopLevel(source) {
  const parts = [];
  let current = "";
  let depth = 0;
  let quote = null;
  for (let index = 0; index < source.length; index++) {
    const value = source[index];
    const rawEnd = value === "R" && source[index + 1] === '"' ? rawStringEnd(source, index) : null;
    if (rawEnd !== null) {
      current += source.slice(index, rawEnd);
      index = rawEnd - 1;
      continue;
    }
    if (quote !== null) {
      current += value;
      if (value === "\\") {
        current += source[++index] ?? "";
        continue;
      }
      if (value === quote) quote = null;
      continue;
    }
    if (value === '"' || value === "'") {
      quote = value;
      current += value;
      continue;
    }
    if ("([{".includes(value)) depth++;
    else if (")]}".includes(value)) depth--;
    if (value === "," && depth === 0) {
      parts.push(current.trim());
      current = "";
    } else {
      current += value;
    }
  }
  if (current.trim().length > 0) parts.push(current.trim());
  return parts;
}

function splitStatements(source) {
  const parts = [];
  let current = "";
  let depth = 0;
  let quote = null;
  for (let index = 0; index < source.length; index++) {
    const value = source[index];
    const rawEnd = value === "R" && source[index + 1] === '"' ? rawStringEnd(source, index) : null;
    if (rawEnd !== null) {
      current += source.slice(index, rawEnd);
      index = rawEnd - 1;
      continue;
    }
    if (quote !== null) {
      current += value;
      if (value === "\\") {
        current += source[++index] ?? "";
        continue;
      }
      if (value === quote) quote = null;
      continue;
    }
    if (value === '"' || value === "'") {
      quote = value;
      current += value;
      continue;
    }
    if ("([{".includes(value)) depth++;
    else if (")]}".includes(value)) depth--;
    if (value === ";" && depth === 0) {
      if (current.trim().length > 0) parts.push(current.trim());
      current = "";
    } else {
      current += value;
    }
  }
  if (current.trim().length > 0) parts.push(current.trim());
  return parts;
}

export function normalizeStatement(statement) {
  return statement.replace(/\s+/g, " ").trim().slice(0, 160);
}

export function unquoteString(source) {
  const trimmed = source.trim();
  const parts = [...trimmed.matchAll(/"((?:[^"\\]|\\.)*)"/g)];
  if (parts.length === 0) return null;
  const remaining = trimmed.replace(/"(?:[^"\\]|\\.)*"/g, "").trim();
  if (remaining.length !== 0) return null;
  return parts
    .map((part) =>
      part[1].replace(/\\(.)/g, (_, escaped) => {
        switch (escaped) {
          case "n": return "\n";
          case "t": return "\t";
          case "r": return "\r";
          case "\\": return "\\";
          case '"': return '"';
          case "'": return "'";
          default: return escaped;
        }
      }),
    )
    .join("");
}

function parseOptions(source) {
  const body = source.trim().replace(/^\{/, "").replace(/\}$/, "");
  const options = {};
  for (const part of splitTopLevel(body)) {
    const match = /^\.(\w+)\s*=\s*([\s\S]+)$/.exec(part);
    if (!match) return null;
    const [, name, raw] = match;
    if (name === "load_as_component") {
      if (raw.trim() === "true") options[name] = true;
      else if (raw.trim() === "false") options[name] = false;
      else return null;
    } else if (["extension_url", "page_url", "custom_arg"].includes(name)) {
      const value = unquoteString(raw.trim());
      if (value === null) return null;
      options[name] = value;
    } else {
      return null;
    }
  }
  return options;
}

function macros(source) {
  const definitions = new Map();
  for (const match of source.matchAll(/#define\s+(MAYBE_\w+)\s+(\w+)/g)) {
    definitions.set(match[1], match[2]);
  }
  return definitions;
}

function parseCall(body) {
  const match = RUN_EXTENSION_TEST.exec(body);
  if (!match) return null;
  const args = splitTopLevel(match[1]);
  if (args.length === 0 || args.length > 2) return null;
  const dir = unquoteString(args[0]);
  if (dir === null) return null;
  let options = {};
  if (args.length === 2) {
    const parsed = parseOptions(args[1]);
    if (parsed === null) return null;
    options = parsed;
  }
  return { dir, options };
}

function unwrap(statement) {
  const match = TEST_WRAPPER.exec(statement);
  return match === null ? statement : match[1].trim();
}

export function parseCaseSource(source) {
  const clean = stripComments(source);
  const definitions = macros(clean);
  const cases = [];
  let match;
  TEST_MACRO.lastIndex = 0;
  while ((match = TEST_MACRO.exec(clean))) {
    let name = match[2];
    if (name.startsWith("DISABLED_")) continue;
    name = definitions.get(name) ?? name;
    const open = clean.indexOf("{", TEST_MACRO.lastIndex);
    if (open < 0) continue;
    const close = matchingBrace(clean, open);
    if (close < 0) continue;
    const body = clean.slice(open + 1, close).trim();
    if (!body.includes("RunExtensionTest")) continue;
    cases.push(parseBody(match[1], name, body));
  }
  return cases;
}

function parseBody(suite, name, body) {
  const result = { suite, name, dir: null, options: {}, unsupported: null, offending: null };
  const statements = splitStatements(body);
  let call = null;
  let callStatement = null;
  let customArg = null;
  const resolve = [];

  for (const statement of statements) {
    if (RUN_EXTENSION_TEST.test(statement)) {
      if (call !== null) {
        return {
          ...result,
          unsupported: "the C++ body runs more than one extension test",
          offending: "more than one RunExtensionTest",
        };
      }
      call = parseCall(statement);
      callStatement = statement;
      if (call === null) {
        return {
          ...result,
          unsupported: "the RunExtensionTest call is not a plain test directory and supported options",
          offending: normalizeStatement(statement),
        };
      }
      continue;
    }
    if (RESULT_CATCHER.test(statement)) continue;
    const inner = unwrap(statement);
    if (START_SERVER.test(inner)) continue;
    if (HOST_RESOLVER.test(inner)) {
      const [, pattern, address] = HOST_RESOLVER.exec(inner);
      const host = unquoteString(pattern);
      const target = unquoteString(address);
      if (host === null || target === null) {
        return {
          ...result,
          unsupported: "host_resolver()->AddRule uses a value that is not a string literal",
          offending: normalizeStatement(statement),
        };
      }
      resolve.push(`${host}=${target}`);
      continue;
    }
    if (CUSTOM_ARG.test(inner)) {
      const value = unquoteString(CUSTOM_ARG.exec(inner)[1]);
      if (value === null || customArg !== null) {
        return {
          ...result,
          unsupported: "SetCustomArg is repeated or is not a string literal",
          offending: normalizeStatement(statement),
        };
      }
      customArg = value;
      continue;
    }
    return {
      ...result,
      unsupported: "the C++ body has a statement the harness cannot honour",
      offending: normalizeStatement(statement),
    };
  }

  if (call === null) {
    return {
      ...result,
      unsupported: "the C++ body has no RunExtensionTest call",
      offending: normalizeStatement(callStatement ?? body),
    };
  }
  if (customArg !== null) {
    if (call.options.custom_arg !== undefined) {
      return {
        ...result,
        dir: call.dir,
        options: call.options,
        unsupported: "the C++ body sets custom_arg twice",
        offending: "SetCustomArg and RunExtensionTest custom_arg",
      };
    }
    call.options.custom_arg = customArg;
  }
  if (resolve.length > 0) call.options.resolve = resolve;
  return { ...result, dir: call.dir, options: call.options };
}

export function discoverCases(apitestRoot) {
  const cases = [];
  for (const file of filesBelow(apitestRoot)) {
    if (!/apitest/i.test(file)) continue;
    const path = relative(apitestRoot, file).split(sep).join("/");
    for (const parsed of parseCaseSource(readFileSync(file, "utf8"))) {
      cases.push({
        api: "unknown",
        file: path,
        id: `${path}::${parsed.suite}.${parsed.name}`,
        name: parsed.name,
        options: parsed.options,
        suite: parsed.suite,
        dir: parsed.dir,
        unsupported: parsed.unsupported,
        offending: parsed.offending,
      });
    }
  }
  return cases.sort((left, right) => left.id.localeCompare(right.id));
}
