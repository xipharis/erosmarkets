import { createHash } from 'node:crypto';
import { Ed25519Program, type Keypair, type PublicKey } from '@solana/web3.js';

export type DexPrices = {
  priceWad: bigint; impactBidWad: bigint; impactAskWad: bigint; bidDepthLots: bigint; askDepthLots: bigint;
};
export type DexObservation = DexPrices & {
  marketId: Buffer; sourceId: Buffer; sequence: bigint; observedAt: bigint; publishedAt: bigint; sourceRulesHash: Buffer;
};

export function uintLE(value: bigint, bytes: number): Buffer {
  if (value < 0n || value >= 1n << BigInt(bytes * 8)) throw new Error('UNSIGNED_INTEGER_OUT_OF_RANGE');
  return Buffer.from(value.toString(16).padStart(bytes * 2, '0'), 'hex').reverse();
}

export function word(value: Buffer): Buffer {
  if (value.length !== 32) throw new Error('EXPECTED_32_BYTES');
  return value;
}

export function encodeDexObservation(o: DexObservation): Buffer {
  if (o.sequence === 0n || o.publishedAt < o.observedAt) throw new Error('INVALID_OBSERVATION_ORDER');
  return Buffer.concat([word(o.marketId), word(o.sourceId), uintLE(o.sequence, 8), uintLE(o.observedAt, 8),
    uintLE(o.publishedAt, 8), ...[o.priceWad, o.impactBidWad, o.impactAskWad, o.bidDepthLots, o.askDepthLots]
      .map(value => uintLE(value, 32)), word(o.sourceRulesHash)]);
}

/** SD-08. This instruction must immediately precede submit_observation in the same transaction. */
export function signDexObservation(program: PublicKey, clusterTag: Buffer, encoded: Buffer, signer: Keypair) {
  if (encoded.length !== 280) throw new Error('BAD_OBSERVATION_LENGTH');
  const domain = createHash('sha256').update('eros:observation').update(program.toBuffer())
    .update(word(clusterTag)).update(uintLE(1n, 4)).digest();
  const digest = createHash('sha256').update(domain).update(encoded).digest();
  return Ed25519Program.createInstructionWithPrivateKey({ privateKey: signer.secretKey, message: digest });
}
