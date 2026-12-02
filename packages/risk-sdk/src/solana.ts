import { initSync, settlementPreview } from '@eros/preview-math'
import { address, getBase16Decoder, getI256Decoder, getU256Decoder, type Address } from '@solana/kit'
import { getSettlementViewDecoder, getViewSettlementStatusInstruction, type EngineEvent, type ViewSettlementStatusInput } from '@eros/solana-clients/engine'
import type { SolanaChain } from '@eros/chain/solana'
import { AccountingReplay } from './accounting'
import { decodeSettlementStatus, isClaimable } from './settlement'

export type SettlementPreviewInput = { lots: bigint; cashQ: bigint; priceWad: bigint }
export type SettlementPreview = { e0Q: bigint; e1Q: bigint; rawClaimQ: bigint; payoutAtoms: bigint }

/** CP02's Rust ledger and settlement kernel. Previews never authorize a payout. */
export function createSolanaRiskPreview(module: Uint8Array | WebAssembly.Module) {
  initSync({ module: module instanceof Uint8Array ? Uint8Array.from(module) : module })
  return {
    settlement(input: SettlementPreviewInput): SettlementPreview {
      const result = JSON.parse(settlementPreview(JSON.stringify(input, (_, value) => typeof value === 'bigint' ? value.toString() : value)))
      return { e0Q: BigInt(result.e0Q), e1Q: BigInt(result.e1Q), rawClaimQ: BigInt(result.rawClaimQ), payoutAtoms: BigInt(result.payoutAtoms) }
    },
  }
}

/** Replay the canonical generated event union; base58 owner identity is case-sensitive. */
export class SolanaAccountingReplay extends AccountingReplay {
  constructor() { super(owner => address(owner)) }

  applyEngineEvent(event: EngineEvent): void {
    const i = getI256Decoder().decode
    const u = getU256Decoder().decode
    if (event.__kind === 'AccountBalance') this.apply({ name: 'AccountBalance', owner: event.owner,
      value: { positionLots: event.positionLots, cashQ: i(event.cashQ), fundingCheckpointQ: i(event.fundingCheckpointQ) } })
    if (event.__kind === 'MarketBalance') this.apply({ name: 'MarketBalance', value: {
      allocationQ: u(event.allocationQ), reserveLots: event.reserveLots, reserveCashQ: i(event.reserveCashQ),
      protocolFeeQ: u(event.protocolFeeQ), keeperPayableQ: u(event.keeperPayableQ), fundingClearingQ: i(event.fundingClearingQ),
      fundingCushionQ: u(event.fundingCushionQ), fundingBudgetQ: u(event.fundingBudgetQ), oiAllLots: u(event.oiAllLots),
    } })
  }
}

/** Authoritative view through the adapter, with the existing status/claim gate semantics. */
export async function readSolanaSettlement(chain: SolanaChain, accounts: ViewSettlementStatusInput<Address, Address, Address, Address>) {
  const result = await chain.reads({ instruction: getViewSettlementStatusInstruction(accounts), decoder: getSettlementViewDecoder() })
  const u = getU256Decoder().decode
  const data = { ...result.data, settlementPriceE18: u(result.data.settlementPriceE18),
    snapshotId: `0x${getBase16Decoder().decode(result.data.snapshotId)}`,
    totalTraderPayoutAtoms: u(result.data.totalTraderPayoutAtoms), totalDeficitQ: u(result.data.totalDeficitQ) }
  return { identity: { ...await chain.reads({ identity: true }), engine: accounts.market, slot: result.slot },
    slot: result.slot, data, status: decodeSettlementStatus(data), claimable: isClaimable(data) }
}
