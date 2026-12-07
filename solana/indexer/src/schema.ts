// CP11: the entity model and its Hasura-shaped GraphQL API. The entities are oracle/indexer/schema.graphql's, read
// unchanged, plus solana/indexer/schema.additions.graphql (`extend type` blocks only: additions, never edits). The
// API is derived exactly as oracle/indexer/test/queries.test.ts derives the API Envio serves from that file, so the
// frontend's and services' queries run unchanged.
import { readFileSync } from 'node:fs'
import { buildSchema, type GraphQLSchema } from 'graphql'

export const ROOT = new URL('../../../', import.meta.url).pathname
export const BASE_SDL_PATH = ROOT + 'oracle/indexer/schema.graphql'
export const ADDITIONS_SDL_PATH = ROOT + 'solana/indexer/schema.additions.graphql'

export type Scalar = 'ID' | 'String' | 'Int' | 'BigInt' | 'Boolean'
export type Field = {
  name: string
  type: string
  list: boolean
  required: boolean
  /** The type is another entity. */
  entity: boolean
  /** `@derivedFrom(field: …)`: a reverse list relation, not a column. */
  derivedFrom?: string
  index: boolean
}
export type Entity = { name: string; fields: Field[] }

const SCALARS = new Set(['ID', 'String', 'Int', 'BigInt', 'Boolean'])
const BLOCK = /(extend\s+)?type (\w+) \{([\s\S]*?)\n\}/g

function parseFields(body: string, names: Set<string>): Field[] {
  const out: Field[] = []
  for (const raw of body.split('\n')) {
    const line = raw.replace(/#.*/, '')
    const m = /^\s+(\w+): (\[)?(\w+)(!?)\]?(!?)(.*)$/.exec(line)
    if (!m) continue
    const [, name, bracket, type, innerBang, outerBang, rest] = m
    if (!SCALARS.has(type!) && !names.has(type!)) throw new Error(`schema: unknown type ${type} on ${name}`)
    const derived = /@derivedFrom\(field:\s*"(\w+)"\)/.exec(rest ?? '')
    out.push({
      name: name!, type: type!, list: bracket === '[', entity: names.has(type!),
      required: bracket === '[' ? outerBang === '!' : innerBang === '!',
      derivedFrom: derived?.[1], index: /@index/.test(rest ?? ''),
    })
  }
  return out
}

/** Entities of the base SDL with the additions merged in; an addition may only add new fields. */
export function loadEntities(base = readFileSync(BASE_SDL_PATH, 'utf8'), additions = readFileSync(ADDITIONS_SDL_PATH, 'utf8')): Entity[] {
  const names = new Set<string>()
  for (const [, ext, name] of base.matchAll(BLOCK)) if (!ext) names.add(name!)
  const entities = new Map<string, Entity>()
  for (const [, ext, name, body] of base.matchAll(BLOCK)) {
    if (ext) throw new Error('schema: the base SDL has no `extend type`')
    entities.set(name!, { name: name!, fields: parseFields(body!, names) })
  }
  for (const [, ext, name, body] of additions.matchAll(BLOCK)) {
    const e = entities.get(name!)
    if (!ext || !e) throw new Error(`schema additions: only \`extend type\` of an existing entity (${name})`)
    for (const f of parseFields(body!, names)) {
      if (e.fields.some((x) => x.name === f.name)) throw new Error(`schema additions: ${name}.${f.name} already exists`)
      if (f.required) throw new Error(`schema additions: ${name}.${f.name} must be nullable (an addition cannot break readers)`)
      e.fields.push(f)
    }
  }
  return [...entities.values()]
}

export const gqlScalar = (t: string) => (({ ID: 'String', BigInt: 'numeric', Int: 'Int', String: 'String', Boolean: 'Boolean' }) as Record<string, string>)[t] ?? t
export const columnFields = (e: Entity) => e.fields.filter((f) => !f.derivedFrom && !(f.entity && f.list))
export const refColumn = (f: Field) => (f.entity ? `${f.name}_id` : f.name)

/** Envio's `_meta` row (indexing progress per chain). */
export const META_FIELDS = 'chainId: Int! progressBlock: Int! eventsProcessed: Int! bufferBlock: Int! firstEventBlock: Int sourceBlock: Int! readyAt: String isReady: Boolean! startBlock: Int! endBlock: Int'

/** The Hasura API: the same derivation as oracle/indexer/test/queries.test.ts `hasuraSchema`. */
export function apiSdl(entities: Entity[]): string {
  const out: string[] = ['scalar numeric', 'enum order_by { asc desc }']
  for (const s of ['String', 'Int', 'Boolean', 'numeric']) out.push(`input ${s}_comparison_exp { _eq: ${s} _neq: ${s} _gt: ${s} _lt: ${s} _gte: ${s} _lte: ${s} _in: [${s}!] _nin: [${s}!] }`)
  const query: string[] = []
  for (const e of entities) {
    const plain = e.fields.filter((f) => !f.entity)
    const refs = e.fields.filter((f) => f.entity && !f.list)
    const lists = e.fields.filter((f) => f.entity && f.list)
    out.push(`type ${e.name} { ${[
      ...plain.map((f) => `${f.name}: ${f.list ? `[${gqlScalar(f.type)}!]` : gqlScalar(f.type)}`),
      ...refs.flatMap((f) => [`${f.name}: ${f.type}`, `${f.name}_id: String`]),
      ...lists.map((f) => `${f.name}(where: ${f.type}_bool_exp, order_by: [${f.type}_order_by!], limit: Int): [${f.type}!]!`),
    ].join(' ')} }`)
    const cmp = [...plain.filter((f) => !f.list).map((f) => `${f.name}: ${gqlScalar(f.type)}_comparison_exp`), ...refs.map((f) => `${f.name}_id: String_comparison_exp`)]
    out.push(`input ${e.name}_bool_exp { _and: [${e.name}_bool_exp!] _or: [${e.name}_bool_exp!] ${cmp.join(' ')} }`)
    out.push(`input ${e.name}_order_by { ${[...plain.filter((f) => !f.list).map((f) => f.name), ...refs.map((f) => `${f.name}_id`)].map((n) => `${n}: order_by`).join(' ')} }`)
    query.push(`${e.name}(where: ${e.name}_bool_exp, order_by: [${e.name}_order_by!], limit: Int, offset: Int): [${e.name}!]!`, `${e.name}_by_pk(id: String!): ${e.name}`)
  }
  out.push(`type _meta { ${META_FIELDS} }`)
  out.push('input _meta_bool_exp { chainId: Int_comparison_exp }')
  query.push('_meta(where: _meta_bool_exp): [_meta!]!')
  out.push(`type Query { ${query.join(' ')} }`)
  return out.join('\n')
}

export const apiSchema = (entities: Entity[]): GraphQLSchema => buildSchema(apiSdl(entities))
