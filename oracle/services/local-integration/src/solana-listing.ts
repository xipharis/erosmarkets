import { addDecoderSizePrefix, fixDecoderSize, getAddressDecoder, getArrayDecoder, getBooleanDecoder, getBytesDecoder,
  getStructDecoder, getU8Decoder, getU32Decoder, getU64Decoder, type ReadonlyUint8Array } from '@solana/kit'
import type { MarketCore } from '@eros/solana-clients/oracle/accounts/marketCore'
import { getMarketTextDecoder, getMarketTextSize, MARKET_TEXT_DISCRIMINATOR } from '@eros/solana-clients/oracle/accounts/marketText'
import { getAiConfigArgsDecoder } from '@eros/solana-clients/oracle/types/aiConfigArgs'
import { getMarketVenueConfigDecoder } from '@eros/solana-clients/oracle/types/marketVenueConfig'
import { bytesToHex as hex, keccak256, type Hex } from 'viem'
import type { FeedSpec } from '../../../packages/feedspec/src/index.js'
import { specHash } from '../../../packages/feedspec/src/hash.js'

const bytesToHex = (bytes: ReadonlyUint8Array) => hex(Uint8Array.from(bytes))
const hash32 = () => fixDecoderSize(getBytesDecoder(), 32)
const vector = () => addDecoderSizePrefix(getBytesDecoder(), getU32Decoder())
const string = (bytes: ReadonlyUint8Array) => new TextDecoder('utf-8', { fatal: true }).decode(Uint8Array.from(bytes))

// Canonical Borsh ListingArgs/ListingText from eros-oracle/src/listing.rs. The unchanged IDL exposes
// only the MarketText header, so read its staged pack and authenticate every byte with core.textHash.
const prefix = () => getStructDecoder([
  ['marketId', hash32()], ['windowStart', getU64Decoder()], ['windowEnd', getU64Decoder()], ['tau', getU64Decoder()],
  ['groupId', hash32()], ['groupExclusive', getBooleanDecoder()], ['hasFeed', getBooleanDecoder()],
  ['ai', getAiConfigArgsDecoder()], ['uma', getMarketVenueConfigDecoder()], ['l2DeadlineSecs', getU32Decoder()],
  ['voidSecs', getU32Decoder()], ['monitor', getAddressDecoder()], ['oiCapLots', getU64Decoder()], ['dryRunHash', hash32()], ['ambiguityLogHash', hash32()],
])
const textDecoder = () => getStructDecoder([
  ['question', vector()], ['rules', vector()], ['claimTemplate', vector()], ['allowList', getArrayDecoder(vector())],
  ['feed', getStructDecoder([
    ['urlTemplate', vector()], ['urlParam', vector()], ['authRef', hash32()], ['finalPath', vector()], ['finalValue', vector()],
    ['valuePath', vector()], ['valueType', getU8Decoder()], ['decimals', getU8Decoder()], ['op', getU8Decoder()], ['target', vector()],
    ['bufferSecs', getU32Decoder()], ['l1TimeoutSecs', getU32Decoder()],
  ])],
])

/** Shared pure decoder for Node services and the CRE WASM workflow. */
export function decodeRegistryListing(id: Hex, core: Pick<MarketCore, 'hasFeed' | 'specHash' | 'textHash'>, bytes: ReadonlyUint8Array) {
  const header = getMarketTextDecoder().decode(bytes)
  const size = getMarketTextSize()
  if (!MARKET_TEXT_DISCRIMINATOR.every((v, i) => header.discriminator[i] === v) || !header.consumed
    || bytesToHex(header.marketId) !== id.toLowerCase() || bytes.length !== size + header.totalLen) throw new Error('Incomplete registry listing text')
  const pack = bytes.subarray(size)
  if (keccak256(pack) !== bytesToHex(core.textHash)) throw new Error('Registry listing text hash mismatch')
  const [listing, offset] = prefix().read(pack, 0)
  if (bytesToHex(listing.marketId) !== id.toLowerCase() || listing.hasFeed !== core.hasFeed) throw new Error('Registry listing identity mismatch')
  const parsed = textDecoder().decode(pack, offset)
  const f = parsed.feed
  const feed: FeedSpec = { ...f, urlTemplate: string(f.urlTemplate), urlParam: string(f.urlParam), authRef: bytesToHex(f.authRef), finalPath: string(f.finalPath),
    finalValue: string(f.finalValue), valuePath: string(f.valuePath), target: string(f.target) }
  if (core.hasFeed && specHash(feed) !== bytesToHex(core.specHash)) throw new Error('Registry FeedSpec hash mismatch')
  return { question: string(parsed.question), rules: string(parsed.rules), claimTemplate: string(parsed.claimTemplate), allowList: parsed.allowList.map(string), feed }
}
