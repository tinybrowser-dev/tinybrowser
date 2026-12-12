// https://www.rfc-editor.org/rfc/rfc8610
import { readFileSync } from "node:fs"

export interface Occurrence {
  readonly min: number
  readonly max: number | null
}

export type NativeName = "any" | "bool" | "int" | "uint" | "float" | "number" | "text" | "null"

export interface Bound {
  readonly value: number
  readonly exclusive: boolean
}

export type CddlType =
  | { readonly kind: "reference"; readonly name: string }
  | { readonly kind: "literal"; readonly value: string | number | boolean | null }
  | { readonly kind: "native"; readonly name: NativeName }
  | { readonly kind: "range"; readonly minimum: number; readonly maximum: number; readonly inclusive: boolean }
  | { readonly kind: "bounded"; readonly base: CddlType; readonly minimum: Bound | undefined; readonly maximum: Bound | undefined }
  | { readonly kind: "group"; readonly delimiter: "map" | "paren"; readonly variants: ReadonlyArray<CddlVariant> }
  | { readonly kind: "array"; readonly variants: ReadonlyArray<CddlVariant> }
  | { readonly kind: "choice"; readonly options: ReadonlyArray<CddlType> }

export interface CddlVariant {
  readonly entries: ReadonlyArray<CddlEntry>
}

export type CddlEntry =
  | { readonly kind: "field"; readonly name: string; readonly occurrence: Occurrence; readonly type: CddlType }
  | { readonly kind: "spread"; readonly occurrence: Occurrence; readonly type: CddlType }
  | { readonly kind: "mapKey"; readonly occurrence: Occurrence; readonly key: CddlType; readonly value: CddlType }

export interface CddlDefinition {
  readonly name: string
  readonly type: CddlType
}

type Token =
  | { readonly kind: "identifier"; readonly value: string }
  | { readonly kind: "number"; readonly value: number }
  | { readonly kind: "string"; readonly value: string }
  | { readonly kind: "punctuation"; readonly value: string }
  | { readonly kind: "operator"; readonly value: string }

const PUNCTUATION = new Set(["{", "}", "(", ")", "[", "]", ",", ":", "/", "*", "+", "?", "="])

const NATIVE_NAMES = new Set<NativeName>(["any", "bool", "int", "uint", "float", "number", "text", "null"])

const BOUND_OPERATORS = new Map([
  [".ge", true],
  [".gt", false],
  [".le", true],
  [".lt", false],
])

function tokenize(source: string): ReadonlyArray<Token> {
  const tokens: Token[] = []
  let index = 0
  while (index < source.length) {
    const character = source[index]
    if (character === undefined) break
    if (character === ";" ) {
      while (index < source.length && source[index] !== "\n") index += 1
      continue
    }
    if (/\s/.test(character)) {
      index += 1
      continue
    }
    if (character === "/" && source[index + 1] === "/") {
      tokens.push({ kind: "punctuation", value: "//" })
      index += 2
      continue
    }
    if (character === "." && source[index + 1] === "." && source[index + 2] === ".") {
      tokens.push({ kind: "punctuation", value: "..." })
      index += 3
      continue
    }
    if (character === "." && source[index + 1] === ".") {
      tokens.push({ kind: "punctuation", value: ".." })
      index += 2
      continue
    }
    if (character === "=" && source[index + 1] === ">") {
      tokens.push({ kind: "punctuation", value: "=>" })
      index += 2
      continue
    }
    if (character === "." && source[index + 1] !== undefined && /[A-Za-z]/.test(source[index + 1] ?? "")) {
      let end = index + 1
      while (end < source.length && /[A-Za-z]/.test(source[end] ?? "")) end += 1
      tokens.push({ kind: "operator", value: source.slice(index, end) })
      index = end
      continue
    }
    if (PUNCTUATION.has(character)) {
      tokens.push({ kind: "punctuation", value: character })
      index += 1
      continue
    }
    if (character === "\"") {
      let end = index + 1
      let value = ""
      while (end < source.length && source[end] !== "\"") {
        const digit = source[end]
        if (digit === "\\" && end + 1 < source.length) {
          const escape = source[end + 1]
          if (escape === "n") value += "\n"
          else if (escape === "t") value += "\t"
          else if (escape === "r") value += "\r"
          else if (escape === "\"") value += "\""
          else if (escape === "\\") value += "\\"
          else value += escape ?? ""
          end += 2
          continue
        }
        value += digit ?? ""
        end += 1
      }
      if (end >= source.length) throw new Error(`unterminated string at offset ${index}`)
      tokens.push({ kind: "string", value })
      index = end + 1
      continue
    }
    if (/[0-9]/.test(character) || (character === "-" && /[0-9]/.test(source[index + 1] ?? ""))) {
      let end = index + 1
      while (end < source.length && /[0-9.eE+-]/.test(source[end] ?? "")) {
        const current = source[end] ?? ""
        const previous = source[end - 1] ?? ""
        if ((current === "+" || current === "-") && previous !== "e" && previous !== "E") break
        if (current === "." && source[end + 1] === ".") break
        end += 1
      }
      const text = source.slice(index, end)
      const value = Number(text)
      if (!Number.isFinite(value)) throw new Error(`invalid number ${text}`)
      tokens.push({ kind: "number", value })
      index = end
      continue
    }
    if (/[A-Za-z_$@]/.test(character)) {
      let end = index + 1
      while (end < source.length && /[A-Za-z0-9_.$@-]/.test(source[end] ?? "")) end += 1
      tokens.push({ kind: "identifier", value: source.slice(index, end) })
      index = end
      continue
    }
    throw new Error(`unexpected character ${JSON.stringify(character)} at offset ${index}`)
  }
  return tokens
}

class Parser {
  readonly #tokens: ReadonlyArray<Token>
  #index = 0

  constructor(tokens: ReadonlyArray<Token>) {
    this.#tokens = tokens
  }

  #peek(offset = 0): Token | undefined {
    return this.#tokens[this.#index + offset]
  }

  #next(): Token {
    const token = this.#tokens[this.#index]
    if (token === undefined) throw new Error("unexpected end of file")
    this.#index += 1
    return token
  }

  #expectPunctuation(value: string): void {
    const token = this.#next()
    if (token.kind !== "punctuation" || token.value !== value) {
      throw new Error(`expected ${value}, got ${JSON.stringify(token)}`)
    }
  }

  #atPunctuation(value: string): boolean {
    const token = this.#peek()
    return token?.kind === "punctuation" && token.value === value
  }

  parse(): ReadonlyArray<CddlDefinition> {
    const definitions: CddlDefinition[] = []
    while (this.#peek() !== undefined) {
      const name = this.#next()
      if (name.kind !== "identifier") throw new Error(`expected a definition name, got ${JSON.stringify(name)}`)
      this.#expectPunctuation("=")
      definitions.push({ name: name.value, type: this.parseType() })
    }
    return definitions
  }

  parseType(): CddlType {
    let type = this.parseAtom()
    const options: CddlType[] = [type]
    while (this.#atPunctuation("/")) {
      this.#next()
      options.push(this.parseAtom())
    }
    if (options.length > 1) type = { kind: "choice", options }
    while (true) {
      const token = this.#peek()
      if (token?.kind !== "operator") return type
      this.#next()
      const argument = this.parseAtom()
      if (BOUND_OPERATORS.has(token.value)) {
        if (argument.kind !== "literal" || typeof argument.value !== "number") {
          throw new Error(`${token.value} needs a numeric bound`)
        }
        const bound: Bound = {
          value: argument.value,
          exclusive: token.value === ".gt" || token.value === ".lt",
        }
        const isMinimum = token.value === ".ge" || token.value === ".gt"
        const bounded: CddlType = type.kind === "bounded"
          ? type
          : { kind: "bounded", base: type, minimum: undefined, maximum: undefined }
        type = isMinimum
          ? { kind: "bounded", base: bounded.base, minimum: bound, maximum: bounded.maximum }
          : { kind: "bounded", base: bounded.base, minimum: bounded.minimum, maximum: bound }
      }
    }
  }

  parseAtom(): CddlType {
    const token = this.#next()
    switch (token.kind) {
      case "string":
        return { kind: "literal", value: token.value }
      case "number": {
        if (this.#atPunctuation("..") || this.#atPunctuation("...")) {
          const inclusive = this.#atPunctuation("..")
          this.#next()
          const maximum = this.#next()
          if (maximum.kind !== "number") throw new Error("a range needs a numeric maximum")
          return { kind: "range", minimum: token.value, maximum: maximum.value, inclusive }
        }
        return { kind: "literal", value: token.value }
      }
      case "identifier":
        if (token.value === "true") return { kind: "literal", value: true }
        if (token.value === "false") return { kind: "literal", value: false }
        if (NATIVE_NAMES.has(token.value as NativeName)) {
          return { kind: "native", name: token.value as NativeName }
        }
        return { kind: "reference", name: token.value }
      case "punctuation":
        if (token.value === "{") return { kind: "group", delimiter: "map", variants: this.parseGroupBody("}") }
        if (token.value === "(") return { kind: "group", delimiter: "paren", variants: this.parseGroupBody(")") }
        if (token.value === "[") return { kind: "array", variants: this.parseGroupBody("]") }
        throw new Error(`unexpected punctuation ${token.value}`)
      case "operator":
        throw new Error(`unexpected operator ${token.value}`)
    }
  }

  parseGroupBody(closing: string): ReadonlyArray<CddlVariant> {
    const variants: CddlVariant[] = []
    let entries: CddlEntry[] = []
    while (!this.#atPunctuation(closing)) {
      entries.push(this.parseEntry())
      if (this.#atPunctuation(",")) {
        this.#next()
        continue
      }
      if (this.#atPunctuation("//")) {
        this.#next()
        variants.push({ entries })
        entries = []
        continue
      }
      if (this.#atPunctuation(closing)) break
      continue
    }
    this.#expectPunctuation(closing)
    variants.push({ entries })
    return variants
  }

  parseEntry(): CddlEntry {
    let occurrence: Occurrence = { min: 1, max: 1 }
    if (this.#atPunctuation("?")) {
      this.#next()
      occurrence = { min: 0, max: 1 }
    } else if (this.#atPunctuation("*")) {
      this.#next()
      occurrence = { min: 0, max: null }
    } else if (this.#atPunctuation("+")) {
      this.#next()
      occurrence = { min: 1, max: null }
    }
    const head = this.#peek()
    const next = this.#peek(1)
    if (
      (head?.kind === "identifier" || head?.kind === "string") &&
      next?.kind === "punctuation" &&
      next.value === ":"
    ) {
      this.#next()
      this.#next()
      return { kind: "field", name: head.value, occurrence, type: this.parseType() }
    }
    if (
      (head?.kind === "identifier" || head?.kind === "string") &&
      next?.kind === "punctuation" &&
      next.value === "=>"
    ) {
      this.#next()
      this.#next()
      const key: CddlType = head.kind === "string"
        ? { kind: "literal", value: head.value }
        : NATIVE_NAMES.has(head.value as NativeName)
          ? { kind: "native", name: head.value as NativeName }
          : { kind: "reference", name: head.value }
      return { kind: "mapKey", occurrence, key, value: this.parseType() }
    }
    return { kind: "spread", occurrence, type: this.parseType() }
  }
}

export function parseCddl(source: string): ReadonlyArray<CddlDefinition> {
  return new Parser(tokenize(source)).parse()
}

export function parseCddlFile(path: string): ReadonlyArray<CddlDefinition> {
  return parseCddl(readFileSync(path, "utf8"))
}
