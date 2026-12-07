// Port of oracle/indexer/src/handlers/Trading.ts. Engine events arrive in EngineEvents batches (SD-18), flattened one
// per variant. Kinds keep the EVM event names; `payload` keeps the EVM ABI's keys, order and Envio's JSON rendering
// (integers as decimal strings, bytes as 0x-hex), with each value's signedness taken from that ABI.
import { readFileSync } from 'node:fs'
import { ROOT } from '../schema.ts'
import { big, hex, lc, wide, type Handler, type IndexedEvent } from './util.ts'

type AbiInput = { name: string; type: string }
function abiEvents(file: string): Map<string, AbiInput[]> {
  const raw = JSON.parse(readFileSync(ROOT + 'oracle/indexer/abis/' + file, 'utf8'))
  const abi = (Array.isArray(raw) ? raw : raw.abi) as { type: string; name: string; inputs: AbiInput[] }[]
  return new Map(abi.filter((e) => e.type === 'event').map((e) => [e.name, e.inputs]))
}
const ENGINE_ABI = abiEvents('TradingEngine.json')
const VAULT_ABI = abiEvents('TradingVault.json')

/** The EVM indexer's TradingEngine events (config.yaml). `OrdersInvalidated` is merged into AllOrdersCancelled (SD-18). */
export const ENGINE_KINDS = ['AccountRegistered', 'AccountSynced', 'AccountTakenOver', 'AllOrdersCancelled', 'CashAllocated', 'Fill', 'FloorOrdersInvalidated',
  'LiquidationOutcome', 'ObservationAccepted', 'OrderCancelled', 'OrderPlaced', 'OrderRejected', 'PairReduction', 'PairedPosting', 'PerpObservationRecorded'] as const
/** The EVM indexer's TradingVault events, by the Solana EngineEvent variant that carries each (SD-09, SD-43). */
export const VAULT_KINDS: Record<string, string> = {
  Allocation: 'Allocation', Deposit: 'Deposit', Escrowed: 'Escrowed', FeesPaid: 'FeesPaid', VaultFeesReclassified: 'FeesReclassified',
  KeeperFeeAssigned: 'KeeperFeeAssigned', Paid: 'Paid', Released: 'Released',
}
/** Solana field → EVM ABI input, where the name differs (SD-01 slots; the vault's `engine` is the market account). */
const RENAMED: Record<string, Record<string, string>> = {
  OrderPlaced: { expiryBlock: 'expirySlot' },
  '*vault': { engine: 'market' },
}

function render(kind: string, inputs: AbiInput[], data: Record<string, unknown>, vault: boolean): Record<string, unknown> {
  const out: Record<string, unknown> = {}
  for (const input of inputs) {
    const from = RENAMED[kind]?.[input.name] ?? (vault ? RENAMED['*vault']![input.name] : undefined) ?? input.name
    if (!(from in data)) throw new Error(`${kind}: no Solana field for EVM input ${input.name}`)
    const v = data[from]
    if (input.type === 'address') out[input.name] = String(v)
    else if (input.type === 'bool') out[input.name] = Boolean(v)
    else if (input.type.startsWith('bytes')) out[input.name] = hex(v)
    else if (/^u?int\d*$/.test(input.type)) {
      const signed = input.type.startsWith('int')
      out[input.name] = (v instanceof Uint8Array ? wide(v, signed) : big(v)).toString()
    } else throw new Error(`${kind}: unhandled ABI type ${input.type}`)
  }
  return out
}

const optBig = (v: unknown) => (typeof v === 'bigint' || typeof v === 'number' ? big(v) : undefined)

export const trading: Handler = async (ev: IndexedEvent, { w, env }) => {
  if (ev.program !== 'engine') return
  const engineKind = (ENGINE_KINDS as readonly string[]).includes(ev.name) ? ev.name : undefined
  const vaultKind = VAULT_KINDS[ev.name]
  if (!engineKind && !vaultKind) return
  const p = ev.data
  const base = {
    id: ev.id, chainId: env.chainId, block: ev.slot, logIndex: ev.logIndex, timestamp: ev.timestamp, txHash: ev.signature,
  }
  if (engineKind) {
    const market = ev.market
    if (!market) throw new Error(`${engineKind}: engine event without a batch market`)
    const engine = lc(market)
    const owner = typeof p.owner === 'string' ? p.owner : undefined
    const orderKey = `${env.chainId}-${engine}-${p.id}`
    const cancelled = engineKind === 'OrderCancelled' ? await w.get('TradingOrderIdentity', orderKey) : undefined
    if (engineKind === 'OrderPlaced') {
      await w.set('TradingOrderIdentity', { id: orderKey, engine, engineBase58: market, orderId: big(p.id), trader: big(p.trader) })
    }
    await w.set('TradingEvent', {
      ...base, engine, engineBase58: market, source: engine, sourceBase58: market, kind: engineKind,
      owner: owner ? lc(owner) : undefined, ownerBase58: owner,
      trader: optBig(p.trader) ?? optBig(p.target) ?? (cancelled?.trader as bigint | undefined),
      maker: optBig(p.maker) ?? optBig(p.partner),
      taker: optBig(p.taker),
      orderId: engineKind === 'OrderPlaced' || engineKind === 'OrderCancelled' ? big(p.id) : engineKind === 'Fill' ? big(p.makerOrder) : undefined,
      payload: JSON.stringify(render(engineKind, ENGINE_ABI.get(engineKind)!, p, false)),
    })
    if (engineKind === 'AccountRegistered' && owner) {
      await w.set('TradingRegistration', { id: `${env.chainId}-${engine}-${lc(owner)}`, engine, engineBase58: market, owner: lc(owner), ownerBase58: owner, trader: big(p.index) + 1n, block: ev.slot })
    }
    return
  }
  // Vault events: the vault is the engine program's collateral vault (SD-09). As Trading.ts: `engine` is the event's
  // own `engine` input (the Solana `market` field), "" for events without one (Deposit, FeesPaid). The client decoder
  // also copies its EngineEvents batch's market into every event, so `market` alone does not say the event has one.
  const ownsEngine = VAULT_ABI.get(vaultKind!)!.some((i) => i.name === 'engine')
  const market = ownsEngine && typeof p.market === 'string' ? p.market : undefined
  const owner = typeof p.owner === 'string' ? p.owner : undefined
  await w.set('TradingEvent', {
    ...base, engine: market ? lc(market) : '', engineBase58: market, source: lc(env.collateralVault), sourceBase58: env.collateralVault,
    kind: vaultKind!, owner: owner ? lc(owner) : undefined, ownerBase58: owner, trader: undefined, maker: undefined, taker: undefined, orderId: undefined,
    payload: JSON.stringify(render(vaultKind!, VAULT_ABI.get(vaultKind!)!, p, true)),
  })
}
