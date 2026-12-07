// The Hasura API surface the app's queries are written against: `hasuraSchema` (kept VERBATIM from the original reference; the
// EVM indexer validates its queries against). test/api.test.ts fails if this copy drifts from that source.
import { buildSchema, type GraphQLSchema } from 'graphql'

type Field = { name: string; type: string; list: boolean; entity: boolean }

// BEGIN VERBATIM
export function hasuraSchema(sdl: string): GraphQLSchema {
  const types = new Map<string, Field[]>()
  for (const [, name, body] of sdl.matchAll(/type (\w+) \{([\s\S]*?)\n\}/g)) types.set(name!, [])
  for (const [, name, body] of sdl.matchAll(/type (\w+) \{([\s\S]*?)\n\}/g)) {
    for (const line of body!.split('\n')) {
      const m = /^\s+(\w+): (\[)?(\w+)!?\]?!?/.exec(line.replace(/#.*/, ''))
      if (m) types.get(name!)!.push({ name: m[1]!, type: m[3]!, list: m[2] === '[', entity: types.has(m[3]!) })
    }
  }
  const scalar = (t: string) => ({ ID: 'String', BigInt: 'numeric', Int: 'Int', String: 'String', Boolean: 'Boolean' })[t] ?? t
  const out: string[] = ['scalar numeric', 'enum order_by { asc desc }']
  for (const s of ['String', 'Int', 'Boolean', 'numeric']) out.push(`input ${s}_comparison_exp { _eq: ${s} _neq: ${s} _gt: ${s} _lt: ${s} _gte: ${s} _lte: ${s} _in: [${s}!] _nin: [${s}!] }`)
  const query: string[] = []
  for (const [t, fields] of types) {
    const plain = fields.filter((f) => !f.entity)
    const args = `(where: ${t}_bool_exp, order_by: [${t}_order_by!], limit: Int, offset: Int)`
    // a reference field `market: Market!` is stored as market_id and is also an object relationship
    const refs = fields.filter((f) => f.entity && !f.list)
    out.push(`type ${t} { ${[
      ...plain.map((f) => `${f.name}: ${f.list ? `[${scalar(f.type)}!]` : scalar(f.type)}`),
      ...refs.flatMap((f) => [`${f.name}: ${f.type}`, `${f.name}_id: String`]),
      ...fields.filter((f) => f.entity && f.list).map((f) => `${f.name}(where: ${f.type}_bool_exp, order_by: [${f.type}_order_by!], limit: Int): [${f.type}!]!`),
    ].join(' ')} }`)
    const cmp = [...plain.filter((f) => !f.list).map((f) => `${f.name}: ${scalar(f.type)}_comparison_exp`), ...refs.map((f) => `${f.name}_id: String_comparison_exp`)]
    out.push(`input ${t}_bool_exp { _and: [${t}_bool_exp!] _or: [${t}_bool_exp!] ${cmp.join(' ')} }`)
    out.push(`input ${t}_order_by { ${[...plain.filter((f) => !f.list).map((f) => f.name), ...refs.map((f) => `${f.name}_id`)].map((n) => `${n}: order_by`).join(' ')} }`)
    query.push(`${t}${args}: [${t}!]!`, `${t}_by_pk(id: String!): ${t}`)
  }
  // Envio's indexing status
  out.push('type _meta { chainId: Int! progressBlock: Int! eventsProcessed: Int! bufferBlock: Int! firstEventBlock: Int sourceBlock: Int! readyAt: String isReady: Boolean! startBlock: Int! endBlock: Int }')
  out.push('input _meta_bool_exp { chainId: Int_comparison_exp }')
  query.push('_meta(where: _meta_bool_exp): [_meta!]!')
  out.push(`type Query { ${query.join(' ')} }`)
  return buildSchema(out.join('\n'))
}
// END VERBATIM
