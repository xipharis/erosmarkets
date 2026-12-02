import { lstat, readFile } from 'node:fs/promises';
import { createKeyPairSignerFromBytes, type Address } from '@solana/kit';

/** Explicit role and chain identity: never consumes an EVM environment key. */
export async function readSolanaRoleSigner({ path, role, expectedAddress }: {
  path: string; role: string; expectedAddress?: Address;
}) {
  if (!role.trim()) throw new Error('Solana signer role is required.');
  const stat = await lstat(path);
  if (!stat.isFile() || stat.isSymbolicLink() || (stat.mode & 0o077) !== 0 || stat.uid !== process.getuid?.()) {
    throw new Error(`Solana ${role} keypair must be a private, owner-controlled regular file.`);
  }
  const bytes: unknown = JSON.parse(await readFile(path, 'utf8'));
  if (!Array.isArray(bytes) || bytes.length !== 64 || !bytes.every(n => Number.isInteger(n) && n >= 0 && n <= 255)) {
    throw new Error(`Solana ${role} keypair must contain exactly 64 bytes.`);
  }
  const signer = await createKeyPairSignerFromBytes(Uint8Array.from(bytes));
  if (expectedAddress !== undefined && signer.address !== expectedAddress) throw new Error(`Solana ${role} key does not match its configured role address.`);
  return signer;
}
