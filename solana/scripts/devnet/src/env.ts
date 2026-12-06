// CP14 deployment configuration: the cluster, its RPC, the owner's decisions and the role keys.
// Keys live outside the repository (default ~/keys/eros-devnet, mode 600) and never appear in logs or records.
import { createKeyPairSignerFromBytes, type KeyPairSigner } from '@solana/kit';
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { generateKeyPairSync } from 'node:crypto';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

export const REPO = resolve(import.meta.dirname, '../../../..');
export const SOLANA = join(REPO, 'solana');

/** Cluster profiles. `local` rehearses the whole deployment on a private validator that clones the external
 * programs (Squads v4, OpenBook v2, the CRE simulation forwarder) from devnet. */
export const CLUSTERS = {
  devnet: { genesisHash: 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG' },
  local: { genesisHash: null },
} as const;
export type Cluster = keyof typeof CLUSTERS;

/** Owner decisions recorded in docs_port/STATUS.md (2026-12-06). */
export const DECISIONS = {
  squadsThreshold: 2,
  squadsMembers: 3,
  squadsTimeLockSeconds: 300,
  venueMinimumBondAtoms: 1_000_000n, // 1 test USDC
  committeeSize: 3,
  committeeThreshold: 2,
  usdcDecimals: 6,
  /** SD-10: the CRE Solana chain selector for devnet (CRE Solana guide, SPEC_DELTAS SD-08). */
  creChainSelector: 16_423_721_717_087_811_551n,
  /** Chainlink's devnet simulation forwarder (cre-cli v1.36.0 supported_chains.go). Trust set v1 (sim). */
  creSimForwarder: '7kuEAA3mSC1Tz8gQjnvH7bKFda9xSPRRin9SZbH49cNK',
  creSimForwarderState: '5Tipz3yhTBdVsDbaBxZkrp7Gjf3brGq5SKkxReefPMP7',
  /**
   * Oracle globals v2 (owner decision 2026-12-06, devnet only): v1 (the Monad testnet globals) with three timing limits
   * widened for sports feeds. bufferMaxSecs 7,200 and l1TimeoutMaxSecs 21,600 are the 2 h / 6 h the sports adapters use;
   * maxVoidSecs 2,592,000 (30 d) = maxListingHorizon 2,588,400 + the engine's 3,600 s capture grace, so a market can list
   * anywhere inside the horizon. Every other field is unchanged.
   */
  globalsV2: { bufferMaxSecs: 7_200, l1TimeoutMaxSecs: 21_600, maxVoidSecs: 2_592_000 },
} as const;

export function loadDotEnv(path = join(REPO, '.env')): Record<string, string> {
  if (!existsSync(path)) return {};
  const out: Record<string, string> = {};
  for (const line of readFileSync(path, 'utf8').split('\n')) {
    const m = /^\s*(?:export\s+)?([A-Za-z_]\w*)=(.*)$/.exec(line);
    if (m) out[m[1]!] = m[2]!.trim().replace(/^(['"])(.*)\1$/, '$2');
  }
  return out;
}

export function rpcUrl(cluster: Cluster, override?: string): string {
  if (override) return override;
  if (cluster === 'local') return 'http://127.0.0.1:18899';
  const url = process.env.SOLANA_NATIVE_RPC ?? loadDotEnv().SOLANA_NATIVE_RPC;
  if (!url) throw new Error('SOLANA_NATIVE_RPC is not set (root .env)');
  return url;
}

/** The role keys. The deployer is the program upgrade authority, engine governance, native governance and the
 * oracle lister/guardian on devnet (owner, 2026-12-06). Oracle governance is the Squads vault (SD-31). */
export const ROLES = [
  'deployer', 'squads-1', 'squads-2', 'squads-3', 'squads-create',
  'attestor', 'committee-1', 'committee-2', 'committee-3', 'watchdog', 'arbiter', 'cre-relayer',
  // Market roles (CP14 market listing): the listings' monitor and the INDEX publisher's signing key.
  'monitor', 'index-publisher',
  // Service roles (CP14 services against devnet): market-ops keeper, the two makers and the sampler; the panel relayer.
  'keeper', 'maker-buy', 'maker-sell', 'sampler', 'panel-relayer',
  // The devnet app's test-USDC faucet fee payer (frontend /api/solana-faucet; owner, 2026-12-06).
  'faucet-payer',
] as const;
export type Role = typeof ROLES[number];

export function keysDir(cluster: Cluster): string {
  const dir = process.env.EROS_DEVNET_KEYS ?? join(homedir(), 'keys', cluster === 'devnet' ? 'eros-devnet' : 'eros-local');
  if (resolve(dir).startsWith(REPO + '/')) throw new Error('SOLANA_KEYS_MUST_BE_OUTSIDE_REPOSITORY');
  return dir;
}

function keyPath(cluster: Cluster, role: Role): string {
  // The devnet deployer was created first, at ~/keys/eros-devnet-deployer.json (2026-12-06).
  if (cluster === 'devnet' && role === 'deployer' && !process.env.EROS_DEVNET_KEYS) {
    return join(homedir(), 'keys', 'eros-devnet-deployer.json');
  }
  return join(keysDir(cluster), `${role}.json`);
}

/** Generates a missing role key (ed25519, Solana CLI JSON format, mode 600); never overwrites one. */
export function ensureKey(cluster: Cluster, role: Role): boolean {
  const path = keyPath(cluster, role);
  if (existsSync(path)) return false;
  mkdirSync(resolve(path, '..'), { recursive: true, mode: 0o700 });
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const seed = privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32);
  const pub = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  writeFileSync(path, JSON.stringify([...seed, ...pub]), { mode: 0o600, flag: 'wx' });
  chmodSync(path, 0o600);
  return true;
}

export function keyBytes(cluster: Cluster, role: Role): Uint8Array {
  const path = keyPath(cluster, role);
  if (!existsSync(path)) throw new Error(`missing key for role ${role}; run: deploy.ts keys`);
  const bytes = Uint8Array.from(JSON.parse(readFileSync(path, 'utf8')) as number[]);
  if (bytes.length !== 64) throw new Error(`key for role ${role} is not a 64-byte Solana keypair`);
  return bytes;
}

export const signer = (cluster: Cluster, role: Role): Promise<KeyPairSigner> =>
  createKeyPairSignerFromBytes(keyBytes(cluster, role));

export const deployerKeyPath = (cluster: Cluster) => keyPath(cluster, 'deployer');

/** Deploy buffer keys (one per program), in the same keys directory. */
export const bufferKeyPath = (name: string) => join(keysDir(currentCluster()), `${name}.json`);
let cluster_: Cluster | undefined;
export const setCluster = (c: Cluster) => { cluster_ = c; };
const currentCluster = () => { if (!cluster_) throw new Error('cluster not set'); return cluster_; };
export function ensureBufferKey(name: string) {
  const path = bufferKeyPath(name);
  if (existsSync(path)) return;
  mkdirSync(resolve(path, '..'), { recursive: true, mode: 0o700 });
  const { privateKey, publicKey } = generateKeyPairSync('ed25519');
  const seed = privateKey.export({ format: 'der', type: 'pkcs8' }).subarray(-32);
  const pub = publicKey.export({ format: 'der', type: 'spki' }).subarray(-32);
  writeFileSync(path, JSON.stringify([...seed, ...pub]), { mode: 0o600, flag: 'wx' });
}
