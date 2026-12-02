// Typed entity reads and writes for handlers (the Envio `context.Entity.get/set/getWhere` surface), over a store
// transaction. Every write records the row's previous image in `_undo` while the batch is tentative (`confirmed`,
// not yet finalized), so a dropped fork can be rolled back exactly (CP11 task 3).
import { columnFields, refColumn, type Entity } from './schema.ts'
import { decodeField, encodeField, q, type Row, type Sql, type Store } from './store.ts'

export type EntityRow = Record<string, unknown> & { id: string }

export const UNDO_DDL = [
  'CREATE TABLE IF NOT EXISTS "_undo" ("seq" INTEGER PRIMARY KEY, "slot" BIGINT NOT NULL, "entity" TEXT NOT NULL, "id" TEXT NOT NULL, "before" TEXT)',
  'CREATE INDEX IF NOT EXISTS "_undo_slot" ON "_undo" ("slot")',
]

export class EntityStore {
  /** When set, writes are tentative at this slot and keep an undo image. */
  tentativeSlot: bigint | undefined
  private undoSeq = 0
  constructor(private readonly sql: Sql, private readonly entities: ReadonlyMap<string, Entity>) {}

  private entity(name: string) {
    const e = this.entities.get(name)
    if (!e) throw new Error(`unknown entity ${name}`)
    return e
  }

  private decode(e: Entity, row: Row): EntityRow {
    const out: Record<string, unknown> = {}
    for (const f of columnFields(e)) out[refColumn(f)] = fromDb(f, row[refColumn(f)])
    return out as EntityRow
  }

  async get(name: string, id: string): Promise<EntityRow | undefined> {
    const e = this.entity(name)
    const [row] = await this.sql.all(`SELECT * FROM ${q(name)} WHERE "id" = ?`, [id])
    return row ? this.decode(e, row) : undefined
  }

  /** Rows whose `field` equals `value` (an indexed column), by id. */
  async getWhere(name: string, field: string, value: unknown): Promise<EntityRow[]> {
    const e = this.entity(name)
    const f = columnFields(e).find((x) => refColumn(x) === field)
    if (!f) throw new Error(`${name}: no column ${field}`)
    const rows = await this.sql.all(`SELECT * FROM ${q(name)} WHERE ${q(field)} = ? ORDER BY "id"`, [encodeField(this.sql.kind, f, value)])
    return rows.map((r) => this.decode(e, r))
  }

  private async remember(name: string, id: string) {
    if (this.tentativeSlot === undefined) return
    const [prior] = await this.sql.all(`SELECT * FROM ${q(name)} WHERE "id" = ?`, [id])
    if (!this.undoSeq) {
      const [m] = await this.sql.all('SELECT COALESCE(MAX("seq"), 0) AS m FROM "_undo"')
      this.undoSeq = Number(m?.m ?? 0)
    }
    await this.sql.run('INSERT INTO "_undo" ("seq","slot","entity","id","before") VALUES (?,?,?,?,?)',
      [++this.undoSeq, this.tentativeSlot, name, id, prior ? JSON.stringify(prior, (_, v) => (typeof v === 'bigint' ? v.toString() : v)) : null])
  }

  /** Replaces the whole row (Envio `set`). `finalized` reflects whether this write is tentative. */
  async set(name: string, row: EntityRow): Promise<void> {
    const e = this.entity(name)
    await this.remember(name, row.id)
    const cols = columnFields(e)
    const values = cols.map((f) => {
      const key = refColumn(f)
      if (key === 'finalized') return encodeField(this.sql.kind, f, this.tentativeSlot === undefined)
      return encodeField(this.sql.kind, f, row[key])
    })
    const names = cols.map((f) => q(refColumn(f)))
    await this.sql.run(`DELETE FROM ${q(name)} WHERE "id" = ?`, [row.id])
    await this.sql.run(`INSERT INTO ${q(name)} (${names.join(',')}) VALUES (${names.map(() => '?').join(',')})`, values)
  }

  async delete(name: string, id: string): Promise<void> {
    await this.remember(name, id)
    await this.sql.run(`DELETE FROM ${q(name)} WHERE "id" = ?`, [id])
  }
}

function fromDb(f: Parameters<typeof decodeField>[0], v: unknown): unknown {
  const d = decodeField(f, v)
  // Handlers work in bigint for numerics, as Envio's generated types do.
  return f.type === 'BigInt' && !f.list && d !== null ? BigInt(d as string) : d
}

/** Undo every tentative write at or after `fromSlot`, newest first, restoring each row's earlier image. */
export async function rollbackTentative(sql: Sql, entities: ReadonlyMap<string, Entity>, fromSlot: bigint): Promise<number> {
  const rows = await sql.all('SELECT "seq","entity","id","before" FROM "_undo" WHERE "slot" >= ? ORDER BY "seq" DESC', [fromSlot])
  for (const u of rows) {
    const name = String(u.entity)
    if (!entities.has(name)) throw new Error(`undo: unknown entity ${name}`)
    await sql.run(`DELETE FROM ${q(name)} WHERE "id" = ?`, [String(u.id)])
    if (u.before !== null && u.before !== undefined) {
      const before = JSON.parse(String(u.before)) as Row
      const cols = Object.keys(before)
      await sql.run(`INSERT INTO ${q(name)} (${cols.map(q).join(',')}) VALUES (${cols.map(() => '?').join(',')})`, cols.map((c) => before[c] as never))
    }
  }
  await sql.run('DELETE FROM "_undo" WHERE "slot" >= ?', [fromSlot])
  return rows.length
}

/** Tentative writes become final once their slot is finalized: their undo images are no longer needed. */
export async function finalizeThrough(sql: Sql, entities: ReadonlyMap<string, Entity>, slot: bigint): Promise<void> {
  await sql.run('DELETE FROM "_undo" WHERE "slot" <= ?', [slot])
  void entities
}

export async function ensureUndo(store: Store) {
  for (const s of UNDO_DDL) await store.run(s)
}
