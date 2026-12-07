import { randomUUID } from 'node:crypto';
import { closeSync, lstatSync, openSync } from 'node:fs';
import { hostname } from 'node:os';
import { dirname } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { getProgramDerivedAddress, type Address, type ReadonlyUint8Array } from '@solana/kit';
import type { SolanaRpc } from './types.js';

export function assertPrivatePath(path: string, { dir }: { dir: boolean }): void {
  const stat = lstatSync(path);
  if (!(dir ? stat.isDirectory() : stat.isFile()) || stat.isSymbolicLink() ||
      (stat.mode & 0o077) !== 0 || stat.uid !== process.getuid?.()) {
    throw new Error(`Solana ${dir ? 'directory' : 'file'} must be private and owner-controlled.`);
  }
}

/** Exclusive until release/process death. Never evicts a live or foreign PID.
 * Keep the database on release; unlinking it would permit two concurrent owners. */
export function exclusiveProcessLock(path: string): () => void {
  assertPrivatePath(dirname(path), { dir: true });
  try { closeSync(openSync(path, 'wx', 0o600)); }
  catch (error) { if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error; }
  assertPrivatePath(path, { dir: false });
  const db = new DatabaseSync(path, { timeout: 1_000 }), token = randomUUID();
  try {
    db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
      CREATE TABLE IF NOT EXISTS owner(id INTEGER PRIMARY KEY CHECK(id=1), token TEXT, pid INTEGER, host TEXT) STRICT;
      BEGIN IMMEDIATE;`);
    const previous = db.prepare('SELECT token,pid,host FROM owner WHERE id=1').get();
    if (previous?.token) {
      if (previous.host !== hostname() || !Number.isSafeInteger(previous.pid) || Number(previous.pid) <= 0) {
        throw new Error('Foreign or invalid service lock requires operator reconciliation.');
      }
      let alive = true;
      try { process.kill(Number(previous.pid), 0); }
      catch (error) { if ((error as NodeJS.ErrnoException).code === 'ESRCH') alive = false; else throw error; }
      if (alive) throw new Error('Solana service already has a live writer.');
    }
    db.prepare('INSERT INTO owner VALUES(1,?,?,?) ON CONFLICT(id) DO UPDATE SET token=excluded.token,pid=excluded.pid,host=excluded.host')
      .run(token, process.pid, hostname());
    db.exec('COMMIT');
    return () => {
      if (!db.isOpen) return;
      try { db.prepare('UPDATE owner SET token=NULL,pid=NULL,host=NULL WHERE token=?').run(token); }
      finally { db.close(); }
    };
  } catch (error) { try { db.exec('ROLLBACK'); } catch {} db.close(); throw error; }
}

export const pda = async (programAddress: Address, ...seeds: (string | ReadonlyUint8Array)[]): Promise<Address> =>
  (await getProgramDerivedAddress({ programAddress, seeds }))[0];
export const bytesHex = (bytes: ReadonlyUint8Array): `0x${string}` => `0x${Buffer.from(bytes).toString('hex')}`;

/** Finalized chain time in Unix seconds, never the service's wall clock. */
export async function now(rpc: SolanaRpc): Promise<bigint> {
  const value = await rpc.getBlockTime(await rpc.getSlot({ commitment: 'finalized' }).send()).send();
  if (value === null || value < 0n) throw new Error('SOLANA_CLOCK_UNAVAILABLE');
  return value;
}
