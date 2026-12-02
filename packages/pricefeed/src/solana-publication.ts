import { createHash } from 'node:crypto';
import { getU256Encoder, type Address, type ReadonlyUint8Array } from '@solana/kit';
import { getObservationArgsDecoder, getObservationArgsEncoder, type ObservationArgs } from '@eros/solana-clients/engine';
import { record } from './book.js';
import { inspectSnapshot, metadataIdentity, verifyEventMembership } from './collector.js';
import type { MarketConfig } from './config.js';
import { json } from './math.js';
import { DEVELOPMENT_POLICIES, permitsInvalidDepth, type SnapshotEvidence } from './publication.js';
import { parseRules, rulesHash, type RulesManifest } from './rules.js';
import { sourceTime } from './time.js';

export type SolanaPublicationBinding = {
  genesisHash: string; programAddress: Address; market: Address; marketId: Uint8Array; clusterTag: Uint8Array;
  sourceId: Uint8Array; sourceRulesHash: Uint8Array; signer: Address;
  traders: Address; observations: Address; reserve: Address; eventAuthority: Address;
  scheduledT: bigint; depthNLots: bigint; maxSpreadWad: bigint;
};
export type PreparedSolanaObservation = {
  observation: ObservationArgs; sourceMs: bigint; evidence: string; evidenceHash: string;
};
export const observationHex = (bytes: ReadonlyUint8Array) => Buffer.from(bytes).toString('hex');

/** Only the destination/signature encoding changes. Collection, metadata identity,
 * quantity rounding, impact VWAP and invalid-depth policy use the EVM functions. */
export function prepareSolanaPolymarketObservation(config: MarketConfig, inputRules: RulesManifest,
  binding: SolanaPublicationBinding, evidence: SnapshotEvidence, sequence: bigint, publishedAtMs: bigint,
  minimumHeadroomMs: bigint, lastObservedAt: bigint): PreparedSolanaObservation {
  if (config.enabled || config.destination !== null) throw new Error('SOLANA_SOURCE_ONLY_CONFIG_REQUIRED');
  if (minimumHeadroomMs <= 0n || minimumHeadroomMs > 30000n) throw new Error('BAD_PUBLICATION_HEADROOM');
  const rules = parseRules(inputRules);
  for (const [field, value] of Object.entries(DEVELOPMENT_POLICIES)) {
    if (rules[field as keyof typeof DEVELOPMENT_POLICIES].toLowerCase() !== value &&
      !(field === 'failurePolicyHash' && permitsInvalidDepth(rules))) throw new Error('UNSUPPORTED_RULES_POLICY');
  }
  const pins = { ...config.mapping, marketId: '0x' + observationHex(binding.marketId),
    sourceId: '0x' + observationHex(binding.sourceId), scheduledT: binding.scheduledT.toString(),
    depthNLots: binding.depthNLots.toString(), maxSpreadWad: binding.maxSpreadWad.toString() };
  if (config.pricing.impactMethod !== 'vwap' || config.pricing.depthNLots !== pins.depthNLots ||
    config.pricing.maxSpreadWad !== pins.maxSpreadWad || rulesHash(rules).slice(2) !== observationHex(binding.sourceRulesHash))
    throw new Error('RULES_CONFIG_MISMATCH');
  for (const [key, value] of Object.entries(pins)) {
    if (String(rules[key as keyof RulesManifest]).toLowerCase() !== value.toLowerCase()) throw new Error('RULES_CONFIG_MISMATCH');
  }
  const market = metadataIdentity(config, evidence.metadata), event = verifyEventMembership(config, evidence.event);
  const externalDigest = createHash('sha256').update(`${event.rulesDigest}:${market.rulesDigest}`).digest('hex');
  if ('0x' + externalDigest !== rules.externalRulesDigest.toLowerCase()) throw new Error('SOURCE_RULES_CHANGED');
  for (const at of [evidence.bookReceivedAtMs, evidence.metadataReceivedAtMs, evidence.eventReceivedAtMs]) {
    if (at < 0n || at > publishedAtMs) throw new Error('BAD_EVIDENCE_TIME');
  }
  const raw = record(JSON.parse(evidence.bookBody));
  const metadataAt = evidence.metadataReceivedAtMs < evidence.eventReceivedAtMs ? evidence.metadataReceivedAtMs : evidence.eventReceivedAtMs;
  const inspection = inspectSnapshot(config, raw, publishedAtMs, lastObservedAt ? lastObservedAt * 1000n : null,
    { rulesDigest: externalDigest, tradeable: market.tradeable && event.tradeable }, metadataAt, externalDigest);
  const invalid = inspection.status === 'INVALID_DEPTH' && permitsInvalidDepth(rules);
  if ((inspection.status !== 'COLLECTING' && !invalid) || !inspection.summary || !inspection.time)
    throw new Error(`OBSERVATION_UNAVAILABLE:${inspection.reason}`);
  const time = sourceTime(raw.timestamp, publishedAtMs, lastObservedAt ? lastObservedAt * 1000n : null, minimumHeadroomMs);
  if (!time.hasHeadroom) throw new Error('INSUFFICIENT_PUBLICATION_HEADROOM');
  if (!time.advanced) throw new Error('SOURCE_TIME_NOT_ADVANCED');
  const summary = inspection.summary, u256 = getU256Encoder();
  const observation = getObservationArgsDecoder().decode(getObservationArgsEncoder().encode({
    marketId: binding.marketId, sourceId: binding.sourceId, sequence, observedAt: time.observedAt,
    publishedAt: publishedAtMs / 1000n, sourceRulesHash: binding.sourceRulesHash,
    priceWad: u256.encode(invalid ? 0n : summary.priceWad!),
    impactBidWad: u256.encode(invalid ? 0n : summary.impactBidWad!),
    impactAskWad: u256.encode(invalid ? 0n : summary.impactAskWad!),
    bidDepthLots: u256.encode(summary.bidDepthLots), askDepthLots: u256.encode(summary.askDepthLots),
  }));
  const retained = json(evidence);
  return { observation, sourceMs: time.sourceMs, evidence: retained,
    evidenceHash: createHash('sha256').update(retained).digest('hex') };
}
