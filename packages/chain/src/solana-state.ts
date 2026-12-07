import {
  createDecoder, fixDecoderSize, getBooleanDecoder, getBytesDecoder, getStructDecoder, getU8Decoder,
  type Decoder, type ReadonlyUint8Array,
} from '@solana/kit';

export type OracleGroup = {
  groupId: ReadonlyUint8Array;
  exclusive: boolean;
  yesLockHolder: ReadonlyUint8Array;
  finalYes: ReadonlyUint8Array;
  bump: number;
};

/** Group is an unchecked-account input in the IDL; its canonical Borsh type is
 * eros-oracle/src/listing.rs::Group. Callers also check owner and canonical PDA.
 */
export async function getOracleGroupDecoder(): Promise<Decoder<OracleGroup>> {
  const discriminator = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode('account:Group'))).slice(0, 8);
  const bytes32 = fixDecoderSize(getBytesDecoder(), 32);
  const body = getStructDecoder([
    ['groupId', bytes32], ['exclusive', getBooleanDecoder()], ['yesLockHolder', bytes32],
    ['finalYes', bytes32], ['bump', getU8Decoder()],
  ]);
  return createDecoder({ read: (data, offset) => {
    const bytes = data.subarray(offset);
    if (bytes.length !== 106 || !discriminator.every((byte, i) => bytes[i] === byte) || bytes[40] > 1) {
      throw new Error('Invalid oracle Group account.');
    }
    return [body.decode(bytes, 8), data.length];
  } });
}
