// CP14: Render secret files for one devnet market's hosted services (solana/scripts/devnet/render-start.sh).
//   node --import tsx render-secrets.ts <slug> [--out DIR]     (default DIR: <keys>/render-secrets/<slug>, outside the repo)
// Reads this machine's service configs (<keys>/services/<slug>/), rewrites every path to the container layout
// (keypairs in /etc/secrets, state under /app/tmp/devnet/keys, deployment files under /app/tmp/devnet/devnet; the disk is mounted at /app/tmp) and
// every RPC URL to the in-container router, then writes flat files for Render's Secret Files (which have no folders).
// RPC provider URLs are never written: they go in Render environment variables (SOLANA_NATIVE_RPC, SOLANA_HISTORY_RPC).
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { homedir } from 'node:os';
import { REPO } from './src/env.ts';

const [slug] = process.argv.slice(2).filter((a) => !a.startsWith('--'));
if (!slug) throw new Error('render-secrets.ts <slug> [--out DIR]');
const keys = process.env.EROS_DEVNET_KEYS ?? join(homedir(), 'keys/eros-devnet');
const src = join(keys, 'services', slug), dev = join(REPO, 'tmp/devnet/devnet');
const outFlag = process.argv.indexOf('--out'), out = outFlag > 0 ? process.argv[outFlag + 1]! : join(keys, 'render-secrets', slug);
// Keypairs are read where the secret files are mounted (/etc/secrets, outside the repository at /app: market-ops refuses
// keys inside the repository); state stays on the disk under C_KEYS.
const C_SECRETS = '/etc/secrets', C_KEYS = '/app/tmp/devnet/keys', C_DEV = '/app/tmp/devnet/devnet', ROUTER = 'http://127.0.0.1:18999';
mkdirSync(out, { recursive: true, mode: 0o700 });

const keypairs = new Map<string, string>(); // container file name → local path
const keypair = (local: string) => {
  const name = basename(local);
  if (keypairs.has(name) && keypairs.get(name) !== local) throw new Error(`two keypairs named ${name}`);
  keypairs.set(name, local);
  return `${C_SECRETS}/${name}`;
};
const services = JSON.parse(readFileSync(join(src, 'services.env.json'), 'utf8'));
const ops = JSON.parse(readFileSync(join(src, 'market-ops.json'), 'utf8'));
const write = (name: string, value: unknown) => writeFileSync(join(out, name), JSON.stringify(value, null, 2) + '\n', { mode: 0o600 });

write('services.env.json', { ...services, rpcUrl: ROUTER, nativeManifest: `${C_DEV}/native-dex.json`,
  keeper: keypair(services.keeper), publisher: keypair(services.publisher), spotMaker: keypair(services.spotMaker), monitor: keypair(services.monitor),
  stateDir: `${C_KEYS}/services/${slug}/state` });
write('market-ops.json', { ...ops, rpcUrl: ROUTER, manifestPath: `${C_DEV}/public-manifest.solana.json`, trustPath: `${C_DEV}/trust.json`,
  stateDir: `${C_KEYS}/services/${slug}/state-market-ops`,
  roles: Object.fromEntries(Object.entries(ops.roles as Record<string, { keypairPath: string }>).map(([role, r]) => [role, { ...r, keypairPath: keypair(r.keypairPath) }])) });
for (const [name, local] of keypairs) copyFileSync(local, join(out, name));
for (const name of ['trust.json', 'native-dex.json']) copyFileSync(join(dev, name), join(out, name));
// Markers and the spot centre carry over, so the hosted maker neither splits again nor restarts the centre at the opening tick.
if (existsSync(join(src, 'split.done'))) writeFileSync(join(out, 'split.done'), '', { mode: 0o600 });
if (existsSync(join(src, 'state/spot-follow.json'))) copyFileSync(join(src, 'state/spot-follow.json'), join(out, 'spot-follow.json'));

const text = readFileSync(join(out, 'services.env.json'), 'utf8') + readFileSync(join(out, 'market-ops.json'), 'utf8');
if (/https?:\/\/(?!127\.0\.0\.1)/.test(text)) throw new Error('a remote URL was left in a config; refusing');
console.log(`Render secret files for ${slug} in ${out}:`);
for (const f of [...['services.env.json', 'market-ops.json', 'trust.json', 'native-dex.json'], ...keypairs.keys(), 'split.done', 'spot-follow.json'])
  if (existsSync(join(out, f))) console.log('  ' + f);
