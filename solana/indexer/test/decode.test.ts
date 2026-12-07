// The decoder on a hand-built raw transaction (getTransaction `json` shape) whose event bytes come from the generated
// encoders. Positions, ids and orders are worked out by hand from the instruction layout written here.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { address, getAddressDecoder, getBase58Decoder, getProgramDerivedAddress } from '@solana/kit'
import { getEngineEventsEventEncoder, EROS_ENGINE_PROGRAM_ADDRESS } from '@eros/solana-clients/engine'
import { getProposalRecordedEventEncoder, EROS_ORACLE_PROGRAM_ADDRESS, ON_REPORT_DISCRIMINATOR } from '@eros/solana-clients/oracle'
import { EVENT_CPI_TAG } from '@eros/solana-clients/events'
import { decodeTransaction, forwarderRawReport, TOKEN_PROGRAM, type RawTransaction } from '../src/decode.ts'

const b58 = getBase58Decoder()
const enc = (b: Uint8Array) => b58.decode(b)
const cat = (...xs: ArrayLike<number>[]) => Uint8Array.from(xs.flatMap((x) => Array.from(x)))
const authority = async (p: string) => (await getProgramDerivedAddress({ programAddress: address(p), seeds: ['__event_authority'] }))[0]

/** Valid addresses from fixed bytes. */
const addr = (n: number): string => getAddressDecoder().decode(new Uint8Array(32).fill(n))
const MINT = addr(11), OWNER = addr(12), VAULT = addr(13), MARKET = addr(14), FORWARDER = addr(15)

/** keys: 0 fee payer, 1 engine, 2 engine authority, 3 token program, 4 owner ATA, 5 vault token, 6 oracle, 7 oracle authority, 8 forwarder, 9 mint */
async function fixture(): Promise<RawTransaction> {
  const keys = [OWNER, EROS_ENGINE_PROGRAM_ADDRESS, await authority(EROS_ENGINE_PROGRAM_ADDRESS), TOKEN_PROGRAM, addr(16), addr(17), EROS_ORACLE_PROGRAM_ADDRESS, await authority(EROS_ORACLE_PROGRAM_ADDRESS), FORWARDER, MINT]
  const batch = getEngineEventsEventEncoder().encode({ market: address(MARKET), events: [
    { __kind: 'Deposit', owner: address(OWNER), atoms: new Uint8Array(32) },
    { __kind: 'OrderPlaced', id: 7, trader: 1, tick: 500, size: 2n, flags: 5, expirySlot: 0n },
  ] } as never)
  const proposal = getProposalRecordedEventEncoder().encode({ marketId: new Uint8Array(32).fill(1), outcome: 1, path: 3, evidenceHash: new Uint8Array(32).fill(2), evidenceUri: new TextEncoder().encode('ipfs://x'), attempt: 0 } as never)
  const transfer = cat([3], new Uint8Array(new BigUint64Array([1_000_000n]).buffer))
  // Forwarder report: disc(8) | u32 len | len_sigs=1 | sig(65) | raw_report(110) | context(96)
  const raw = new Uint8Array(110); raw[0] = 1; raw.fill(0xab, 1, 33); raw[107] = 0x00; raw[108] = 0x07
  const data = cat([1], new Uint8Array(65), raw, new Uint8Array(96))
  const len = new Uint8Array(4); new DataView(len.buffer).setUint32(0, data.length, true)
  const forwarderIx = cat(new Uint8Array(8).fill(9), len, data)
  return {
    slot: 321n, blockTime: 1_800_000_123n,
    transaction: { signatures: ['SigA'], message: { accountKeys: keys, instructions: [
      { programIdIndex: 1, accounts: [0, 4, 5], data: enc(Uint8Array.of(1, 2, 3)) }, // engine deposit (top 0)
      { programIdIndex: 8, accounts: [6], data: enc(forwarderIx) }, // forwarder report (top 1)
    ] } },
    meta: {
      err: null,
      innerInstructions: [
        { index: 0, instructions: [
          { programIdIndex: 3, accounts: [4, 5, 0], data: enc(transfer) }, // 0:0 SPL transfer owner → vault
          { programIdIndex: 1, accounts: [2], data: enc(cat(EVENT_CPI_TAG, batch)) }, // 0:1 engine batch (2 events)
        ] },
        { index: 1, instructions: [
          { programIdIndex: 6, accounts: [], data: enc(cat(ON_REPORT_DISCRIMINATOR, [0, 0])) }, // 1:0 on_report
          { programIdIndex: 6, accounts: [7], data: enc(cat(EVENT_CPI_TAG, proposal)) }, // 1:1 oracle event
        ] },
      ],
      preTokenBalances: [{ accountIndex: 4, mint: MINT, owner: OWNER }, { accountIndex: 5, mint: MINT, owner: VAULT }],
      postTokenBalances: [{ accountIndex: 4, mint: MINT, owner: OWNER }, { accountIndex: 5, mint: MINT, owner: VAULT }],
    },
  }
}

test('positions, ids, intra-slot order, batch flattening, transfers and reports', async () => {
  const d = await decodeTransaction(await fixture(), 4, MINT)
  assert.deepEqual([d.signature, d.slot, d.timestamp, d.feePayer], ['SigA', 321, 1_800_000_123n, OWNER])
  // Execution order: transfer (0:0), batch (0:1) ×2, on_report (1:0, no ordinal), proposal (1:1). txIndex 4 → 4000 + ordinal.
  assert.deepEqual(d.transfers, [{ id: 'SigA:0:0:0', logIndex: 4000, token: MINT, from: OWNER, to: VAULT, atoms: 1_000_000n }])
  assert.deepEqual(d.events.map((e) => [e.id, e.logIndex, e.program, e.name, e.market]), [
    ['SigA:0:1:0', 4001, 'engine', 'Deposit', MARKET], ['SigA:0:1:1', 4002, 'engine', 'OrderPlaced', MARKET],
    ['SigA:1:1:0', 4003, 'oracle', 'ProposalRecorded', undefined],
  ])
  assert.equal(d.events[1]!.data.tick, 500)
  assert.deepEqual(d.reports, [{ id: 'SigA:1:0:0', forwarder: FORWARDER, receiver: EROS_ORACLE_PROGRAM_ADDRESS, relayer: OWNER, workflowExecutionId: '0x' + 'ab'.repeat(32), reportId: '0x0007' }])
})

test('a forged event (wrong authority) and a failed transaction are refused', async () => {
  const forged = await fixture()
  const group = forged.meta!.innerInstructions![0]!.instructions as { programIdIndex: number; accounts: readonly number[]; data: string }[]
  group[1] = { ...group[1]!, accounts: [0] } // the payer instead of the program's event authority
  await assert.rejects(decodeTransaction(forged, 0, MINT), /invalid event-CPI authority/)
  const failed = await fixture()
  failed.meta!.err = { InstructionError: [0, 'Custom'] }
  await assert.rejects(decodeTransaction(failed, 0, MINT), /never indexed/)
})

test('another mint’s transfer is not a collateral transfer; the raw report layout is checked', async () => {
  const d = await decodeTransaction(await fixture(), 0, addr(18))
  assert.deepEqual(d.transfers, [])
  assert.throws(() => forwarderRawReport(new Uint8Array(20)), /bad length|too short|shorter/)
})
