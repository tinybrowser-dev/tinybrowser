import { readFileSync, readdirSync } from "node:fs";
import { join, relative, sep } from "node:path";

const TEST_MACRO = /IN_PROC_BROWSER_TEST(?:_F|_P)?\s*\(\s*([\w:]+)\s*,\s*(\w+)\s*\)/g;
const SIMPLE_CALL =
  /^(?:(?:ASSERT|EXPECT)_TRUE\s*\(\s*)?RunExtensionTest\s*\(([\s\S]*?)\)\s*\)?\s*(?:<<\s*[^;]+?)?;?\s*$/;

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
    if (current === "/" && next === "/") {
      while (index < source.length && source[index] !== "\n") index++;
    } else if (current === "/" && next === "*") {
      index += 2;
      while (index < source.length && !(source[index] === "*" && source[index + 1] === "/")) index++;
      index += 2;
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

export function unquoteString(source) {
  const trimmed = source.trim();
  const parts = [...trimmed.matchAll(/"((?:[^"\\]|\\.)*)"/g)];
  if (parts.length === 0) return null;
  const remaining = trimmed.replace(/"((?:[^"\\]|\\.)*)"/g, "").trim();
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
  const match = SIMPLE_CALL.exec(body);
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
    const call = parseCall(body);
    cases.push({
      suite: match[1],
      name,
      dir: call?.dir ?? null,
      options: call?.options ?? {},
      unsupported: call === null ? "the C++ body does more than run the extension and catch its result" : null,
    });
  }
  return cases;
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
      });
    }
  }
  return cases.sort((left, right) => left.id.localeCompare(right.id));
}
