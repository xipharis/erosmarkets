// One transaction → its positioned records (CP11 task 2), in execution order: each top-level instruction, then its
// inner instructions. Eros event self-CPIs are validated as CP10's `transactionEvents` validates them (only the four
// Eros programs, the program's own `__event_authority` as the only account) and decoded by CP09's generated decoder;
// engine `EngineEvents` batches are flattened (SD-18). SPL Token transfers of the collateral mint become
// CollateralTransfer records; a forwarder's report into eros-oracle's `on_report` becomes a ReportAttempt (SD-43).
import { address, getBase58Encoder, getProgramDerivedAddress } from '@solana/kit'
import { decodeAnchorEvents, EVENT_CPI_TAG } from '@eros/solana-clients/events'
import { EROS_ENGINE_PROGRAM_ADDRESS } from '@eros/solana-clients/engine'
import { EROS_ORACLE_PROGRAM_ADDRESS, ON_REPORT_DISCRIMINATOR } from '@eros/solana-clients/oracle'
import { EROS_VENUE_PROGRAM_ADDRESS } from '@eros/solana-clients/venue'
import { EROS_NATIVE_PROGRAM_ADDRESS } from '@eros/solana-clients/native'
import type { IndexedEvent } from './handlers/util.ts'

export const TOKEN_PROGRAM = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA'
const PROGRAM_NAME: Record<string, IndexedEvent['program'] | 'native'> = {
  [EROS_ENGINE_PROGRAM_ADDRESS]: 'engine', [EROS_ORACLE_PROGRAM_ADDRESS]: 'oracle', [EROS_VENUE_PROGRAM_ADDRESS]: 'venue', [EROS_NATIVE_PROGRAM_ADDRESS]: 'native',
}
/** Events per transaction, so that `txIndex · 1000 + ordinal` orders a slot within a 32-bit Int (SD-43). */
export const MAX_RECORDS_PER_TX = 1000

type RawIx = { programIdIndex: number; accounts: readonly number[]; data: string }
type TokenBalance = { accountIndex: number; mint: string; owner?: string }
export type RawTransaction = {
  slot: bigint | number
  blockTime?: bigint | number | null
  transaction: { signatures: readonly string[]; message: { accountKeys: readonly string[]; instructions: readonly RawIx[] } }
  meta: {
    err: unknown
    innerInstructions?: readonly { index: number; instructions: readonly RawIx[] }[] | null
    loadedAddresses?: { writable: readonly string[]; readonly: readonly string[] } | null
    preTokenBalances?: readonly TokenBalance[] | null
    postTokenBalances?: readonly TokenBalance[] | null
  } | null
}

export type TransferRecord = { id: string; logIndex: number; token: string; from: string; to: string; atoms: bigint }
export type ReportRecord = { id: string; forwarder: string; receiver: string; workflowExecutionId: string; reportId: string; relayer: string }
export type DecodedTransaction = {
  signature: string
  slot: number
  timestamp: bigint
  feePayer: string
  events: IndexedEvent[]
  transfers: TransferRecord[]
  reports: ReportRecord[]
}

const base58 = getBase58Encoder()
const authorities = new Map<string, Promise<string>>()
async function eventAuthority(program: string): Promise<string> {
  let a = authorities.get(program)
  if (!a) {
    a = getProgramDerivedAddress({ programAddress: address(program), seeds: ['__event_authority'] }).then(([k]) => k)
    authorities.set(program, a)
  }
  return a
}
const hex = (b: Uint8Array) => '0x' + Buffer.from(b).toString('hex')
const startsWith = (b: Uint8Array, prefix: ArrayLike<number>) => prefix.length <= b.length && Array.prototype.every.call(prefix, (x: number, i: number) => b[i] === x)

/**
 * Decodes `raw` at its position `txIndex` within its block (from getBlock). The transaction must have succeeded:
 * a failed transaction emits nothing and is never indexed (CP11 risks).
 */
export async function decodeTransaction(raw: RawTransaction, txIndex: number, collateralMint: string): Promise<DecodedTransaction> {
  if (!raw.meta) throw new Error('transaction without metadata')
  if (raw.meta.err) throw new Error('a failed transaction is never indexed')
  if (raw.blockTime === null || raw.blockTime === undefined) throw new Error('transaction without block time')
  if (!Number.isSafeInteger(txIndex) || txIndex < 0 || txIndex > 2_000_000) throw new Error('transaction index out of range')
  const keys = [...raw.transaction.message.accountKeys, ...(raw.meta.loadedAddresses?.writable ?? []), ...(raw.meta.loadedAddresses?.readonly ?? [])]
  const signature = raw.transaction.signatures[0]!
  const slot = Number(raw.slot)
  const timestamp = BigInt(raw.blockTime)
  const feePayer = keys[0]!
  const owners = new Map<number, { mint: string; owner?: string }>()
  for (const b of [...(raw.meta.preTokenBalances ?? []), ...(raw.meta.postTokenBalances ?? [])]) owners.set(b.accountIndex, { mint: b.mint, owner: b.owner })
  const out: DecodedTransaction = { signature, slot, timestamp, feePayer, events: [], transfers: [], reports: [] }
  let ordinal = 0
  const next = () => {
    if (ordinal >= MAX_RECORDS_PER_TX) throw new Error(`more than ${MAX_RECORDS_PER_TX} indexed records in ${signature}`)
    return txIndex * MAX_RECORDS_PER_TX + ordinal++
  }
  const inner = new Map((raw.meta.innerInstructions ?? []).map((g) => [g.index, g.instructions]))

  const visit = async (ix: RawIx, top: number, innerIndex: number, parent: string) => {
    const program = keys[ix.programIdIndex]!
    const data = new Uint8Array(base58.encode(ix.data))
    const position = `${signature}:${top}:${innerIndex}`
    // Eros event self-CPI.
    if (innerIndex >= 0 && startsWith(data, EVENT_CPI_TAG) && PROGRAM_NAME[program]) {
      if (ix.accounts.length !== 1 || keys[ix.accounts[0]!] !== (await eventAuthority(program))) throw new Error(`invalid event-CPI authority for ${program} in ${signature}`)
      const name = PROGRAM_NAME[program]!
      if (name === 'native') return // native market events are not part of the EVM schema
      const decoded = decodeAnchorEvents(program, data.slice(EVENT_CPI_TAG.length))
      let k = 0
      for (const e of decoded) {
        if (name === 'engine' && e.name === 'EngineEvents') {
          const batch = e.data as { market: string; events: ({ __kind: string } & Record<string, unknown>)[] }
          for (const v of batch.events) {
            const { __kind, ...fields } = v
            out.events.push({ program: 'engine', name: __kind, data: fields, id: `${position}:${k++}`, slot, logIndex: next(), timestamp, signature, feePayer, market: batch.market })
          }
        } else {
          const { discriminator, ...fields } = e.data as Record<string, unknown>
          void discriminator
          out.events.push({ program: name, name: e.name, data: fields, id: `${position}:${k++}`, slot, logIndex: next(), timestamp, signature, feePayer, market: typeof fields.market === 'string' ? fields.market : undefined })
        }
      }
      return
    }
    // SPL Token Transfer (3) / TransferChecked (12) of the collateral mint.
    if (program === TOKEN_PROGRAM && (data[0] === 3 || data[0] === 12) && data.length >= 9) {
      const amount = new DataView(data.buffer, data.byteOffset + 1, 8).getBigUint64(0, true)
      const [src, dst] = data[0] === 3 ? [ix.accounts[0], ix.accounts[1]] : [ix.accounts[0], ix.accounts[2]]
      const s = owners.get(src!), d = owners.get(dst!)
      const mint = data[0] === 12 ? keys[ix.accounts[1]!] : s?.mint ?? d?.mint
      if (mint === collateralMint) {
        if (!s?.owner || !d?.owner) throw new Error(`collateral transfer without token-account owners in ${signature}`)
        out.transfers.push({ id: `${position}:0`, logIndex: next(), token: mint, from: s.owner, to: d.owner, atoms: amount })
      }
      return
    }
    // A forwarder's report delivered to eros-oracle's on_report (CPI from the top-level forwarder instruction).
    if (program === EROS_ORACLE_PROGRAM_ADDRESS && innerIndex >= 0 && startsWith(data, ON_REPORT_DISCRIMINATOR) && parent !== EROS_ORACLE_PROGRAM_ADDRESS) {
      const topIx = raw.transaction.message.instructions[top]!
      const report = forwarderRawReport(new Uint8Array(base58.encode(topIx.data)))
      out.reports.push({ id: `${position}:0`, forwarder: parent, receiver: program, relayer: feePayer,
        workflowExecutionId: hex(report.subarray(1, 33)), reportId: hex(report.subarray(107, 109)) })
    }
  }

  const tops = raw.transaction.message.instructions
  for (let i = 0; i < tops.length; i++) {
    const topProgram = keys[tops[i]!.programIdIndex]!
    await visit(tops[i]!, i, -1, '')
    const list = inner.get(i) ?? []
    for (let j = 0; j < list.length; j++) await visit(list[j]!, i, j, topProgram)
  }
  return out
}

/**
 * The Keystone forwarder's `report(data: Vec<u8>)` (pinned chainlink-solana mock-forwarder, same layout as
 * keystone-forwarder): 8-byte discriminator, u32 length, then `len_sigs (1) | signatures (65·n) | raw_report | context (96)`.
 * raw_report: version (1) | workflow_execution_id (32) | … | report_id at 107..109.
 */
export function forwarderRawReport(ixData: Uint8Array): Uint8Array {
  if (ixData.length < 12) throw new Error('forwarder report: too short')
  const len = new DataView(ixData.buffer, ixData.byteOffset + 8, 4).getUint32(0, true)
  const data = ixData.subarray(12, 12 + len)
  if (data.length !== len || len < 1) throw new Error('forwarder report: bad length')
  const start = 1 + 65 * data[0]!
  const end = len - 96
  if (end - start < 109) throw new Error('forwarder report: raw report shorter than its 109-byte header')
  return data.subarray(start, end)
}
