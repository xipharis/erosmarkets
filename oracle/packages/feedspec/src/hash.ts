// SD-25: Solana retains the exact EVM ABI tuple and keccak256 hash.
import { encodeAbiParameters, keccak256, type Hex } from 'viem'
import type { FeedSpec } from './index'

const FEED_SPEC_TUPLE = [{
  type: 'tuple',
  components: [
    { name: 'urlTemplate', type: 'string' },
    { name: 'urlParam', type: 'string' },
    { name: 'authRef', type: 'bytes32' },
    { name: 'finalPath', type: 'string' },
    { name: 'finalValue', type: 'string' },
    { name: 'valuePath', type: 'string' },
    { name: 'valueType', type: 'uint8' },
    { name: 'decimals', type: 'uint8' },
    { name: 'op', type: 'uint8' },
    { name: 'target', type: 'string' },
    { name: 'bufferSecs', type: 'uint32' },
    { name: 'l1TimeoutSecs', type: 'uint32' },
  ],
}] as const

export function encodeFeedSpec(spec: FeedSpec): Hex {
  return encodeAbiParameters(FEED_SPEC_TUPLE, [{ ...spec, authRef: spec.authRef as Hex }])
}

export const specHash = (spec: FeedSpec): Hex => keccak256(encodeFeedSpec(spec))
