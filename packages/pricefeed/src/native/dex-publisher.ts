import { type Keypair } from '@solana/web3.js';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { address, createKeyPairSignerFromBytes, getProgramDerivedAddress, getU256Decoder } from '@solana/kit';
import { getObservationArgsDecoder } from '@eros/solana-clients/engine';
import { decodeDexMarket, dexRulesHash, readDexSnapshot, inspectDexSnapshot, checkNativeMarket } from './dex.js';
import { encodeDexObservation } from './dex-observation.js';
import { type DexChain } from './dex-chain.js';
import { openSolanaPublisher, parseSolanaFeeBudget } from '../solana-service.js';
import { json } from '../math.js';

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
  c.assertWritable();
  const directory = process.env.SOLANA_PUBLISHER_STATE_DIRECTORY, rawBudget = process.env.SOLANA_PUBLISHER_FEE_BUDGET;
  if (!directory || !rawBudget) throw new Error('SOLANA_PUBLISHER_STATE_DIRECTORY_AND_FEE_BUDGET_REQUIRED');
  const [state, vault, registered, clusterTag] = await Promise.all([c.engineState(true), c.vaultState(), c.registered(), c.clusterTag()]);
  if (!state.signer.equals(signer.publicKey) || !vault.rules.equals(state.eventRulesHash) || state.scheduledT !== vault.scheduledT ||
      !state.token.equals(vault.collateral)) throw new Error('PUBLISHER_LISTING_IDENTITY_MISMATCH');
  const programAddress = address(c.engineId.toBase58()), genesisHash = await c.rpc.getGenesisHash();
  let now = await c.now() * 1000n;
  const runtime = await openSolanaPublisher({ rpcUrl: c.rpc.rpcEndpoint,
    stateDirectory: join(directory, genesisHash, c.marketId.toString('hex')),
    binding: { genesisHash, programAddress, market: address(c.engine.toBase58()), marketId: Uint8Array.from(c.marketId),
      clusterTag: Uint8Array.from(clusterTag), sourceId: Uint8Array.from(state.sourceId), sourceRulesHash: Uint8Array.from(state.rulesHash),
      signer: address(signer.publicKey.toBase58()), traders: address(state.keys.traders!.toBase58()),
      observations: address(state.keys.observations!.toBase58()), reserve: address(state.keys.reserve!.toBase58()),
      eventAuthority: (await getProgramDerivedAddress({ programAddress, seeds: ['__event_authority'] }))[0],
      scheduledT: state.scheduledT, depthNLots: state.depthNLots, maxSpreadWad: state.maxSpreadWad },
    signer: await createKeyPairSignerFromBytes(signer.secretKey), payer: await createKeyPairSignerFromBytes(feePayer.secretKey),
    budget: parseSolanaFeeBudget(JSON.parse(rawBudget)), minimumHeadroomMs: headroom, now: () => now,
    sourceState: async () => {
      const fresh = await c.engineState(true);
      if (!fresh.signer.equals(state.signer) || !fresh.rulesHash.equals(state.rulesHash) || !fresh.sourceId.equals(state.sourceId))
        throw new Error('PUBLISHER_LISTING_IDENTITY_MISMATCH');
      return { sequence: fresh.sequence, observedAt: fresh.observedAt };
    } });
  try {
    for (;;) {
      now = await c.now() * 1000n;
      let withheld: { status: string; reason: string | null; observedAt: bigint } | undefined;
      const result = await runtime.pipeline.tick(async (sequence, lastObservedAt) => {
        const snap = await readDexSnapshot(c.rpc, registered.yes), m = decodeDexMarket(snap.market);
        checkNativeMarket(m, c.yes, state.token);
        const rules = dexRulesHash({ clusterTag, marketId: c.marketId, sourceId: state.sourceId, market: registered.yes, bids: m.bids, asks: m.asks,
          yes: c.yes, no: c.no, collateral: state.token, vault: c.vault, eventRulesHash: state.eventRulesHash,
          scheduledT: state.scheduledT, depthNLots: state.depthNLots, maxSpreadWad: state.maxSpreadWad });
        if (!state.rulesHash.equals(rules)) throw new Error('SOURCE_RULES_IDENTITY_MISMATCH');
        now = await c.now() * 1000n;
        const inspected = inspectDexSnapshot(snap, { market: registered.yes, baseMint: c.yes, quoteMint: state.token, scheduledT: state.scheduledT,
          depthNLots: state.depthNLots, maxSpreadWad: state.maxSpreadWad }, now, sequence > 1n ? lastObservedAt : null, headroom);
        if (inspected.status === 'QUARANTINED') throw new Error('QUARANTINED:' + inspected.reason);
        if (!inspected.prices) {
          withheld = { status: inspected.status, reason: inspected.reason, observedAt: snap.blockTime };
          throw new Error('NATIVE_OBSERVATION_WITHHELD');
        }
        const observation = getObservationArgsDecoder().decode(encodeDexObservation({ marketId: c.marketId, sourceId: state.sourceId,
          sequence, observedAt: snap.blockTime, publishedAt: now / 1000n, ...inspected.prices, sourceRulesHash: rules }));
        const evidence = json({ snapshot: snap, inspection: { status: inspected.status, reason: inspected.reason } });
        return { observation, sourceMs: snap.blockTime * 1000n, evidence, evidenceHash: createHash('sha256').update(evidence).digest('hex') };
      }).catch(error => { if (withheld) return withheld; throw error; });
      if (!('state' in result)) return result;
      if (result.state === 'expired' || result.state === 'failed') throw new Error('NATIVE_OBSERVATION_' + result.state.toUpperCase());
      if (result.state === 'finalized') {
        const saved = runtime.journal.latest()!;
        const observation = getObservationArgsDecoder().decode(Buffer.from(saved.packet, 'base64'));
        const wide = getU256Decoder();
        const prices = { priceWad: wide.decode(observation.priceWad), impactBidWad: wide.decode(observation.impactBidWad),
          impactAskWad: wide.decode(observation.impactAskWad), bidDepthLots: wide.decode(observation.bidDepthLots), askDepthLots: wide.decode(observation.askDepthLots) };
        const inspection = JSON.parse(saved.evidence).inspection as { status: string; reason: string | null };
        return { ...inspection, sequence: result.sequence, ...prices, tx: result.signature! };
      }
      await sleep(200);
    }
  } finally { runtime.close(); }
}
