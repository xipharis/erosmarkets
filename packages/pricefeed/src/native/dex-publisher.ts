import { type Keypair } from '@solana/web3.js';
import { decodeDexMarket, dexRulesHash, readDexSnapshot, inspectDexSnapshot, checkNativeMarket } from './dex.js';
import { encodeDexObservation, signDexObservation } from './dex-observation.js';
import { type DexChain } from './dex-chain.js';

/** Compute the listing commitment after governance registers the two outcome markets, before a perp listing exists. */
export async function listingRules(c: DexChain, sourceId: Buffer, depthNLots: bigint, maxSpreadWad: bigint) {
  if (sourceId.length !== 32 || sourceId.equals(Buffer.alloc(32)) || depthNLots <= 0n || maxSpreadWad > 10n ** 18n)
    throw new Error('BAD_SOURCE_RULES');
  const [vault, registered, clusterTag] = await Promise.all([c.vaultState(false), c.registered(), c.clusterTag()]);
  const a = await c.rpc.getAccountInfo(registered.yes, 'finalized');
  if (!a) throw new Error('MISSING_DEX_MARKET');
  const m = decodeDexMarket({ key: registered.yes, ...a });
  checkNativeMarket(m, c.yes, vault.collateral);
  return dexRulesHash({ clusterTag, marketId: c.marketId, sourceId, market: registered.yes, bids: m.bids, asks: m.asks,
    yes: c.yes, no: c.no, collateral: vault.collateral, vault: c.vault, eventRulesHash: vault.rules,
    scheduledT: vault.scheduledT, depthNLots, maxSpreadWad }).toString('hex');
}

export async function publish(c: DexChain, signer: Keypair, feePayer: Keypair, headroom: bigint) {
  const [state, vault, registered, clusterTag] = await Promise.all([c.engineState(), c.vaultState(), c.registered(), c.clusterTag()]);
  if (!state.signer.equals(signer.publicKey) || !vault.rules.equals(state.eventRulesHash) || state.scheduledT !== vault.scheduledT ||
      !state.token.equals(vault.collateral)) throw new Error('PUBLISHER_LISTING_IDENTITY_MISMATCH');
  const snap = await readDexSnapshot(c.rpc, registered.yes), m = decodeDexMarket(snap.market);
  checkNativeMarket(m, c.yes, state.token);
  const rules = dexRulesHash({ clusterTag, marketId: c.marketId, sourceId: state.sourceId, market: registered.yes, bids: m.bids, asks: m.asks,
    yes: c.yes, no: c.no, collateral: state.token, vault: c.vault, eventRulesHash: state.eventRulesHash,
    scheduledT: state.scheduledT, depthNLots: state.depthNLots, maxSpreadWad: state.maxSpreadWad });
  if (!state.rulesHash.equals(rules)) throw new Error('SOURCE_RULES_IDENTITY_MISMATCH');
  const now = await c.now();
  const inspected = inspectDexSnapshot(snap, { market: registered.yes, baseMint: c.yes, quoteMint: state.token, scheduledT: state.scheduledT,
    depthNLots: state.depthNLots, maxSpreadWad: state.maxSpreadWad }, now * 1000n, state.sequence ? state.observedAt : null, headroom);
  if (inspected.status === 'QUARANTINED') throw new Error('QUARANTINED:' + inspected.reason);
  if (!inspected.prices) return { status: inspected.status, reason: inspected.reason, observedAt: snap.blockTime };
  const sequence = state.sequence + 1n;
  const packet = encodeDexObservation({ marketId: c.marketId, sourceId: state.sourceId, sequence, observedAt: snap.blockTime,
    publishedAt: now, ...inspected.prices, sourceRulesHash: rules });
  return { status: inspected.status, reason: inspected.reason, sequence, ...inspected.prices,
    tx: await c.send(feePayer, [signDexObservation(c.engineId, clusterTag, packet, signer),
      c.ix('engine', 'submit_observation', state.keys, packet)]) };
}
