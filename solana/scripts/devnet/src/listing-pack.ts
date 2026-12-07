// The Borsh ListingPack staged into the oracle's MarketText (SD-15): oracle ListingArgs, ListingText, then the engine
// ListingArgs (eros-oracle/src/listing.rs). Field order mirrors the shared decoder the services use
// (oracle/services/local-integration/src/solana-listing.ts decodeRegistryListing); the engine part uses the generated
// client's encoder. `create_market` re-parses these bytes on chain, so an encoding mistake fails the listing.
import {
  addEncoderSizePrefix, fixEncoderSize, getAddressEncoder, getArrayEncoder, getBooleanEncoder, getBytesEncoder,
  getStructEncoder, getU8Encoder, getU32Encoder, getU64Encoder, type Address, type ReadonlyUint8Array,
} from '@solana/kit';
import { getAiConfigArgsEncoder, type AiConfigArgsArgs } from '@eros/solana-clients/oracle/types/aiConfigArgs';
import { getMarketVenueConfigEncoder, type MarketVenueConfigArgs } from '@eros/solana-clients/oracle/types/marketVenueConfig';
import { getListingArgsEncoder, type ListingArgsArgs } from '@eros/solana-clients/engine';

const hash32 = () => fixEncoderSize(getBytesEncoder(), 32);
const vector = () => addEncoderSizePrefix(getBytesEncoder(), getU32Encoder());
const utf8 = (s: string) => new TextEncoder().encode(s);

export type OracleListing = {
  marketId: ReadonlyUint8Array; windowStart: bigint; windowEnd: bigint; tau: bigint; groupId: ReadonlyUint8Array;
  groupExclusive: boolean; hasFeed: boolean; ai: AiConfigArgsArgs; uma: MarketVenueConfigArgs; l2DeadlineSecs: number;
  voidSecs: number; monitor: Address; oiCapLots: bigint; dryRunHash: ReadonlyUint8Array; ambiguityLogHash: ReadonlyUint8Array;
};
export type FeedText = {
  urlTemplate: string; urlParam: string; authRef: ReadonlyUint8Array; finalPath: string; finalValue: string; valuePath: string;
  valueType: number; decimals: number; op: number; target: string; bufferSecs: number; l1TimeoutSecs: number;
};
export type ListingText = { question: string; rules: string; claimTemplate: string; allowList: string[]; feed: FeedText };

const listingEncoder = () => getStructEncoder([
  ['marketId', hash32()], ['windowStart', getU64Encoder()], ['windowEnd', getU64Encoder()], ['tau', getU64Encoder()],
  ['groupId', hash32()], ['groupExclusive', getBooleanEncoder()], ['hasFeed', getBooleanEncoder()],
  ['ai', getAiConfigArgsEncoder()], ['uma', getMarketVenueConfigEncoder()], ['l2DeadlineSecs', getU32Encoder()],
  ['voidSecs', getU32Encoder()], ['monitor', getAddressEncoder()], ['oiCapLots', getU64Encoder()], ['dryRunHash', hash32()],
  ['ambiguityLogHash', hash32()],
]);
const textEncoder = () => getStructEncoder([
  ['question', vector()], ['rules', vector()], ['claimTemplate', vector()], ['allowList', getArrayEncoder(vector())],
  ['feed', getStructEncoder([
    ['urlTemplate', vector()], ['urlParam', vector()], ['authRef', hash32()], ['finalPath', vector()], ['finalValue', vector()],
    ['valuePath', vector()], ['valueType', getU8Encoder()], ['decimals', getU8Encoder()], ['op', getU8Encoder()], ['target', vector()],
    ['bufferSecs', getU32Encoder()], ['l1TimeoutSecs', getU32Encoder()],
  ])],
]);

export function encodeListingPack(listing: OracleListing, text: ListingText, engineListing: ListingArgsArgs): Uint8Array {
  const f = text.feed;
  const parts = [
    listingEncoder().encode(listing),
    textEncoder().encode({ question: utf8(text.question), rules: utf8(text.rules), claimTemplate: utf8(text.claimTemplate),
      allowList: text.allowList.map(utf8), feed: { ...f, urlTemplate: utf8(f.urlTemplate), urlParam: utf8(f.urlParam),
        finalPath: utf8(f.finalPath), finalValue: utf8(f.finalValue), valuePath: utf8(f.valuePath), target: utf8(f.target) } }),
    getListingArgsEncoder().encode(engineListing),
  ];
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}

/** A u256 as the engine's 32 little-endian bytes. */
export function u256le(v: bigint): Uint8Array {
  if (v < 0n || v >= 1n << 256n) throw new Error('u256 out of range');
  const b = new Uint8Array(32);
  for (let i = 0; i < 32; i++) { b[i] = Number(v & 0xffn); v >>= 8n; }
  return b;
}
