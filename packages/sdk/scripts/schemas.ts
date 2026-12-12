import { Codegen, Schema, SchemaRepresentation } from "effect"

import {
  type Domain,
  type Names,
  type ProtocolNode,
  type ProtocolType,
  capitalize,
  docOf,
  resolveRef,
} from "./protocol.ts"

interface Root {
  readonly name: string
  readonly node: {
    readonly name?: string
    readonly description?: string
    readonly experimental?: boolean
    readonly deprecated?: boolean
  }
}

function buildSchema(
  node: ProtocolNode,
  domain: string,
  schemas: ReadonlyMap<string, Schema.Top>,
): Schema.Top {
  if (node.$ref !== undefined) {
    const reference = resolveRef(node.$ref, domain)
    return Schema.suspend((): Schema.Top => {
      const target = schemas.get(reference)
      if (target === undefined) throw new Error(`unresolved $ref ${reference}`)
      return target
    })
  }
  if (node.enum !== undefined) return Schema.Literals(node.enum)
  switch (node.type) {
    case "string":
      return Schema.String
    case "integer":
      return Schema.Int
    case "number":
      return Schema.Number
    case "boolean":
      return Schema.Boolean
    case "any":
      return Schema.Unknown
    case "array":
      return Schema.Array(buildSchema(node.items ?? {}, domain, schemas))
    case "object":
      return node.properties === undefined
        ? Schema.Record(Schema.String, Schema.Unknown)
        : structSchema(node.properties, domain, schemas)
    default:
      throw new Error(`unsupported schema node: ${JSON.stringify(node)}`)
  }
}

function structSchema(
  properties: ReadonlyArray<ProtocolNode>,
  domain: string,
  schemas: ReadonlyMap<string, Schema.Top>,
): Schema.Top {
  const fields: Record<string, Schema.Top> = {}
  for (const property of properties) {
    if (property.name === undefined) throw new Error(`struct property without a name in ${domain}`)
    const schema = buildSchema(property, domain, schemas)
    fields[property.name] = property.optional === true ? Schema.optionalKey(schema) : schema
  }
  return Schema.Struct(fields)
}

function declarationSchema(
  type: ProtocolType,
  domain: string,
  name: string,
  schemas: Map<string, Schema.Top>,
): Schema.Top {
  const key = `${domain}.${type.id}`
  const existing = schemas.get(key)
  if (existing !== undefined) return existing
  const schema = buildSchema(type, domain, schemas).annotate({ identifier: name, title: name })
  schemas.set(key, schema)
  return schema
}

function paramsSchema(
  properties: ReadonlyArray<ProtocolNode> | undefined,
  domain: string,
  schemas: ReadonlyMap<string, Schema.Top>,
): Schema.Top {
  return structSchema(properties ?? [], domain, schemas)
}

function injectDocs(source: string, roots: ReadonlyArray<Root>): string {
  const docs = new Map<string, string>()
  for (const root of roots) {
    const doc = docOf(root.node)
    if (doc !== "") docs.set(root.name, doc.trimEnd())
  }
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

function clientMethods(domain: Domain, names: Names): string[] {
  const methods: string[] = []
  for (const command of domain.commands) {
    const key = `${domain.name}.${command.name}`
    const paramsName = names.commandParams.get(key)
    const resultName = names.commandResult.get(key)
    if (paramsName === undefined || resultName === undefined) {
      throw new Error(`missing command names for ${key}`)
    }
    const parameters = command.parameters ?? []
    const required = parameters.some((parameter) => parameter.optional !== true)
    const argument =
      parameters.length === 0 ? "" : required ? `params: ${paramsName}` : `params?: ${paramsName}`
    methods.push(
      `${docOf(command, "  ")}  ${command.name}(${argument}): Effect.Effect<${resultName}, CdpError>`,
    )
  }
  return methods
}

function clientMaker(domain: Domain, names: Names): string {
  const members: string[] = []
  for (const command of domain.commands) {
    const key = `${domain.name}.${command.name}`
    const paramsName = names.commandParams.get(key)
    const resultName = names.commandResult.get(key)
    if (paramsName === undefined || resultName === undefined) {
      throw new Error(`missing command names for ${key}`)
    }
    const parameters = command.parameters ?? []
    const required = parameters.some((parameter) => parameter.optional !== true)
    const signature =
      parameters.length === 0 ? "" : required ? `params: ${paramsName}` : `params?: ${paramsName}`
    const argument = parameters.length === 0 ? "{}" : required ? "params" : "params ?? {}"
    members.push(
      `  ${command.name}: Effect.fnUntraced(function*(${signature}) {
    return yield* Effect.flatMap(
      runtime.call("${key}", ${argument}, sessionId),
      decodeCdpResult(${resultName}, "${key}"),
    )
  })`,
    )
  }
  return `const make${domain.name}Client = (
  runtime: CdpRuntimeService,
  sessionId: string | undefined,
): ${domain.name}Client => ({
${members.join(",\n")},
})`
}

function emitClient(domains: ReadonlyArray<Domain>, names: Names): string {
  const sections: string[] = []
  const eventEntries: string[] = []
  for (const domain of domains) {
    for (const event of domain.events) {
      const paramsName = names.eventParams.get(`${domain.name}.${event.name}`)
      if (paramsName === undefined) throw new Error(`missing event names for ${domain.name}.${event.name}`)
      eventEntries.push(`  "${domain.name}.${event.name}": ${paramsName}`)
    }
  }
  sections.push(`export interface CdpEventMap {\n${eventEntries.join("\n")}\n}`)
  sections.push(`export type CdpEventName = keyof CdpEventMap`)
  sections.push(
    `const eventSchemas: { readonly [Name in CdpEventName]: Schema.Decoder<CdpEventMap[Name]> } = {\n${eventEntries.join(",\n")},\n}`,
  )

  for (const domain of domains) {
    if (domain.commands.length === 0) continue
    sections.push(
      `${docOf(domain)}export interface ${domain.name}Client {\n${clientMethods(domain, names).join("\n\n")}\n}`,
    )
  }

  const interfaceMembers = [
    ...domains
      .filter((domain) => domain.commands.length > 0)
      .map((domain) => `  readonly ${domain.name}: ${domain.name}Client`),
    "  events<Name extends CdpEventName>(name: Name): Stream.Stream<CdpEventMap[Name], CdpError>",
    "  session(sessionId: string): Interface",
    "  close(): Effect.Effect<void>",
  ]
  sections.push(`export interface Interface {\n${interfaceMembers.join("\n")}\n}`)

  for (const domain of domains) {
    if (domain.commands.length === 0) continue
    sections.push(clientMaker(domain, names))
  }

  const eventsMember = `  events: <Name extends CdpEventName>(name: Name) =>
    runtime.events.pipe(
      Stream.filter((event) => event.sessionId === sessionId && event.method === name),
      Stream.mapEffect((event) =>
        decodeCdpResult(eventSchemas[name] as Schema.Decoder<CdpEventMap[Name]>, name)(event.params ?? {}),
      ),
    )`
  const clientMembers = [
    ...domains
      .filter((domain) => domain.commands.length > 0)
      .map((domain) => `  ${domain.name}: make${domain.name}Client(runtime, sessionId)`),
    eventsMember,
    "  session: (next) => makeCdpClient(runtime, next)",
    "  close: () => runtime.close",
  ]
  sections.push(`export const makeCdpClient = (
  runtime: CdpRuntimeService,
  sessionId: string | undefined,
): Interface => ({
${clientMembers.join(",\n")},
})`)

  return sections.join("\n\n")
}

export function emitEffectModule(
  domains: ReadonlyArray<Domain>,
  names: Names,
): string {
  const schemas = new Map<string, Schema.Top>()
  const roots: Root[] = []
  const rootSchemas: Array<{ readonly name: string; readonly schema: Schema.Top }> = []

  const addRoot = (name: string, node: Root["node"], schema: Schema.Top): void => {
    roots.push({ name, node })
    rootSchemas.push({ name, schema })
  }

  for (const domain of domains) {
    for (const type of domain.types) {
      const name = names.type.get(`${domain.name}.${type.id}`)
      if (name === undefined) throw new Error(`missing type name for ${domain.name}.${type.id}`)
      addRoot(name, type, declarationSchema(type, domain.name, name, schemas))
    }
    for (const command of domain.commands) {
      const key = `${domain.name}.${command.name}`
      const paramsName = names.commandParams.get(key)
      const resultName = names.commandResult.get(key)
      if (paramsName === undefined || resultName === undefined) {
        throw new Error(`missing command names for ${key}`)
      }
      addRoot(
        paramsName,
        command,
        paramsSchema(command.parameters, domain.name, schemas).annotate({
          identifier: paramsName,
          title: paramsName,
        }),
      )
      addRoot(
        resultName,
        command,
        paramsSchema(command.returns, domain.name, schemas).annotate({
          identifier: resultName,
          title: resultName,
        }),
      )
    }
    for (const event of domain.events) {
      const paramsName = names.eventParams.get(`${domain.name}.${event.name}`)
      if (paramsName === undefined) throw new Error(`missing event names for ${domain.name}.${event.name}`)
      addRoot(
        paramsName,
        event,
        paramsSchema(event.parameters, domain.name, schemas).annotate({
          identifier: paramsName,
          title: paramsName,
        }),
      )
    }
  }

  const document = SchemaRepresentation.toRepresentations(
    rootSchemas.map((root) => root.schema.ast) as [
      Schema.Top["ast"],
      ...Array<Schema.Top["ast"]>,
    ],
  )
  const record: Record<string, (typeof document.representations)[number]> = {}
  for (let index = 0; index < roots.length; index++) {
    const root = roots[index]
    const representation = document.representations[index]
    if (root === undefined || representation === undefined) {
      throw new Error(`missing representation at index ${index}`)
    }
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
    "import { CdpError } from \"../errors.ts\"",
    "import { decodeCdpResult, type CdpRuntimeService } from \"../cdp-runtime.ts\"",
  ].join("\n")
  return `${header}\n${injectDocs(module.print(), roots)}\n${emitClient(domains, names)}`
}

export function emitPromiseModule(
  domains: ReadonlyArray<Domain>,
  names: Names,
): string {
  const sections: string[] = []
  sections.push("type Runtime = ManagedRuntime<Cdp, CdpError>")

  for (const domain of domains) {
    if (domain.commands.length === 0) continue
    const methods = domain.commands.map((command) => {
      const paramsName = names.commandParams.get(`${domain.name}.${command.name}`)
      const resultName = names.commandResult.get(`${domain.name}.${command.name}`)
      if (paramsName === undefined || resultName === undefined) {
        throw new Error(`missing command names for ${domain.name}.${command.name}`)
      }
      const parameters = command.parameters ?? []
      const args =
        parameters.length === 0
          ? ""
          : parameters.some((parameter) => parameter.optional !== true)
            ? `params: Generated.${paramsName}`
            : `params?: Generated.${paramsName}`
      return `${docOf(command, "  ")}  ${command.name}(${args}): Promise<Generated.${resultName}>`
    })
    sections.push(`export interface ${domain.name}Client {\n${methods.join("\n\n")}\n}`)
  }

  const makers = domains
    .filter((domain) => domain.commands.length > 0)
    .map((domain) => {
      const methods = domain.commands.map((command) => {
        const paramsName = names.commandParams.get(`${domain.name}.${command.name}`)
        if (paramsName === undefined) {
          throw new Error(`missing command names for ${domain.name}.${command.name}`)
        }
        const method = `${domain.name}.${command.name}`
        const parameters = command.parameters ?? []
        const invoke =
          parameters.length === 0
            ? `() => state.runtime.runPromise(client.${command.name}())`
            : `() => state.runtime.runPromise(client.${command.name}(params))`
        const args =
          parameters.length === 0
            ? "()"
            : `(params${parameters.some((parameter) => parameter.optional !== true) ? "" : "?"}: Generated.${paramsName})`
        return `  ${command.name}: ${args} => call(state, "${method}", ${invoke})`
      })
      return `const make${domain.name}Client = (
  client: Generated.${domain.name}Client,
  state: State<Cdp, CdpError>,
): ${domain.name}Client => ({
${methods.join(",\n")},
})`
    })
  sections.push(...makers)

  const interfaceMembers = [
    ...domains
      .filter((domain) => domain.commands.length > 0)
      .map((domain) => `  readonly ${domain.name}: ${domain.name}Client`),
    "  events<Name extends Generated.CdpEventName>(name: Name): AsyncIterable<Generated.CdpEventMap[Name]>",
    "  session(sessionId: string): Interface",
    "  close(): Promise<void>",
    "  [Symbol.asyncDispose](): Promise<void>",
  ]
  sections.push(`export interface Interface {\n${interfaceMembers.join("\n")}\n}`)

  const clientMembers = [
    ...domains
      .filter((domain) => domain.commands.length > 0)
      .map((domain) => `  ${domain.name}: make${domain.name}Client(client.${domain.name}, state)`),
    "  events: (name) => Stream.toAsyncIterable(client.events(name))",
    "  session: (sessionId) => makeClientWithState(client.session(sessionId), state)",
    "  close: () => closeState(state)",
    "  [Symbol.asyncDispose]: () => closeState(state)",
  ]
  sections.push(`const makeClientWithState = (
  client: Generated.Interface,
  state: State<Cdp, CdpError>,
): Interface => ({
${clientMembers.join(",\n")},
})

export const makeClient = (client: Generated.Interface, runtime: Runtime): Interface =>
  makeClientWithState(client, makeState(runtime, client.close(), (method) => new CdpError({ code: -32000, message: "CDP connection closed", method })))`)

  const header = [
    "import * as Effect from \"effect/Effect\"",
    "import type { ManagedRuntime } from \"effect/ManagedRuntime\"",
    "import { CdpError } from \"../../errors.ts\"",
    "import * as Stream from \"effect/Stream\"",
    "import type * as Generated from \"../../generated/cdp.ts\"",
    "import { call, closeState, makeState, type State } from \"../internal/state.ts\"",
    "import type { Cdp } from \"../../service.ts\"",
  ].join("\n")
  return `${header}\n\n${sections.join("\n\n")}\n`
}

export { capitalize }
