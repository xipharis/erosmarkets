// CP11 task 3 (commitment) and task 4 (replay): one projection round.
//  1. Roll back every tentative write (rows written from `confirmed`, not yet finalized slots).
//  2. Apply newly finalized transactions exactly once, in (slot, position-in-block) order; `_applied` makes replay
//     idempotent and a rerun from deploySlot reproduces the same rows.
//  3. Re-apply the still-unfinalized `confirmed` tail as tentative writes with undo images. A transaction the chain
//     dropped (a skipped slot) is simply not re-applied, so its rows disappear and none are orphaned.
//  4. Record progress in Envio's `_meta` row for the chain.
import type { DecodedTransaction } from './decode.ts'
import { EntityStore, ensureUndo, rollbackTentative } from './entities.ts'
import { applyTransaction } from './handlers/index.ts'
import type { Env } from './handlers/util.ts'
import type { Store } from './store.ts'

export type Round = {
  /** Finalized transactions not yet seen by a previous round may be mixed with seen ones; seen ones are skipped. */
  finalized: DecodedTransaction[]
  /** Confirmed transactions in slots after `finalizedSlot` (the current tentative view). */
  tentative: DecodedTransaction[]
  finalizedSlot: number
  headSlot: number
  /** The backfill has reached the finalized head (Envio's `isReady`). */
  ready: boolean
}

export const PROJECTOR_DDL = [
  'CREATE TABLE IF NOT EXISTS "_applied" ("signature" TEXT PRIMARY KEY, "slot" BIGINT NOT NULL, "logIndex" BIGINT NOT NULL)',
  // Finalized transactions the scanners delivered, durably staged before a scanner cursor may advance (SD-39).
  'CREATE TABLE IF NOT EXISTS "_pending" ("signature" TEXT PRIMARY KEY, "slot" BIGINT NOT NULL, "raw" TEXT NOT NULL)',
]

const order = (a: DecodedTransaction, b: DecodedTransaction) => a.slot - b.slot || firstIndex(a) - firstIndex(b)
/** A transaction's position in its slot: the ordinal base its records were given (txIndex · MAX_RECORDS_PER_TX). */
function firstIndex(t: DecodedTransaction): number {
  const xs = [...t.events.map((e) => e.logIndex), ...t.transfers.map((x) => x.logIndex)]
  return xs.length ? Math.min(...xs) : 0
}

export class Projector {
  private constructor(private readonly store: Store, private readonly env: Env, private readonly startSlot: number) {}

  static async open(store: Store, env: Env, startSlot: number): Promise<Projector> {
    await ensureUndo(store)
    for (const s of PROJECTOR_DDL) await store.run(s)
    return new Projector(store, env, startSlot)
  }

  /** Durably stages a finalized transaction (idempotent: a redelivery keeps the first copy). */
  async stage(signature: string, slot: number, raw: string): Promise<void> {
    await this.store.transaction(async (sql) => {
      const [seen] = await sql.all('SELECT 1 AS x FROM "_pending" WHERE "signature" = ? UNION ALL SELECT 1 FROM "_applied" WHERE "signature" = ?', [signature, signature])
      if (!seen) await sql.run('INSERT INTO "_pending" ("signature","slot","raw") VALUES (?,?,?)', [signature, slot, raw])
    })
  }

  /** Staged transactions at or before the finalized slot, oldest slot first. */
  async staged(finalizedSlot: number): Promise<{ signature: string; slot: number; raw: string }[]> {
    const rows = await this.store.all('SELECT "signature","slot","raw" FROM "_pending" WHERE "slot" <= ? ORDER BY "slot","signature"', [finalizedSlot])
    return rows.map((r) => ({ signature: String(r.signature), slot: Number(r.slot), raw: String(r.raw) }))
  }

  async round(r: Round): Promise<{ applied: number; tentative: number; rolledBack: number }> {
    if (r.headSlot < r.finalizedSlot) throw new Error('head slot is behind the finalized slot')
    for (const t of r.finalized) if (t.slot > r.finalizedSlot) throw new Error(`finalized transaction ${t.signature} is after the finalized slot`)
    for (const t of r.tentative) if (t.slot <= r.finalizedSlot) throw new Error(`tentative transaction ${t.signature} is not after the finalized slot`)
    return this.store.transaction(async (sql) => {
      const rolledBack = await rollbackTentative(sql, this.store.entities, 0n)
      const w = new EntityStore(sql, this.store.entities)
      let applied = 0, records = 0
      for (const t of [...r.finalized].sort(order)) {
        const [seen] = await sql.all('SELECT 1 AS x FROM "_applied" WHERE "signature" = ?', [t.signature])
        if (seen) continue
        records += await applyTransaction(t, { w, env: this.env })
        await sql.run('INSERT INTO "_applied" ("signature","slot","logIndex") VALUES (?,?,?)', [t.signature, t.slot, firstIndex(t)])
        applied++
      }
      for (const t of r.finalized) await sql.run('DELETE FROM "_pending" WHERE "signature" = ?', [t.signature])
      let tentative = 0
      for (const t of [...r.tentative].sort(order)) {
        w.tentativeSlot = BigInt(t.slot)
        await applyTransaction(t, { w, env: this.env })
        tentative++
      }
      w.tentativeSlot = undefined
      const [prior] = await sql.all('SELECT "eventsProcessed","firstEventBlock","readyAt" FROM "_meta" WHERE "chainId" = ?', [this.env.chainId])
      const [first] = await sql.all('SELECT MIN("slot") AS s FROM "_applied"')
      const progress = r.tentative.length ? Math.max(r.finalizedSlot, ...r.tentative.map((t) => t.slot)) : r.finalizedSlot
      await sql.run('DELETE FROM "_meta" WHERE "chainId" = ?', [this.env.chainId])
      await sql.run('INSERT INTO "_meta" ("chainId","progressBlock","eventsProcessed","bufferBlock","firstEventBlock","sourceBlock","readyAt","isReady","startBlock","endBlock") VALUES (?,?,?,?,?,?,?,?,?,?)', [
        this.env.chainId, progress, Number(prior?.eventsProcessed ?? 0) + records, progress,
        first?.s === null || first?.s === undefined ? (prior?.firstEventBlock as number | null) ?? null : Number(first.s),
        r.headSlot, (prior?.readyAt as string | null | undefined) ?? (r.ready ? new Date().toISOString() : null),
        this.store.kind === 'sqlite' ? (r.ready ? 1 : 0) : String(r.ready), this.startSlot, null,
      ])
      return { applied, tentative, rolledBack }
    })
  }
}
