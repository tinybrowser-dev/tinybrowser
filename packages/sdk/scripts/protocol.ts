import { readFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

export interface ProtocolNode {
  readonly name?: string
  readonly id?: string
  readonly description?: string
  readonly optional?: boolean
  readonly experimental?: boolean
  readonly deprecated?: boolean
  readonly type?: string
  readonly $ref?: string
  readonly enum?: ReadonlyArray<string>
  readonly items?: ProtocolNode
  readonly properties?: ReadonlyArray<ProtocolNode>
}

export interface ProtocolType extends ProtocolNode {
  readonly id: string
}

export interface ProtocolCommand {
  readonly name: string
  readonly description?: string
  readonly experimental?: boolean
  readonly deprecated?: boolean
  readonly parameters?: ReadonlyArray<ProtocolNode>
  readonly returns?: ReadonlyArray<ProtocolNode>
}

export interface ProtocolEvent {
  readonly name: string
  readonly description?: string
  readonly experimental?: boolean
  readonly deprecated?: boolean
  readonly parameters?: ReadonlyArray<ProtocolNode>
}

export interface ProtocolDomain {
  readonly domain: string
  readonly description?: string
  readonly experimental?: boolean
  readonly deprecated?: boolean
  readonly types?: ReadonlyArray<ProtocolType>
  readonly commands?: ReadonlyArray<ProtocolCommand>
  readonly events?: ReadonlyArray<ProtocolEvent>
}

export interface Protocol {
  readonly version: { readonly major: string; readonly minor: string }
  readonly domains: ReadonlyArray<ProtocolDomain>
}

export interface Domain {
  readonly name: string
  readonly description?: string
  readonly experimental: boolean
  readonly deprecated: boolean
  readonly types: ReadonlyArray<ProtocolType>
  readonly commands: ReadonlyArray<ProtocolCommand>
  readonly events: ReadonlyArray<ProtocolEvent>
}

export const PACKAGE_DIR = resolve(dirname(fileURLToPath(import.meta.url)), "..")

const PROTOCOL_DIR = join(PACKAGE_DIR, "vendor/devtools-protocol")

function readProtocol(file: string): Protocol {
  return JSON.parse(readFileSync(join(PROTOCOL_DIR, file), "utf8")) as Protocol
}

export function loadProtocol(): ReadonlyArray<Domain> {
  const merged = new Map<string, Domain>()
  for (const file of ["browser_protocol.json", "js_protocol.json"]) {
    for (const domain of readProtocol(file).domains) {
      const existing = merged.get(domain.domain)
      if (existing === undefined) {
        merged.set(domain.domain, {
          name: domain.domain,
          ...(domain.description === undefined ? {} : { description: domain.description }),
          experimental: domain.experimental === true,
          deprecated: domain.deprecated === true,
          types: [...(domain.types ?? [])],
          commands: [...(domain.commands ?? [])],
          events: [...(domain.events ?? [])],
        })
        continue
      }
      merged.set(domain.domain, {
        ...existing,
        types: [...existing.types, ...(domain.types ?? [])],
        commands: [...existing.commands, ...(domain.commands ?? [])],
        events: [...existing.events, ...(domain.events ?? [])],
      })
    }
  }
  return [...merged.values()]
}

export function capitalize(value: string): string {
  return value.charAt(0).toUpperCase() + value.slice(1)
}

export interface Names {
  readonly type: Map<string, string>
  readonly commandParams: Map<string, string>
  readonly commandResult: Map<string, string>
  readonly eventParams: Map<string, string>
  readonly eventMap: Map<string, string>
}

export function allocateNames(domains: ReadonlyArray<Domain>): Names {
  const used = new Set<string>()
  const claim = (name: string): string => {
    if (used.has(name)) throw new Error(`generated name collides: ${name}`)
    used.add(name)
    return name
  }
  const type = new Map<string, string>()
  const commandParams = new Map<string, string>()
  const commandResult = new Map<string, string>()
  const eventParams = new Map<string, string>()
  const eventMap = new Map<string, string>()
  for (const domain of domains) {
    for (const item of domain.types) {
      type.set(`${domain.name}.${item.id}`, claim(`${domain.name}${item.id}`))
    }
    for (const command of domain.commands) {
      const key = `${domain.name}.${command.name}`
      commandParams.set(key, claim(`${domain.name}${capitalize(command.name)}Params`))
      commandResult.set(key, claim(`${domain.name}${capitalize(command.name)}Result`))
    }
    for (const event of domain.events) {
      const key = `${domain.name}.${event.name}`
      eventParams.set(key, claim(`${domain.name}${capitalize(event.name)}Params`))
      eventMap.set(key, `${domain.name}.${event.name}`)
    }
  }
  return { type, commandParams, commandResult, eventParams, eventMap }
}

export function resolveRef(ref: string, domain: string): string {
  return ref.includes(".") ? ref : `${domain}.${ref}`
}

export function docOf(item: {
  readonly description?: string
  readonly experimental?: boolean
  readonly deprecated?: boolean
}, indent = ""): string {
  const lines: string[] = []
  if (item.description !== undefined) {
    for (const line of item.description.split(/\r?\n/)) {
      lines.push(line.trimEnd().replaceAll("*/", "*\\/"))
    }
  }
  if (item.experimental === true) lines.push("@experimental")
  if (item.deprecated === true) lines.push("@deprecated")
  while (lines.length > 0 && lines[0] === "") lines.shift()
  while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop()
  if (lines.length === 0) return ""
  const body = lines
    .map((line) => (line === "" ? `${indent} *` : `${indent} * ${line}`))
    .join("\n")
  return `${indent}/**\n${body}\n${indent} */\n`
}
