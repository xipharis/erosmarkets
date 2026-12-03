// CP11's GraphQL API: Envio's Hasura surface for the schema (src/schema.ts) executed over the store. Semantics follow
// Hasura: bool_exp comparisons (_eq _neq _gt _lt _gte _lte _in _nin, _and, _or; a null comparison value is ignored),
// order_by lists (asc → NULLS LAST, desc → NULLS FIRST), limit/offset, `_by_pk`, object and array relationships, and
// numerics returned as decimal strings. Without order_by, rows come by primary key so pages are deterministic.
import { execute, parse, validate, type ExecutionResult, type GraphQLFieldResolver, type GraphQLSchema } from 'graphql'
import { apiSchema, columnFields, refColumn, type Entity, type Field } from './schema.ts'
import { decodeField, encodeField, META_COLUMNS, q, type Row, type SqlValue, type Store } from './store.ts'

type Where = Record<string, unknown>
type OrderBy = Record<string, 'asc' | 'desc'>
const OPS: Record<string, string> = { _eq: '=', _neq: '<>', _gt: '>', _lt: '<', _gte: '>=', _lte: '<=' }

export type Api = {
  schema: GraphQLSchema
  execute(query: string, variables?: Record<string, unknown>, operationName?: string): Promise<ExecutionResult>
}

/** The column and field a bool_exp/order_by key names: plain fields by name, object refs as `<name>_id`. */
function lookup(e: Entity): Map<string, Field> {
  const m = new Map<string, Field>()
  for (const f of columnFields(e)) if (!f.list) m.set(refColumn(f), f)
  return m
}

function compileWhere(store: Store, e: Entity, where: Where | undefined | null, params: SqlValue[]): string {
  if (!where) return '1=1'
  const cols = lookup(e)
  const parts: string[] = []
  for (const [key, value] of Object.entries(where)) {
    if (value === null || value === undefined) continue
    if (key === '_and' || key === '_or') {
      const list = value as Where[]
      if (list.length === 0) { parts.push(key === '_and' ? '1=1' : '1=0'); continue }
      parts.push(`(${list.map((w) => `(${compileWhere(store, e, w, params)})`).join(key === '_and' ? ' AND ' : ' OR ')})`)
      continue
    }
    const f = cols.get(key)
    if (!f) throw new Error(`${e.name}: unknown filter field ${key}`)
    for (const [op, arg] of Object.entries(value as Record<string, unknown>)) {
      if (arg === null || arg === undefined) continue
      const col = q(key)
      if (op === '_in' || op === '_nin') {
        const xs = arg as unknown[]
        if (xs.length === 0) { parts.push(op === '_in' ? '1=0' : '1=1'); continue }
        parts.push(`${col} ${op === '_in' ? 'IN' : 'NOT IN'} (${xs.map(() => '?').join(',')})`)
        for (const x of xs) params.push(encodeField(store.kind, f, x))
      } else if (OPS[op]) {
        parts.push(`${col} ${OPS[op]} ?`)
        params.push(encodeField(store.kind, f, arg))
      } else throw new Error(`${e.name}: unsupported comparison ${op}`)
    }
  }
  return parts.length ? parts.join(' AND ') : '1=1'
}

function compileOrder(e: Entity, orderBy: OrderBy[] | OrderBy | undefined | null): string {
  const cols = lookup(e)
  const list = orderBy ? (Array.isArray(orderBy) ? orderBy : [orderBy]) : []
  const parts: string[] = []
  for (const o of list) for (const [key, dir] of Object.entries(o)) {
    if (!cols.has(key)) throw new Error(`${e.name}: unknown order_by field ${key}`)
    parts.push(`${q(key)} ${dir === 'desc' ? 'DESC NULLS FIRST' : 'ASC NULLS LAST'}`)
  }
  parts.push(`${q('id')} ASC`) // ties resolve deterministically
  return parts.join(', ')
}

function page(store: Store, limit: unknown, offset: unknown, params: SqlValue[]): string {
  const n = (v: unknown, name: string) => {
    if (v === null || v === undefined) return undefined
    if (!Number.isSafeInteger(v) || (v as number) < 0) throw new Error(`${name} must be a non-negative integer`)
    return v as number
  }
  const l = n(limit, 'limit'), o = n(offset, 'offset')
  let s = ''
  if (l !== undefined) { s += ' LIMIT ?'; params.push(l) } else if (o !== undefined && store.kind === 'sqlite') s += ' LIMIT -1'
  if (o !== undefined) { s += ' OFFSET ?'; params.push(o) }
  return s
}

function decodeRow(e: Entity, row: Row): Row {
  const out: Row = { __typename: e.name }
  for (const f of columnFields(e)) out[refColumn(f)] = decodeField(f, row[refColumn(f)])
  return out
}

export function createApi(store: Store, entities: Entity[]): Api {
  const schema = apiSchema(entities)
  const byName = new Map(entities.map((e) => [e.name, e]))

  async function select(e: Entity, args: { where?: Where; order_by?: OrderBy[]; limit?: number; offset?: number }, extra?: { column: string; value: string }) {
    const params: SqlValue[] = []
    let where = compileWhere(store, e, args.where, params)
    if (extra) { where = `(${where}) AND ${q(extra.column)} = ?`; params.push(extra.value) }
    const sql = `SELECT * FROM ${q(e.name)} WHERE ${where} ORDER BY ${compileOrder(e, args.order_by)}${page(store, args.limit, args.offset, params)}`
    return (await store.all(sql, params)).map((r) => decodeRow(e, r))
  }

  const resolver: GraphQLFieldResolver<Row | undefined, unknown, Record<string, unknown>> = async (parent, args, _ctx, info) => {
    const name = info.fieldName
    if (info.parentType.name === 'Query') {
      if (name === '_meta') {
        const params: SqlValue[] = []
        const cmp = (args.where as { chainId?: Record<string, unknown> } | undefined)?.chainId
        let where = '1=1'
        if (cmp) {
          const parts: string[] = []
          for (const [op, v] of Object.entries(cmp)) {
            if (v === null || v === undefined) continue
            if (op === '_in' || op === '_nin') {
              const xs = v as number[]
              parts.push(xs.length ? `"chainId" ${op === '_in' ? 'IN' : 'NOT IN'} (${xs.map(() => '?').join(',')})` : op === '_in' ? '1=0' : '1=1')
              params.push(...xs)
            } else if (OPS[op]) { parts.push(`"chainId" ${OPS[op]} ?`); params.push(v as number) }
          }
          if (parts.length) where = parts.join(' AND ')
        }
        const rows = await store.all(`SELECT * FROM "_meta" WHERE ${where} ORDER BY "chainId"`, params)
        return rows.map((r) => Object.fromEntries(META_COLUMNS.map((c) => [c, c === 'isReady' ? decodeField({ type: 'Boolean' } as Field, r[c]) : c === 'readyAt' ? (r[c] ?? null) : r[c] === null || r[c] === undefined ? null : Number(r[c])])))
      }
      if (name.endsWith('_by_pk')) {
        const e = byName.get(name.slice(0, -'_by_pk'.length))!
        const rows = await select(e, { where: { id: { _eq: args.id } } })
        return rows[0] ?? null
      }
      const e = byName.get(name)
      if (!e) throw new Error(`unknown root field ${name}`)
      return select(e, args)
    }
    const parentEntity = byName.get(info.parentType.name)
    if (parent && parentEntity) {
      const f = parentEntity.fields.find((x) => x.name === name)
      if (f?.entity && !f.list) {
        const id = parent[`${name}_id`]
        if (id === null || id === undefined) return null
        return (await select(byName.get(f.type)!, { where: { id: { _eq: id } } }))[0] ?? null
      }
      if (f?.entity && f.list) {
        const target = byName.get(f.type)!
        const back = f.derivedFrom ?? 'market'
        return select(target, args, { column: `${back}_id`, value: String(parent.id) })
      }
    }
    return parent?.[name] ?? null
  }

  return {
    schema,
    async execute(query, variables = {}, operationName) {
      let document
      try { document = parse(query) } catch (e) { return { errors: [e as never] } }
      const errors = validate(schema, document)
      if (errors.length) return { errors }
      // graphql-js selects the named operation, and refuses a multi-operation document without a name.
      return execute({ schema, document, variableValues: variables, operationName, fieldResolver: resolver })
    },
  }
}
