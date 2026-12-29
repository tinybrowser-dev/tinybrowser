import type { BrowserTabPromise } from "@tinybrowser/wasm/promise";

export interface MarkdownOptions {
  readonly onlyMainContent?: boolean;
  readonly maxChars?: number;
}

export interface MarkdownResult {
  readonly markdown: string;
  readonly fullMarkdown: string;
  readonly truncated: boolean;
  readonly totalChars: number;
}

interface InlineSegment {
  readonly text: string;
  readonly href?: string;
  readonly code?: boolean;
  readonly strong?: boolean;
  readonly em?: boolean;
}

export type ContentBlock =
  | {
      readonly type: "heading";
      readonly level: number;
      readonly segments: InlineSegment[];
    }
  | { readonly type: "paragraph"; readonly segments: InlineSegment[] }
  | { readonly type: "blockquote"; readonly segments: InlineSegment[] }
  | {
      readonly type: "code";
      readonly text: string;
      readonly language?: string;
    }
  | {
      readonly type: "list";
      readonly ordered: boolean;
      readonly items: InlineSegment[][];
    }
  | {
      readonly type: "table";
      readonly headers: string[];
      readonly rows: string[][];
    }
  | { readonly type: "rule" };

interface StructuredHeading {
  readonly level: number;
  readonly text: string;
}

interface StructuredLink {
  readonly text: string;
  readonly href: string;
}

interface StructuredField {
  readonly tag: string;
  readonly type?: string;
  readonly name?: string;
  readonly label?: string;
  readonly required: boolean;
  readonly value?: string;
}

interface StructuredForm {
  readonly id?: string;
  readonly name?: string;
  readonly action?: string;
  readonly method: string;
  readonly fields: StructuredField[];
}

interface StructuredTable {
  readonly headers: string[];
  readonly rows: string[][];
}

export interface StructuredExtract {
  readonly jsonLd: unknown[];
  readonly meta: Record<string, string>;
  readonly openGraph: Record<string, string>;
  readonly twitter: Record<string, string>;
  readonly canonical?: string;
  readonly headings: StructuredHeading[];
  readonly links: StructuredLink[];
  readonly linksTruncated: boolean;
  readonly forms: StructuredForm[];
  readonly tables: StructuredTable[];
}

const DEFAULT_MARKDOWN_CHARS = 16_000;
const MIN_MARKDOWN_CHARS = 200;
const MARKDOWN_TIMEOUT_MS = 2_000;
const STRUCTURED_TIMEOUT_MS = 2_000;
const MAX_LINKS = 200;
const MAX_TABLES = 20;
const MAX_TABLE_ROWS = 100;
const MAX_JSON_LD = 50;

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function readString(
  record: Record<string, unknown>,
  key: string,
): string | undefined {
  const value = record[key];
  return typeof value === "string" ? value : undefined;
}

function readNumber(
  record: Record<string, unknown>,
  key: string,
): number | undefined {
  const value = record[key];
  return typeof value === "number" && Number.isFinite(value)
    ? value
    : undefined;
}

function readBoolean(
  record: Record<string, unknown>,
  key: string,
): boolean {
  return record[key] === true;
}

function readStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value.filter((entry): entry is string => typeof entry === "string");
}

function escapeInline(text: string): string {
  return text.replaceAll(/([\\`*_[\]<>])/g, String.raw`\$1`);
}

function renderHref(href: string): string {
  if (/[\s()<>]/.test(href)) {
    return `<${href.replaceAll(/[<>\n]/g, "")}>`;
  }
  return href;
}

function renderSegment(segment: InlineSegment): string {
  let text = segment.text;
  if (segment.code === true) {
    const fence = text.includes("`") ? "``" : "`";
    text = `${fence}${text}${fence}`;
  } else {
    text = escapeInline(text);
    if (segment.strong === true) text = `**${text}**`;
    if (segment.em === true) text = `*${text}*`;
  }
  if (segment.href !== undefined && segment.href.length > 0) {
    return `[${text}](${renderHref(segment.href)})`;
  }
  return text;
}

function renderSegments(segments: readonly InlineSegment[]): string {
  return segments.map(renderSegment).join("").replaceAll(/\s+/g, " ").trim();
}

const cell = (value: string | undefined): string =>
  (value ?? "").replaceAll('|', String.raw`\|`).replaceAll(/\s+/g, " ").trim();

function renderTable(headers: readonly string[], rows: readonly string[][]): string {
  const columns = Math.max(
    headers.length,
    rows.reduce((width, row) => Math.max(width, row.length), 0),
  );
  if (columns === 0) return "";
  const header =
    headers.length === 0
      ? `| ${Array.from({ length: columns }, () => "").join(" | ")} |`
      : `| ${Array.from(
          { length: columns },
          (_unused, index) => cell(headers[index]),
        ).join(" | ")} |`;
  const separator = `| ${Array.from(
    { length: columns },
    () => "---",
  ).join(" | ")} |`;
  const body = rows.map(
    (row) =>
      `| ${Array.from(
        { length: columns },
        (_unused, index) => cell(row[index]),
      ).join(" | ")} |`,
  );
  return [header, separator, ...body].join("\n");
}

export function renderContentBlocks(blocks: readonly ContentBlock[]): string {
  const parts: string[] = [];
  for (const block of blocks) {
    switch (block.type) {
      case "heading": {
        const text = renderSegments(block.segments);
        if (text.length > 0) {
          parts.push(`${"#".repeat(Math.min(Math.max(block.level, 1), 6))} ${text}`);
        }
        break;
      }
      case "paragraph": {
        const text = renderSegments(block.segments);
        if (text.length > 0) parts.push(text);
        break;
      }
      case "blockquote": {
        const text = renderSegments(block.segments);
        if (text.length > 0) parts.push(`> ${text}`);
        break;
      }
      case "code": {
        const text = block.text.replace(/\s+$/, "");
        if (text.length > 0) {
          const fences = text.match(/`+/g) ?? [];
          const longest = fences.reduce(
            (length, fence) => Math.max(length, fence.length),
            0,
          );
          const marker = "`".repeat(Math.max(longest + 1, 3));
          const language =
            block.language !== undefined &&
            /^[a-zA-Z0-9_+-]+$/.test(block.language)
              ? block.language
              : "";
          parts.push(`${marker}${language}\n${text}\n${marker}`);
        }
        break;
      }
      case "list": {
        const items = block.items
          .map((item, index) => {
            const text = renderSegments(item);
            if (text.length === 0) return undefined;
            return `${block.ordered ? `${index + 1}.` : "-"} ${text}`;
          })
          .filter((line): line is string => line !== undefined);
        if (items.length > 0) parts.push(items.join("\n"));
        break;
      }
      case "table": {
        const table = renderTable(block.headers, block.rows);
        if (table.length > 0) parts.push(table);
        break;
      }
      case "rule":
        parts.push("---");
        break;
      default: {
        const exhaustive: never = block;
        return exhaustive;
      }
    }
  }
  return parts.join("\n\n");
}

function truncateMarkdown(
  fullMarkdown: string,
  maxChars: number,
): { readonly markdown: string; readonly truncated: boolean } {
  if (fullMarkdown.length <= maxChars) {
    return { markdown: fullMarkdown, truncated: false };
  }
  let body = fullMarkdown.slice(0, Math.max(maxChars - 64, 0));
  const newline = body.lastIndexOf("\n");
  if (newline > body.length / 2) body = body.slice(0, newline);
  const remaining = fullMarkdown.length - body.length;
  const marker = `\n\n... ${remaining} characters truncated ...`;
  return { markdown: `${body}${marker}`, truncated: true };
}

function markdownScript(onlyMainContent: boolean): string {
  return `(() => {
  const onlyMain = ${onlyMainContent ? "true" : "false"};
  const MAX_BLOCKS = 5000;
  const MAX_VISITED = 20000;
  const MAX_TABLES = 100;
  const MAX_TABLE_ROWS = 200;
  const skipTags = new Set(["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "SVG", "CANVAS", "IFRAME"]);
  const skipInMain = new Set(["NAV", "FOOTER", "ASIDE"]);
  const blocks = [];
  let visited = 0;
  let tables = 0;
  let segmentBudget = 5000;

  const norm = (value) => (value === null || value === undefined ? "" : String(value)).replace(/[\\u200b\\u00ad]/g, "").replace(/\\s+/g, " ").trim();
  const inlineText = (value) => (value === null || value === undefined ? "" : String(value)).replace(/[\\u200b\\u00ad]/g, "").replace(/\\s+/g, " ");

  const hidden = (el) => {
    if (el.hidden === true) return true;
    if (el.getAttribute("aria-hidden") === "true") return true;
    const style = window.getComputedStyle(el);
    return style.display === "none" || style.visibility === "hidden" || style.visibility === "collapse";
  };

  const push = (block) => {
    if (blocks.length < MAX_BLOCKS) blocks.push(block);
  };

  const inline = (node) => {
    const segments = [];
    const walkInline = (current) => {
      if (segments.length >= segmentBudget) return;
      if (current.nodeType === 3) {
        const text = inlineText(current.nodeValue);
        if (text.trim().length > 0) segments.push({ text });
        return;
      }
      if (current.nodeType !== 1) return;
      const tag = current.tagName;
      if (skipTags.has(tag) || hidden(current)) return;
      if (tag === "BR") {
        segments.push({ text: " " });
        return;
      }
      if (tag === "IMG") {
        const alt = norm(current.getAttribute("alt"));
        if (alt.length > 0) segments.push({ text: alt });
        return;
      }
      if (tag === "A") {
        const text = norm(current.textContent);
        const href = current.getAttribute("href");
        if (text.length > 0) {
          segments.push(href === null || href.length === 0 ? { text } : { text, href });
        }
        return;
      }
      if (tag === "CODE" || tag === "KBD" || tag === "SAMP") {
        const text = norm(current.textContent);
        if (text.length > 0) segments.push({ text, code: true });
        return;
      }
      if (tag === "STRONG" || tag === "B" || tag === "EM" || tag === "I") {
        const text = norm(current.textContent);
        if (text.length > 0) {
          segments.push({
            text,
            ...(tag === "STRONG" || tag === "B" ? { strong: true } : {}),
            ...(tag === "EM" || tag === "I" ? { em: true } : {}),
          });
        }
        return;
      }
      for (const child of Array.from(current.childNodes)) walkInline(child);
    };
    walkInline(node);
    segmentBudget -= segments.length;
    return segments;
  };

  const headingLevel = (el) => {
    const tag = el.tagName;
    if (/^H[1-6]$/.test(tag)) return Number(tag.slice(1));
    if (el.getAttribute("role") === "heading") {
      const level = Number(el.getAttribute("aria-level"));
      return Number.isFinite(level) && level >= 1 ? Math.min(level, 6) : 2;
    }
    return 0;
  };

  const tableData = (el) => {
    const headers = [];
    const rows = [];
    for (const tr of Array.from(el.querySelectorAll("tr"))) {
      if (rows.length >= MAX_TABLE_ROWS) break;
      const cells = [];
      for (const cell of Array.from(tr.children)) {
        if (cell.tagName === "TD" || cell.tagName === "TH") cells.push(norm(cell.textContent));
      }
      if (cells.length === 0) continue;
      const parent = tr.parentElement;
      const isHead = parent !== null && parent.tagName === "THEAD";
      const hasTh = Array.from(tr.children).some((cell) => cell.tagName === "TH");
      if (headers.length === 0 && (isHead || hasTh)) headers.push(...cells);
      else rows.push(cells);
    }
    return { headers, rows };
  };

  const walk = (node) => {
    if (blocks.length >= MAX_BLOCKS || visited >= MAX_VISITED) return;
    if (node.nodeType === 3) {
      const text = norm(node.nodeValue);
      if (text.length > 0) push({ type: "paragraph", segments: [{ text }] });
      return;
    }
    if (node.nodeType !== 1) return;
    visited += 1;
    const tag = node.tagName;
    if (skipTags.has(tag) || hidden(node)) return;
    if (onlyMain && skipInMain.has(tag)) return;
    const level = headingLevel(node);
    if (level > 0) {
      const segments = inline(node);
      if (segments.length > 0) push({ type: "heading", level, segments });
      return;
    }
    if (tag === "P") {
      const segments = inline(node);
      if (segments.length > 0) push({ type: "paragraph", segments });
      return;
    }
    if (tag === "BLOCKQUOTE") {
      const segments = inline(node);
      if (segments.length > 0) push({ type: "blockquote", segments });
      return;
    }
    if (tag === "PRE") {
      const code = node.querySelector("code");
      const text = (code === null ? node.textContent : code.textContent) || "";
      if (text.length > 0) {
        let language;
        if (code !== null) {
          for (const name of Array.from(code.classList)) {
            if (name.indexOf("language-") === 0) {
              language = name.slice(9);
              break;
            }
          }
        }
        push({
          type: "code",
          text,
          ...(language === undefined ? {} : { language }),
        });
      }
      return;
    }
    if (tag === "UL" || tag === "OL") {
      const items = [];
      for (const child of Array.from(node.children)) {
        if (child.tagName !== "LI") continue;
        const segments = inline(child);
        if (segments.length > 0) items.push(segments);
      }
      if (items.length > 0) push({ type: "list", ordered: tag === "OL", items });
      return;
    }
    if (tag === "TABLE") {
      if (tables >= MAX_TABLES) return;
      const data = tableData(node);
      if (data.headers.length > 0 || data.rows.length > 0) {
        tables += 1;
        push({ type: "table", headers: data.headers, rows: data.rows });
      }
      return;
    }
    if (tag === "HR") {
      push({ type: "rule" });
      return;
    }
    if (tag === "DL") {
      for (const child of Array.from(node.children)) {
        if (child.tagName !== "DT" && child.tagName !== "DD") continue;
        const segments = inline(child);
        if (segments.length > 0) push({ type: "paragraph", segments });
      }
      return;
    }
    if (tag === "BR") return;
    for (const child of Array.from(node.childNodes)) walk(child);
  };

  let root = document.body === null ? document.documentElement : document.body;
  if (onlyMain) {
    const candidate = document.querySelector("main, article, [role=main]");
    if (candidate !== null) root = candidate;
  }
  if (root !== null) walk(root);
  return JSON.stringify({ blocks });
})()`;
}

function parseSegments(value: unknown): InlineSegment[] {
  if (!Array.isArray(value)) return [];
  const segments: InlineSegment[] = [];
  for (const entry of value) {
    if (!isRecord(entry)) continue;
    const text = readString(entry, "text");
    if (text === undefined || text.length === 0) continue;
    const href = readString(entry, "href");
    segments.push({
      text,
      ...(href === undefined || href.length === 0 ? {} : { href }),
      ...(readBoolean(entry, "code") ? { code: true } : {}),
      ...(readBoolean(entry, "strong") ? { strong: true } : {}),
      ...(readBoolean(entry, "em") ? { em: true } : {}),
    });
  }
  return segments;
}

function parseBlock(value: unknown): ContentBlock | undefined {
  if (!isRecord(value)) return undefined;
  const type = readString(value, "type");
  switch (type) {
    case "heading":
      return {
        type: "heading",
        level: Math.min(Math.max(Math.trunc(readNumber(value, "level") ?? 2), 1), 6),
        segments: parseSegments(value.segments),
      };
    case "paragraph":
      return { type: "paragraph", segments: parseSegments(value.segments) };
    case "blockquote":
      return { type: "blockquote", segments: parseSegments(value.segments) };
    case "code": {
      const text = readString(value, "text");
      if (text === undefined || text.length === 0) return undefined;
      const language = readString(value, "language");
      return {
        type: "code",
        text,
        ...(language === undefined ? {} : { language }),
      };
    }
    case "list": {
      const items = Array.isArray(value.items)
        ? value.items
            .map(parseSegments)
            .filter((item) => item.length > 0)
        : [];
      if (items.length === 0) return undefined;
      return { type: "list", ordered: readBoolean(value, "ordered"), items };
    }
    case "table": {
      const headers = readStringArray(value.headers);
      const rows = Array.isArray(value.rows)
        ? value.rows.map(readStringArray)
        : [];
      if (headers.length === 0 && rows.length === 0) return undefined;
      return { type: "table", headers, rows };
    }
    case "rule":
      return { type: "rule" };
    default:
      return undefined;
  }
}

export async function extractMarkdown(
  tab: BrowserTabPromise,
  options: MarkdownOptions = {},
): Promise<MarkdownResult> {
  const onlyMainContent = options.onlyMainContent !== false;
  const maxChars =
    options.maxChars === undefined
      ? DEFAULT_MARKDOWN_CHARS
      : Math.max(Math.trunc(options.maxChars), MIN_MARKDOWN_CHARS);
  const raw = await tab.evaluate(markdownScript(onlyMainContent), {
    timeoutMs: MARKDOWN_TIMEOUT_MS,
  });
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error("markdown extraction returned invalid JSON");
  }
  if (!isRecord(parsed) || !Array.isArray(parsed.blocks)) {
    throw new Error("markdown extraction returned an invalid payload");
  }
  const blocks = parsed.blocks
    .map(parseBlock)
    .filter((block): block is ContentBlock => block !== undefined);
  const fullMarkdown = renderContentBlocks(blocks);
  const truncated = truncateMarkdown(fullMarkdown, maxChars);
  return {
    markdown: truncated.markdown,
    fullMarkdown,
    truncated: truncated.truncated,
    totalChars: fullMarkdown.length,
  };
}

function structuredScript(): string {
  return `(() => {
  const MAX_JSON_LD = 50;
  const MAX_HEADINGS = 1000;
  const MAX_LINKS = 1000;
  const MAX_FORMS = 100;
  const MAX_TABLES = 100;
  const MAX_TABLE_ROWS = 200;
  const MAX_TABLE_COLUMNS = 40;

  const norm = (value) => (value === null || value === undefined ? "" : String(value)).replace(/[\\u200b\\u00ad]/g, "").replace(/\\s+/g, " ").trim();
  const meta = {};
  const openGraph = {};
  const twitter = {};
  const jsonLd = [];
  const headings = [];
  const links = [];
  const forms = [];
  const tables = [];
  let linksTruncated = false;

  for (const el of Array.from(document.querySelectorAll('script[type="application/ld+json"]'))) {
    if (jsonLd.length >= MAX_JSON_LD) break;
    const text = el.textContent || "";
    try {
      const value = JSON.parse(text);
      if (value !== null && typeof value === "object") jsonLd.push(value);
    } catch {}
  }

  for (const el of Array.from(document.querySelectorAll("meta[name]"))) {
    const name = norm(el.getAttribute("name")).toLowerCase();
    const content = el.getAttribute("content");
    if (name.length === 0 || content === null || name in meta) continue;
    meta[name] = content;
  }
  for (const el of Array.from(document.querySelectorAll("meta[property]"))) {
    const property = norm(el.getAttribute("property")).toLowerCase();
    const content = el.getAttribute("content");
    if (property.length === 0 || content === null) continue;
    if (property.indexOf("og:") === 0) openGraph[property] = content;
    else if (property.indexOf("twitter:") === 0) twitter[property] = content;
    else if (!(property in meta)) meta[property] = content;
  }

  let canonical;
  const canonicalEl = document.querySelector('link[rel="canonical"]');
  if (canonicalEl !== null) {
    const href = canonicalEl.getAttribute("href");
    if (href !== null && href.length > 0) {
      try {
        canonical = new URL(href, location.href).toString();
      } catch {
        canonical = href;
      }
    }
  }

  const headingLevel = (el) => {
    const tag = el.tagName;
    if (/^H[1-6]$/.test(tag)) return Number(tag.slice(1));
    if (el.getAttribute("role") === "heading") {
      const level = Number(el.getAttribute("aria-level"));
      return Number.isFinite(level) && level >= 1 ? Math.min(level, 6) : 2;
    }
    return 0;
  };
  for (const el of Array.from(document.querySelectorAll("h1, h2, h3, h4, h5, h6, [role=heading]"))) {
    if (headings.length >= MAX_HEADINGS) break;
    const level = headingLevel(el);
    const text = norm(el.textContent);
    if (level > 0 && text.length > 0) headings.push({ level, text });
  }

  for (const el of Array.from(document.querySelectorAll("a[href]"))) {
    if (links.length >= MAX_LINKS) {
      linksTruncated = true;
      break;
    }
    const text = norm(el.textContent) || norm(el.getAttribute("aria-label")) || norm(el.getAttribute("title"));
    const href = el.href || el.getAttribute("href");
    if (text.length === 0 || href === null || href.length === 0 || href.indexOf("javascript:") === 0) continue;
    links.push({ text, href });
  }

  const findLabel = (field, root) => {
    const id = field.getAttribute("id");
    if (id !== null && id.length > 0) {
      for (const label of Array.from(root.querySelectorAll("label"))) {
        if (label.getAttribute("for") === id) {
          const text = norm(label.textContent);
          if (text.length > 0) return text;
        }
      }
    }
    let parent = field.parentElement;
    while (parent !== null && parent !== root) {
      if (parent.tagName === "LABEL") {
        const text = norm(parent.textContent);
        if (text.length > 0) return text;
      }
      parent = parent.parentElement;
    }
    return undefined;
  };

  for (const form of Array.from(document.querySelectorAll("form"))) {
    if (forms.length >= MAX_FORMS) break;
    const fields = [];
    for (const field of Array.from(form.querySelectorAll("input, textarea, select"))) {
      const tag = field.tagName.toLowerCase();
      const rawType = tag === "input" ? norm(field.getAttribute("type")).toLowerCase() : "";
      const type = tag === "input" ? (rawType.length === 0 ? "text" : rawType) : undefined;
      if (type === "hidden") continue;
      const name = field.getAttribute("name");
      const label = findLabel(field, form);
      const required = field.hasAttribute("required") || field.getAttribute("aria-required") === "true";
      let value;
      if (type !== "password" && type !== "file" && type !== "checkbox" && type !== "radio") {
        const rawValue = field.value;
        if (typeof rawValue === "string" && rawValue.length > 0) value = rawValue;
      }
      const id = field.getAttribute("id");
      fields.push({
        tag,
        ...(type === undefined ? {} : { type }),
        ...(name === null || name.length === 0 ? {} : { name }),
        ...(label === undefined ? {} : { label }),
        required,
        ...(value === undefined ? {} : { value }),
      });
    }
    const id = form.getAttribute("id");
    const name = form.getAttribute("name");
    const rawAction = form.getAttribute("action");
    let action;
    if (rawAction !== null && rawAction.length > 0) {
      try {
        action = new URL(rawAction, location.href).toString();
      } catch {
        action = rawAction;
      }
    }
    const method = norm(form.getAttribute("method")).toLowerCase() || "get";
    forms.push({
      ...(id === null || id.length === 0 ? {} : { id }),
      ...(name === null || name.length === 0 ? {} : { name }),
      ...(action === undefined ? {} : { action }),
      method,
      fields,
    });
  }

  for (const table of Array.from(document.querySelectorAll("table"))) {
    if (tables.length >= MAX_TABLES) break;
    const headers = [];
    const rows = [];
    for (const tr of Array.from(table.querySelectorAll("tr"))) {
      if (rows.length >= MAX_TABLE_ROWS) break;
      const cells = [];
      for (const cell of Array.from(tr.children)) {
        if (cells.length >= MAX_TABLE_COLUMNS) break;
        if (cell.tagName === "TD" || cell.tagName === "TH") cells.push(norm(cell.textContent));
      }
      if (cells.length === 0) continue;
      const parent = tr.parentElement;
      const isHead = parent !== null && parent.tagName === "THEAD";
      const hasTh = Array.from(tr.children).some((cell) => cell.tagName === "TH");
      if (headers.length === 0 && (isHead || hasTh)) headers.push(...cells);
      else rows.push(cells);
    }
    if (headers.length > 0 || rows.length > 0) tables.push({ headers, rows });
  }

  return JSON.stringify({ jsonLd, meta, openGraph, twitter, canonical, headings, links, linksTruncated, forms, tables });
})()`;
}

function readStringMap(value: unknown): Record<string, string> {
  const result: Record<string, string> = {};
  if (!isRecord(value)) return result;
  for (const [key, entry] of Object.entries(value)) {
    if (typeof entry === "string") result[key] = entry;
  }
  return result;
}

function parseHeading(value: unknown): StructuredHeading | undefined {
  if (!isRecord(value)) return undefined;
  const text = readString(value, "text");
  const level = readNumber(value, "level");
  if (text === undefined || text.length === 0 || level === undefined) {
    return undefined;
  }
  return {
    level: Math.min(Math.max(Math.trunc(level), 1), 6),
    text,
  };
}

function parseLink(value: unknown): StructuredLink | undefined {
  if (!isRecord(value)) return undefined;
  const text = readString(value, "text");
  const href = readString(value, "href");
  if (text === undefined || text.length === 0 || href === undefined) {
    return undefined;
  }
  return { text, href };
}

function parseField(value: unknown): StructuredField | undefined {
  if (!isRecord(value)) return undefined;
  const tag = readString(value, "tag");
  if (tag === undefined || tag.length === 0) return undefined;
  const type = readString(value, "type");
  const name = readString(value, "name");
  const label = readString(value, "label");
  const storedValue = readString(value, "value");
  return {
    tag,
    ...(type === undefined ? {} : { type }),
    ...(name === undefined ? {} : { name }),
    ...(label === undefined ? {} : { label }),
    required: readBoolean(value, "required"),
    ...(storedValue === undefined ? {} : { value: storedValue }),
  };
}

function parseForm(value: unknown): StructuredForm | undefined {
  if (!isRecord(value)) return undefined;
  const id = readString(value, "id");
  const name = readString(value, "name");
  const action = readString(value, "action");
  const method = readString(value, "method") ?? "get";
  const fields = Array.isArray(value.fields)
    ? value.fields
        .map(parseField)
        .filter((field): field is StructuredField => field !== undefined)
    : [];
  return {
    ...(id === undefined ? {} : { id }),
    ...(name === undefined ? {} : { name }),
    ...(action === undefined ? {} : { action }),
    method,
    fields,
  };
}

function parseStructuredTable(value: unknown): StructuredTable | undefined {
  if (!isRecord(value)) return undefined;
  const headers = readStringArray(value.headers);
  const rows = Array.isArray(value.rows)
    ? value.rows.map(readStringArray)
    : [];
  if (headers.length === 0 && rows.length === 0) return undefined;
  return { headers, rows };
}

export async function extractStructured(
  tab: BrowserTabPromise,
): Promise<StructuredExtract> {
  const raw = await tab.evaluate(structuredScript(), {
    timeoutMs: STRUCTURED_TIMEOUT_MS,
  });
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new Error("structured extraction returned invalid JSON");
  }
  if (!isRecord(parsed)) {
    throw new Error("structured extraction returned an invalid payload");
  }
  const jsonLd = Array.isArray(parsed.jsonLd)
    ? parsed.jsonLd.slice(0, MAX_JSON_LD)
    : [];
  const allLinks = Array.isArray(parsed.links)
    ? parsed.links
        .map(parseLink)
        .filter((link): link is StructuredLink => link !== undefined)
    : [];
  const links = allLinks.slice(0, MAX_LINKS);
  const linksTruncated =
    readBoolean(parsed, "linksTruncated") || allLinks.length > MAX_LINKS;
  const tables = (Array.isArray(parsed.tables) ? parsed.tables : [])
    .map(parseStructuredTable)
    .filter((table): table is StructuredTable => table !== undefined)
    .slice(0, MAX_TABLES)
    .map((table) => ({
      headers: table.headers,
      rows: table.rows.slice(0, MAX_TABLE_ROWS),
    }));
  const canonical = readString(parsed, "canonical");
  return {
    jsonLd,
    meta: readStringMap(parsed.meta),
    openGraph: readStringMap(parsed.openGraph),
    twitter: readStringMap(parsed.twitter),
    ...(canonical === undefined || canonical.length === 0 ? {} : { canonical }),
    headings: (Array.isArray(parsed.headings) ? parsed.headings : [])
      .map(parseHeading)
      .filter((heading): heading is StructuredHeading => heading !== undefined),
    links,
    linksTruncated,
    forms: (Array.isArray(parsed.forms) ? parsed.forms : [])
      .map(parseForm)
      .filter((form): form is StructuredForm => form !== undefined),
    tables,
  };
}
