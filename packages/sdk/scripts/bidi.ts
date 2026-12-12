// https://w3c.github.io/webdriver-bidi/#protocol
// https://www.rfc-editor.org/rfc/rfc8610
import { readFileSync } from "node:fs"
import { join } from "node:path"

import { Codegen, Schema, SchemaRepresentation } from "effect"

import { PACKAGE_DIR, capitalize } from "./protocol.ts"
import {
  type CddlDefinition,
  type CddlEntry,
  type CddlType,
  type CddlVariant,
  type NativeName,
  parseCddlFile,
} from "./cddl.ts"

const VENDOR_DIR = join(PACKAGE_DIR, "vendor/webdriver-bidi")

const SPEC_ROOT_COMMANDS = "CommandData"
const SPEC_ROOT_EVENTS = "EventData"
const VENDOR_ROOT_COMMANDS = "tinybrowser.CommandData"
const VENDOR_ROOT_EVENTS = "tinybrowser.EventData"

const NATIVE_TYPES: Readonly<Record<NativeName, Schema.Top>> = {
  any: Schema.Unknown,
  bool: Schema.Boolean,
  int: Schema.Number.check(Schema.isInt()),
  uint: Schema.Number.check(Schema.isInt()).check(Schema.isGreaterThanOrEqualTo(0)),
  float: Schema.Number,
  number: Schema.Number,
  text: Schema.String,
  null: Schema.Null,
}

export interface BidiCommand {
  readonly definition: string
  readonly method: string
  readonly module: string
  readonly name: string
  readonly params: string
  readonly result: string
}

export interface BidiEvent {
  readonly definition: string
  readonly method: string
  readonly params: string
}

export interface BidiNames {
  readonly type: Map<string, string>
}

export interface BidiProtocol {
  readonly definitions: ReadonlyArray<CddlDefinition>
  readonly byName: ReadonlyMap<string, CddlDefinition>
  readonly commands: ReadonlyArray<BidiCommand>
  readonly events: ReadonlyArray<BidiEvent>
  readonly errorCodes: ReadonlyArray<string>
  readonly names: BidiNames
}

interface Field {
  readonly kind: "field"
  readonly name: string
  readonly optional: boolean
  readonly schema: Schema.Top
}

interface Rest {
  readonly kind: "rest"
  readonly value: Schema.Top
}

type StructField = Field | Rest

function readDefinitions(): ReadonlyArray<CddlDefinition> {
  const spec = parseCddlFile(join(VENDOR_DIR, "all.cddl"))
  const vendor = parseCddlFile(join(VENDOR_DIR, "tinybrowser.cddl"))
  const definitions = [...spec, ...vendor]
  const seen = new Set<string>()
  for (const definition of definitions) {
    if (seen.has(definition.name)) throw new Error(`duplicate CDDL definition ${definition.name}`)
    seen.add(definition.name)
  }
  return definitions
}

function segmentName(segment: string): string {
  return segment
    .split("-")
    .map((part) => capitalize(part.replace(/[^A-Za-z0-9]/g, "")))
    .join("")
}

function generatedName(cddlName: string): string {
  if (cddlName.startsWith("tinybrowser.")) {
    const parts = cddlName.slice("tinybrowser.".length).split(".")
    return `BidiTinyBrowser${parts.map(segmentName).join("")}`
  }
  return `Bidi${cddlName.split(".").map(segmentName).join("")}`
}

function allocateNames(definitions: ReadonlyArray<CddlDefinition>): BidiNames {
  const used = new Map<string, string>()
  const type = new Map<string, string>()
  for (const definition of definitions) {
    const name = generatedName(definition.name)
    const existing = used.get(name)
    if (existing !== undefined) throw new Error(`${definition.name} and ${existing} both generate ${name}`)
    used.set(name, definition.name)
    type.set(definition.name, name)
  }
  return { type }
}

function methodLiteral(type: CddlType): string | undefined {
  if (type.kind !== "group" || type.variants.length !== 1) return undefined
  const entries = type.variants[0]?.entries ?? []
  for (const entry of entries) {
    if (entry.kind !== "field" || entry.name !== "method") continue
    if (entry.type.kind !== "literal" || typeof entry.type.value !== "string") {
      throw new Error("a method field must hold a string literal")
    }
    return entry.type.value
  }
  return undefined
}

function structuralReferences(type: CddlType): ReadonlyArray<string> {
  switch (type.kind) {
    case "reference":
      return [type.name]
    case "choice":
      return type.options.flatMap(structuralReferences)
    case "group":
      if (type.variants.length === 0) return []
      if (type.variants.every((variant) => variant.entries.length === 1)) {
        return type.variants.flatMap((variant) => {
          const entry = variant.entries[0]
          return entry !== undefined && entry.kind === "spread" ? structuralReferences(entry.type) : []
        })
      }
      return []
    default:
      return []
  }
}

function collectMethods(
  root: string,
  byName: ReadonlyMap<string, CddlDefinition>,
): ReadonlyArray<{ readonly definition: string; readonly method: string }> {
  const found: Array<{ readonly definition: string; readonly method: string }> = []
  const seen = new Set<string>()
  const visit = (name: string): void => {
    if (seen.has(name)) return
    seen.add(name)
    const definition = byName.get(name)
    if (definition === undefined) throw new Error(`unresolved CDDL reference ${name}`)
    const method = methodLiteral(definition.type)
    if (method !== undefined) {
      found.push({ definition: name, method })
      return
    }
    for (const reference of structuralReferences(definition.type)) visit(reference)
  }
  visit(root)
  return found
}

function paramsReference(type: CddlType): string {
  if (type.kind !== "reference") throw new Error("a command or event params type must be a reference")
  return type.name
}

function fieldType(type: CddlType, name: string): CddlType {
  if (type.kind !== "group" || type.variants.length !== 1) {
    throw new Error(`a method definition must be a single group to read ${name}`)
  }
  for (const entry of type.variants[0]?.entries ?? []) {
    if (entry.kind === "field" && entry.name === name) return entry.type
  }
  throw new Error(`a method definition has no ${name} field`)
}

function findDefinition(
  byName: ReadonlyMap<string, CddlDefinition>,
  name: string,
): CddlDefinition {
  const definition = byName.get(name)
  if (definition === undefined) throw new Error(`unresolved CDDL reference ${name}`)
  return definition
}

function errorCodes(byName: ReadonlyMap<string, CddlDefinition>): ReadonlyArray<string> {
  const definition = findDefinition(byName, "ErrorCode")
  if (definition.type.kind !== "choice") throw new Error("ErrorCode must be a choice of literals")
  return definition.type.options.map((option) => {
    if (option.kind !== "literal" || typeof option.value !== "string") {
      throw new Error("ErrorCode must be a choice of string literals")
    }
    return option.value
  })
}

export function loadBidiProtocol(): BidiProtocol {
  const definitions = readDefinitions()
  const byName = new Map(definitions.map((definition) => [definition.name, definition]))
  const names = allocateNames(definitions)
  const commandDefinitions = [
    ...collectMethods(SPEC_ROOT_COMMANDS, byName),
    ...collectMethods(VENDOR_ROOT_COMMANDS, byName),
  ]
  const eventDefinitions = [
    ...collectMethods(SPEC_ROOT_EVENTS, byName),
    ...collectMethods(VENDOR_ROOT_EVENTS, byName),
  ]
  const commands = commandDefinitions.map(({ definition, method }) => {
    const definitionBody = findDefinition(byName, definition).type
    const separator = method.lastIndexOf(".")
    if (separator <= 0) throw new Error(`${method} has no module separator`)
    const commandName = method.slice(separator + 1)
    return {
      definition,
      method,
      module: method.slice(0, separator),
      name: commandName,
      params: paramsReference(fieldType(definitionBody, "params")),
      result: `${definition}Result`,
    }
  })
  for (const command of commands) {
    if (!byName.has(command.result)) throw new Error(`${command.method} has no ${command.result} definition`)
  }
  const events = eventDefinitions.map(({ definition, method }) => ({
    definition,
    method,
    params: paramsReference(fieldType(findDefinition(byName, definition).type, "params")),
  }))
  return {
    definitions,
    byName,
    commands,
    events,
    errorCodes: errorCodes(byName),
    names,
  }
}

function occurrenceKind(entry: CddlEntry): "required" | "optional" | "repeated" {
  if (entry.occurrence.min === 1 && entry.occurrence.max === 1) return "required"
  if (entry.occurrence.min === 0 && entry.occurrence.max === 1) return "optional"
  if (entry.occurrence.max === null) return "repeated"
  throw new Error(`unsupported occurrence ${entry.occurrence.min}..${entry.occurrence.max}`)
}

class SchemaBuilder {
  readonly #protocol: BidiProtocol
  readonly #schemas = new Map<string, Schema.Top>()
  readonly #building = new Set<string>()

  constructor(protocol: BidiProtocol) {
    this.#protocol = protocol
  }

  definition(name: string): Schema.Top {
    const existing = this.#schemas.get(name)
    if (existing !== undefined) return existing
    if (this.#building.has(name)) {
      return Schema.suspend((): Schema.Top => this.definition(name))
    }
    this.#building.add(name)
    const definition = findDefinition(this.#protocol.byName, name)
    const generated = this.#protocol.names.type.get(name)
    if (generated === undefined) throw new Error(`no generated name for ${name}`)
    const schema = this.of(definition.type).annotate({ identifier: generated, title: generated })
    this.#building.delete(name)
    this.#schemas.set(name, schema)
    return schema
  }

  reference(name: string): Schema.Top {
    if (this.#building.has(name)) return Schema.suspend((): Schema.Top => this.definition(name))
    return Schema.suspend((): Schema.Top => this.definition(name))
  }

  of(type: CddlType): Schema.Top {
    switch (type.kind) {
      case "reference":
        return this.reference(type.name)
      case "literal":
        return type.value === null ? Schema.Null : Schema.Literal(type.value)
      case "native":
        return NATIVE_TYPES[type.name]
      case "range":
        return this.range(type.minimum, type.maximum, type.inclusive)
      case "bounded":
        return this.bounded(type.base, type.minimum, type.maximum)
      case "group":
        return this.group(type)
      case "array":
        return this.array(type.variants)
      case "choice":
        return this.choice(type.options)
    }
  }

  #numberSchema(type: CddlType): Schema.Number {
    if (type.kind === "native" && (type.name === "int" || type.name === "uint")) {
      return Schema.Number.check(Schema.isInt())
    }
    if (type.kind === "range" && Number.isInteger(type.minimum) && Number.isInteger(type.maximum)) {
      return Schema.Number.check(Schema.isInt())
    }
    return Schema.Number
  }

  range(minimum: number, maximum: number, inclusive: boolean): Schema.Top {
    const base = Number.isInteger(minimum) && Number.isInteger(maximum)
      ? Schema.Number.check(Schema.isInt())
      : Schema.Number
    return base.check(
      Schema.isBetween({
        minimum,
        maximum,
        ...(inclusive ? {} : { exclusiveMinimum: true, exclusiveMaximum: true }),
      }),
    )
  }

  bounded(
    base: CddlType,
    minimum: { readonly value: number; readonly exclusive: boolean } | undefined,
    maximum: { readonly value: number; readonly exclusive: boolean } | undefined,
  ): Schema.Top {
    let schema = this.#numberSchema(base)
    if (minimum !== undefined) {
      schema = schema.check(
        minimum.exclusive
          ? Schema.isGreaterThan(minimum.value)
          : Schema.isGreaterThanOrEqualTo(minimum.value),
      )
    }
    if (maximum !== undefined) {
      schema = schema.check(
        maximum.exclusive
          ? Schema.isLessThan(maximum.value)
          : Schema.isLessThanOrEqualTo(maximum.value),
      )
    }
    return schema
  }

  choice(options: ReadonlyArray<CddlType>): Schema.Top {
    const literals = options.filter(
      (option): option is Extract<CddlType, { kind: "literal" }> => option.kind === "literal",
    )
    const onlyLiterals = literals.length === options.length && literals.length > 0
    if (onlyLiterals) {
      const values = literals.map((literal) => literal.value)
      if (values.every((value): value is string | number | boolean => value !== null)) {
        if (values.length === 1) {
          const value = values[0]
          if (value === undefined) throw new Error("empty literal choice")
          return Schema.Literal(value)
        }
        return Schema.Literals(values)
      }
    }
    const schemas = options.map((option) => this.of(option))
    if (schemas.length === 0) throw new Error("empty type choice")
    if (schemas.length === 1) {
      const only = schemas[0]
      if (only === undefined) throw new Error("empty type choice")
      return only
    }
    return Schema.Union(schemas)
  }

  group(type: Extract<CddlType, { kind: "group" }>): Schema.Top {
    const single = this.#singleSpread(type.variants)
    if (single !== undefined) return this.of(single)
    const unionMembers = this.#unionSpreads(type.variants)
    if (unionMembers !== undefined) return this.choice(unionMembers)
    const variants = this.#expandVariants(type.variants, false)
    if (variants.length === 1) {
      const only = variants[0]
      if (only === undefined) throw new Error("empty group")
      return this.#struct(only)
    }
    return Schema.Union(variants.map((fields) => this.#struct(fields)))
  }

  #singleSpread(variants: ReadonlyArray<CddlVariant>): CddlType | undefined {
    if (variants.length !== 1) return undefined
    const entries = variants[0]?.entries ?? []
    if (entries.length !== 1) return undefined
    const entry = entries[0]
    if (entry === undefined || entry.kind !== "spread") return undefined
    if (occurrenceKind(entry) !== "required") return undefined
    return entry.type
  }

  #unionSpreads(variants: ReadonlyArray<CddlVariant>): ReadonlyArray<CddlType> | undefined {
    if (variants.length < 2) return undefined
    const members: CddlType[] = []
    for (const variant of variants) {
      if (variant.entries.length !== 1) return undefined
      const entry = variant.entries[0]
      if (entry === undefined || entry.kind !== "spread") return undefined
      if (occurrenceKind(entry) !== "required") return undefined
      members.push(entry.type)
    }
    return members
  }

  array(variants: ReadonlyArray<CddlVariant>): Schema.Top {
    if (variants.length === 0) throw new Error("empty array")
    if (variants.length === 1) {
      const only = variants[0]
      if (only === undefined) throw new Error("empty array")
      return this.#arrayVariant(only)
    }
    return Schema.Union(variants.map((variant) => this.#arrayVariant(variant)))
  }

  #arrayVariant(variant: CddlVariant): Schema.Top {
    const entries = variant.entries
    if (entries.length === 1) {
      const entry = entries[0]
      if (entry !== undefined && entry.kind === "spread" && entry.occurrence.max === null) {
        const element = this.of(entry.type)
        return entry.occurrence.min === 1 ? Schema.NonEmptyArray(element) : Schema.Array(element)
      }
    }
    return Schema.Tuple(
      entries.map((entry) => {
        if (entry.kind !== "spread") throw new Error("an array tuple holds only types")
        if (occurrenceKind(entry) === "optional") return Schema.optionalKey(this.of(entry.type))
        if (occurrenceKind(entry) === "repeated") throw new Error("a repeated type must be the only array entry")
        return this.of(entry.type)
      }),
    )
  }

  #struct(fields: ReadonlyArray<StructField>): Schema.Top {
    const record: Record<string, Schema.Top> = {}
    const rests: Schema.Top[] = []
    for (const field of fields) {
      if (field.kind === "rest") {
        rests.push(field.value)
        continue
      }
      if (Object.hasOwn(record, field.name)) throw new Error(`duplicate field ${field.name}`)
      record[field.name] = field.optional ? Schema.optionalKey(field.schema) : field.schema
    }
    const struct = Schema.Struct(record)
    if (rests.length === 0) return struct
    return Schema.StructWithRest(
      struct,
      rests.map((value) => Schema.Record(Schema.String, value)),
    )
  }

  #expandVariants(
    variants: ReadonlyArray<CddlVariant>,
    optional: boolean,
  ): ReadonlyArray<ReadonlyArray<StructField>> {
    return variants.flatMap((variant) => this.#expandVariant(variant, optional))
  }

  #expandVariant(variant: CddlVariant, optional: boolean): ReadonlyArray<ReadonlyArray<StructField>> {
    let possibilities: Array<ReadonlyArray<StructField>> = [[]]
    for (const entry of variant.entries) {
      const additions = this.#expandEntry(entry, optional)
      const next: Array<ReadonlyArray<StructField>> = []
      for (const fields of possibilities) {
        for (const addition of additions) next.push([...fields, ...addition])
      }
      possibilities = next
    }
    return possibilities
  }

  #expandEntry(entry: CddlEntry, optional: boolean): ReadonlyArray<ReadonlyArray<StructField>> {
    if (entry.kind === "field") {
      const isOptional = optional || occurrenceKind(entry) === "optional"
      if (occurrenceKind(entry) === "repeated") throw new Error(`repeated map field ${entry.name}`)
      return [[{ kind: "field", name: entry.name, optional: isOptional, schema: this.of(entry.type) }]]
    }
    if (entry.kind === "mapKey") {
      if (entry.key.kind !== "native" || entry.key.name !== "text") {
        throw new Error("map keys must be text")
      }
      return [[{ kind: "rest", value: this.of(entry.value) }]]
    }
    const spreadOptional = optional || occurrenceKind(entry) === "optional"
    if (occurrenceKind(entry) === "repeated") throw new Error("a map cannot spread a repeated group")
    return this.#expandSpread(entry.type, spreadOptional)
  }

  #expandSpread(type: CddlType, optional: boolean): ReadonlyArray<ReadonlyArray<StructField>> {
    switch (type.kind) {
      case "group":
        return this.#expandVariants(type.variants, optional)
      case "reference": {
        const definition = findDefinition(this.#protocol.byName, type.name)
        if (definition.type.kind === "group") {
          return this.#expandVariants(definition.type.variants, optional)
        }
        if (definition.type.kind === "reference" || definition.type.kind === "choice") {
          return this.#expandSpread(definition.type, optional)
        }
        throw new Error(`cannot spread ${type.name}`)
      }
      case "choice":
        return type.options.flatMap((option) => this.#expandSpread(option, optional))
      default:
        throw new Error(`cannot spread ${JSON.stringify(type)}`)
    }
  }

  roots(): ReadonlyArray<{ readonly name: string; readonly schema: Schema.Top }> {
    return this.#protocol.definitions.map((definition) => {
      const name = this.#protocol.names.type.get(definition.name)
      if (name === undefined) throw new Error(`no generated name for ${definition.name}`)
      return { name, schema: this.definition(definition.name) }
    })
  }
}

function injectDocs(source: string, docs: ReadonlyMap<string, string>): string {
  const lines = source.split("\n")
  const output: string[] = []
  for (const line of lines) {
    const match = /^export (?:type|const) (\w+)/.exec(line)
    if (match !== null && match[1] !== undefined) {
      const doc = docs.get(match[1])
      if (doc !== undefined) output.push(doc)
    }
    output.push(line)
  }
  return output.join("\n")
}

function docsFor(protocol: BidiProtocol): ReadonlyMap<string, string> {
  const docs = new Map<string, string>()
  for (const command of protocol.commands) {
    const name = protocol.names.type.get(command.definition)
    if (name === undefined) continue
    docs.set(name, `/**\n * ${command.method}\n */`)
  }
  for (const event of protocol.events) {
    const name = protocol.names.type.get(event.definition)
    if (name === undefined) continue
    docs.set(name, `/**\n * ${event.method}\n */`)
  }
  return docs
}

function moduleProperty(module: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(module) ? module : JSON.stringify(module)
}

function methodProperty(name: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name) && name !== "new" ? name : JSON.stringify(name)
}

interface ModuleGroup {
  readonly module: string
  readonly commands: ReadonlyArray<BidiCommand>
}

function modules(commands: ReadonlyArray<BidiCommand>): ReadonlyArray<ModuleGroup> {
  const byModule = new Map<string, BidiCommand[]>()
  for (const command of commands) {
    const group = byModule.get(command.module)
    if (group === undefined) byModule.set(command.module, [command])
    else group.push(command)
  }
  return [...byModule].map(([module, entries]) => ({ module, commands: entries }))
}

function clientName(module: string): string {
  const parts = module.split(/[^A-Za-z0-9]+/).filter((part) => part.length > 0)
  if (parts[0] === "tinybrowser") {
    return `BidiTinyBrowser${parts.slice(1).map(segmentName).join("")}Client`
  }
  return `Bidi${parts.map(segmentName).join("")}Client`
}

function propertyAccess(target: string, name: string): string {
  return /^[A-Za-z_$][A-Za-z0-9_$]*$/.test(name)
    ? `${target}.${name}`
    : `${target}[${JSON.stringify(name)}]`
}

function paramsArity(protocol: BidiProtocol, reference: string): "empty" | "optional" | "required" {
  const definition = findDefinition(protocol.byName, reference)
  const type = definition.type
  if (type.kind === "group") {
    const fields = type.variants.flatMap((variant) => variant.entries).filter((entry) => entry.kind === "field")
    if (fields.length === 0) return "empty"
    return fields.some((entry) => occurrenceKind(entry) === "required") ? "required" : "optional"
  }
  if (type.kind === "choice") {
    const arities = new Set(type.options.map((option) => {
      if (option.kind !== "reference") throw new Error(`${reference} is not a group choice`)
      return paramsArity(protocol, option.name)
    }))
    if (arities.has("required")) return "required"
    if (arities.has("optional")) return "optional"
    return "empty"
  }
  if (type.kind === "reference") return paramsArity(protocol, type.name)
  return "required"
}

function methodSignature(
  protocol: BidiProtocol,
  command: BidiCommand,
  result: string,
  error: boolean,
  parameterPrefix = "",
): string {
  const params = protocol.names.type.get(command.params)
  if (params === undefined) throw new Error(`no generated name for ${command.params}`)
  const arity = paramsArity(protocol, command.params)
  const argument = arity === "empty"
    ? ""
    : arity === "required"
      ? `params: ${parameterPrefix}${params}`
      : `params?: ${parameterPrefix}${params}`
  return `${methodProperty(command.name)}(${argument}): ${error ? `Effect.Effect<${result}, BidiError>` : `Promise<${result}>`}`
}

function effectClientInterface(protocol: BidiProtocol): string[] {
  const sections: string[] = []
  for (const group of modules(protocol.commands)) {
    const methods = group.commands.map((command) => {
      const result = protocol.names.type.get(command.result)
      if (result === undefined) throw new Error(`no generated name for ${command.result}`)
      return `  ${methodSignature(protocol, command, result, true)}\n`
    })
    sections.push(`export interface ${clientName(group.module)} {\n${methods.join("\n")}}`)
  }
  return sections
}

function effectMaker(protocol: BidiProtocol): string {
  const modulesCode = modules(protocol.commands).map((group) => {
    const members = group.commands.map((command) => {
      const result = protocol.names.type.get(command.result)
      if (result === undefined) throw new Error(`no generated name for ${command.result}`)
      const arity = paramsArity(protocol, command.params)
      const argument = arity === "empty" ? "{}" : arity === "required" ? "params" : "params ?? {}"
      const params = protocol.names.type.get(command.params)
      if (params === undefined) throw new Error(`no generated name for ${command.params}`)
      const typed = arity === "empty" ? "" : arity === "required" ? `params: ${params}` : `params?: ${params}`
      return `  ${methodProperty(command.name)}: Effect.fnUntraced(function*(${typed}) {
    return yield* Effect.flatMap(
      runtime.call(${JSON.stringify(command.method)}, ${argument}, undefined),
      decodeBidiResult(${result}, ${JSON.stringify(command.method)}),
    )
  })`
    })
    return `const make${clientName(group.module)} = (
  runtime: BidiRuntimeService,
): ${clientName(group.module)} => ({
${members.join(",\n")},
})`
  })
  return modulesCode.join("\n\n")
}

function effectClient(protocol: BidiProtocol): string {
  const eventEntries = protocol.events.map((event) => {
    const params = protocol.names.type.get(event.params)
    if (params === undefined) throw new Error(`no generated name for ${event.params}`)
    return `  ${JSON.stringify(event.method)}: ${params}`
  })
  const sections: string[] = []
  sections.push(`export interface BidiEventMap {\n${eventEntries.join("\n")}\n}`)
  sections.push("export type BidiEventName = keyof BidiEventMap")
  sections.push(
    `const eventSchemas: { readonly [Name in BidiEventName]: Schema.Decoder<BidiEventMap[Name]> } = {\n${eventEntries.join(",\n")},\n}`,
  )
  sections.push(...effectClientInterface(protocol))
  const interfaceMembers = [
    ...modules(protocol.commands).map(
      (group) => `  readonly ${moduleProperty(group.module)}: ${clientName(group.module)}`,
    ),
    "  events<Name extends BidiEventName>(name: Name): Stream.Stream<BidiEventMap[Name], BidiError>",
    "  close(): Effect.Effect<void>",
  ]
  sections.push(`export interface BidiInterface {\n${interfaceMembers.join("\n")}\n}`)
  sections.push(effectMaker(protocol))
  const clientMembers = [
    ...modules(protocol.commands).map(
      (group) => `  ${moduleProperty(group.module)}: make${clientName(group.module)}(runtime)`,
    ),
    `  events: <Name extends BidiEventName>(name: Name) =>
    runtime.events.pipe(
      Stream.filter((event) => event.method === name),
      Stream.mapEffect((event) =>
        decodeBidiResult(eventSchemas[name] as Schema.Decoder<BidiEventMap[Name]>, name)(event.params ?? {}),
      ),
    )`,
    "  close: () => runtime.close",
  ]
  sections.push(`export const makeBidiClient = (runtime: BidiRuntimeService): BidiInterface => ({
${clientMembers.join(",\n")},
})`)
  return sections.join("\n\n")
}

export function emitBidiEffectModule(protocol: BidiProtocol): string {
  const builder = new SchemaBuilder(protocol)
  const roots = builder.roots()
  const document = SchemaRepresentation.toRepresentations(
    roots.map((root) => root.schema.ast) as [Schema.Top["ast"], ...Array<Schema.Top["ast"]>],
  )
  const record: Record<string, (typeof document.representations)[number]> = {}
  for (let index = 0; index < roots.length; index++) {
    const root = roots[index]
    const representation = document.representations[index]
    if (root === undefined || representation === undefined) throw new Error(`missing representation at ${index}`)
    record[root.name] = representation
  }
  const module = new Codegen.Module()
  const bindings = module.addSchemas(record, { references: document.references })
  for (const root of roots) {
    if (!bindings.has(root.name)) throw new Error(`codegen renamed ${root.name}`)
  }
  const header = [
    "import * as Effect from \"effect/Effect\"",
    "import * as Stream from \"effect/Stream\"",
    "import type { BidiError } from \"./bidi-errors.ts\"",
    "import { decodeBidiResult, type BidiRuntimeService } from \"../bidi-runtime.ts\"",
  ].join("\n")
  return `${header}\n${injectDocs(module.print(), docsFor(protocol))}\n${effectClient(protocol)}`
}

function errorClassName(code: string): string {
  return code
    .split(/[^A-Za-z0-9]+/)
    .filter((part) => part.length > 0)
    .map((part) => capitalize(part))
    .join("")
}

export function emitBidiErrorModule(protocol: BidiProtocol): string {
  const classes = protocol.errorCodes.map((code) => {
    const name = errorClassName(code)
    return `export class ${name} extends Schema.TaggedError<${name}>()(${JSON.stringify(name)}, {
  message: Schema.String,
  stacktrace: Schema.optionalKey(Schema.String),
}) {}`
  })
  const union = ["BidiTransportError", ...protocol.errorCodes.map(errorClassName)].join(" | ")
  const cases = protocol.errorCodes.map((code) => {
    const name = errorClassName(code)
    return `    case ${JSON.stringify(code)}:
      return new ${name}({
        message,
        ...(stacktrace === undefined ? {} : { stacktrace }),
      })`
  })
  return [
    "import * as Schema from \"effect/Schema\"",
    "import { BidiTransportError } from \"../errors.ts\"",
    "",
    ...classes,
    "",
    `export type BidiError = ${union}`,
    "",
    "export function errorForCode(",
    "  code: string,",
    "  message: string,",
    "  stacktrace: string | undefined,",
    "): BidiError | undefined {",
    "  switch (code) {",
    ...cases,
    "    default:",
    "      return undefined",
    "  }",
    "}",
  ].join("\n")
}

export function emitBidiPromiseModule(protocol: BidiProtocol): string {
  const sections: string[] = []
  sections.push("type Runtime = ManagedRuntime<Bidi, BidiError>")
  for (const group of modules(protocol.commands)) {
    const methods = group.commands.map((command) => {
      const result = protocol.names.type.get(command.result)
      if (result === undefined) throw new Error(`no generated name for ${command.result}`)
      return `  ${methodSignature(protocol, command, `Generated.${result}`, false, "Generated.")}\n`
    })
    sections.push(`export interface ${clientName(group.module)} {\n${methods.join("\n")}}`)
  }
  const makers = modules(protocol.commands).map((group) => {
    const members = group.commands.map((command) => {
      const params = protocol.names.type.get(command.params)
      if (params === undefined) throw new Error(`no generated name for ${command.params}`)
      const arity = paramsArity(protocol, command.params)
      const typed = arity === "empty" ? "" : arity === "required" ? `params: Generated.${params}` : `params?: Generated.${params}`
      const invoke = arity === "empty"
        ? `() => state.runtime.runPromise(${propertyAccess("client", command.name)}())`
        : `() => state.runtime.runPromise(${propertyAccess("client", command.name)}(params))`
      return `  ${methodProperty(command.name)}: (${typed}) => call(state, ${JSON.stringify(command.method)}, ${invoke})`
    })
    return `const make${clientName(group.module)} = (
  client: Generated.${clientName(group.module)},
  state: State<Bidi, BidiError>,
): ${clientName(group.module)} => ({
${members.join(",\n")},
})`
  })
  sections.push(...makers)
  const interfaceMembers = [
    ...modules(protocol.commands).map(
      (group) => `  readonly ${moduleProperty(group.module)}: ${clientName(group.module)}`,
    ),
    "  events<Name extends Generated.BidiEventName>(name: Name): AsyncIterable<Generated.BidiEventMap[Name]>",
    "  close(): Promise<void>",
    "  [Symbol.asyncDispose](): Promise<void>",
  ]
  sections.push(`export interface BidiInterface {\n${interfaceMembers.join("\n")}\n}`)
  const clientMembers = [
    ...modules(protocol.commands).map(
      (group) => `  ${moduleProperty(group.module)}: make${clientName(group.module)}(${propertyAccess("client", group.module)}, state)`,
    ),
    "  events: (name) => Stream.toAsyncIterable(client.events(name))",
    "  close: () => closeState(state)",
    "  [Symbol.asyncDispose]: () => closeState(state)",
  ]
  sections.push(`const makeClientWithState = (
  client: Generated.BidiInterface,
  state: State<Bidi, BidiError>,
): BidiInterface => ({
${clientMembers.join(",\n")},
})

export const makeBidiPromiseClient = (client: Generated.BidiInterface, runtime: Runtime): BidiInterface =>
  makeClientWithState(client, makeState(runtime, client.close(), (method) => new BidiTransportError({ message: "BiDi connection closed", method })))`)
  const header = [
    "import * as Stream from \"effect/Stream\"",
    "import type { ManagedRuntime } from \"effect/ManagedRuntime\"",
    "import { BidiTransportError } from \"../../errors.ts\"",
    "import type * as Generated from \"../../generated/bidi.ts\"",
    "import type { BidiError } from \"../../generated/bidi-errors.ts\"",
    "import { call, closeState, makeState, type State } from \"../internal/state.ts\"",
    "import type { Bidi } from \"../../bidi-service.ts\"",
  ].join("\n")
  return `${header}\n\n${sections.join("\n\n")}\n`
}
