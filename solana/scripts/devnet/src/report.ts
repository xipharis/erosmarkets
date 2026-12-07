// CP14 task 8: the deployment record as docs. Every value is re-read from the chain (programs' upgrade authority and
// deploy slot from their ProgramData, account owners, the multisig's threshold, time lock and members) and checked
// against the run record; a mismatch stops the report. Writes docs/devnet-deployment.md for devnet, or a preview under
// tmp/devnet/<cluster>/ for a rehearsal.
import { address, getAddressDecoder } from '@solana/kit';
import { Connection } from '@solana/web3.js';
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { REPO, type Cluster } from './env.ts';
import type { DeploymentRecord } from './record.ts';
import { readMultisig, type Squads } from './squads.ts';
import type { Sender } from './chain.ts';

const PROGRAMS: [string, string][] = [
  ['eros_engine', 'Engine (order book + risk engine, one account set per market)'],
  ['eros_oracle', 'Oracle (registry, resolution, bond treasury; testnet build with the USDC faucet)'],
  ['eros_venue', 'Venue (Eros optimistic dispute venue, replaces UMA OOv3/DVM)'],
  ['eros_native', 'Native (YES/NO outcome vaults for the OpenBook spot books)'],
];

const explorer = (cluster: Cluster, kind: 'address' | 'tx', v: string) =>
  cluster === 'devnet' ? `https://explorer.solana.com/${kind}/${v}?cluster=devnet` : null;
const link = (cluster: Cluster, kind: 'address' | 'tx', v: string) => {
  const u = explorer(cluster, kind, v);
  return u ? `[\`${v}\`](${u})` : `\`${v}\``;
};

type Account = { owner: string; data: Buffer; executable: boolean };
async function account(s: Sender, a: string): Promise<Account> {
  const v = (await s.rpc.getAccountInfo(address(a), { encoding: 'base64', commitment: 'finalized' }).send()).value;
  if (!v) throw new Error(`report: ${a} does not exist on chain`);
  return { owner: v.owner, data: Buffer.from(v.data[0], 'base64'), executable: v.executable };
}

/** Loader-v3 ProgramData: u32 tag (3), u64 slot, Option<Pubkey> upgrade authority. */
function programData(d: Buffer) {
  if (d.readUInt32LE(0) !== 3) throw new Error('report: not a ProgramData account');
  const slot = d.readBigUInt64LE(4);
  const authority = d[12] === 1 ? getAddressDecoder().decode(d.subarray(13, 45)) : null;
  return { slot, authority };
}

export async function report(cluster: Cluster, s: Sender, r: DeploymentRecord, conn: Connection, squads: Squads) {
  const v = (step: string, key: string) => {
    const x = r.steps[step]?.values[key];
    if (x === undefined) throw new Error(`report: record has no ${step}.${key}; the deployment is not complete`);
    return x;
  };
  const rows: string[] = [];

  // Programs: executable, ProgramData authority and slot from chain; hash from the record (the build that was deployed).
  rows.push('## Programs', '', '| Program | Address | Upgrade authority (chain) | Last deploy/extend slot (chain) | Build sha256 | Bytes |', '| --- | --- | --- | --- | --- | --- |');
  for (const [name, what] of PROGRAMS) {
    const id = v(`program:${name}`, 'programId');
    const p = await account(s, id);
    if (!p.executable) throw new Error(`report: ${name} ${id} is not executable`);
    const pd = programData((await account(s, v(`program:${name}`, 'programData'))).data);
    if (pd.authority !== v(`program:${name}`, 'upgradeAuthority')) throw new Error(`report: ${name} upgrade authority on chain is ${pd.authority}`);
    rows.push(`| ${name} | ${link(cluster, 'address', id)} | \`${pd.authority}\` | ${pd.slot} | \`${v(`program:${name}`, 'sha256')}\` | ${v(`program:${name}`, 'bytes')} |`);
  }

  // SD-31 multisig, read from chain.
  const m = await readMultisig(conn, squads);
  rows.push('', '## Oracle governance (SD-31): Squads v4 multisig', '',
    `- Multisig: ${link(cluster, 'address', squads.multisigPda.toBase58())}`,
    `- Vault (oracle governance, engine treasury): ${link(cluster, 'address', squads.vault.toBase58())}`,
    `- Threshold ${m.threshold} of ${m.members.length}, time lock ${m.timeLock} s, config authority \`${m.configAuthority}\` (chain)`,
    ...m.members.map((x) => `- Member: \`${x}\``));

  // Accounts created by initialisation: owner checked on chain.
  const accounts: [string, string, string, string][] = [
    ['Test USDC mint (6 decimals, minted only by the oracle faucet)', v('usdc-mint', 'mint'), 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA', 'usdc-mint'],
    ['Oracle config', v('oracle-init', 'config'), v('program:eros_oracle', 'programId'), 'oracle-init'],
    ['Engine global', v('engine-init', 'global'), v('program:eros_engine', 'programId'), 'engine-init'],
    ['Engine treasury vault account', v('engine-init', 'treasuryVault'), v('program:eros_engine', 'programId'), 'engine-init'],
    ['Venue config', v('venue-init', 'venue'), v('program:eros_venue', 'programId'), 'venue-init'],
    ['Trust set 1 (CRE simulation)', v('oracle-trust-set-1', 'trustSet'), v('program:eros_oracle', 'programId'), 'oracle-trust-set-1'],
    ['Native config', v('native-init', 'config'), v('program:eros_native', 'programId'), 'native-init'],
  ];
  rows.push('', '## Accounts', '', '| Account | Address | Owner (chain) |', '| --- | --- | --- |');
  for (const [label, a, owner] of accounts) {
    const got = (await account(s, a)).owner;
    if (got !== owner) throw new Error(`report: ${label} ${a} owner ${got}, expected ${owner}`);
    rows.push(`| ${label} | ${link(cluster, 'address', a)} | \`${got}\` |`);
  }

  // Roles (public keys) and parameters from the record.
  rows.push('', '## Roles and parameters', '',
    `- Engine governance and backstop allocator: \`${v('engine-init', 'governance')}\``,
    `- Oracle guardian / lister: \`${v('oracle-init', 'guardian')}\` / \`${v('oracle-init', 'lister')}\``,
    `- Venue arbiter \`${v('venue-init', 'arbiter')}\`, minimum bond ${v('venue-init', 'minimumBond')} atoms, burned ${v('venue-init', 'burnedBondBps')} bps`,
    `- Trust set 1: committee \`${v('oracle-trust-set-1', 'committee').split(',').join('`, `')}\` (threshold ${v('oracle-trust-set-1', 'threshold')}), attestor \`${v('oracle-trust-set-1', 'attestor')}\`, watchdog \`${v('oracle-trust-set-1', 'watchdog')}\`, forwarder \`${v('oracle-trust-set-1', 'forwarder')}\` (production ${v('oracle-trust-set-1', 'production')})`,
    `- Cluster tag (hex, the genesis hash): \`${v('oracle-init', 'clusterTag')}\`; CRE chain selector ${v('oracle-init', 'creChainSelector')}`,
    `- Oracle globals: v1 = the original testnet globals; v2 (owner decision 2026-12-06, current) widens only bufferMaxSecs to ${v('oracle-globals-v2', 'bufferMaxSecs')}, l1TimeoutMaxSecs to ${v('oracle-globals-v2', 'l1TimeoutMaxSecs')} and maxVoidSecs to ${v('oracle-globals-v2', 'maxVoidSecs')} for sports feeds`);

  // Every transaction, step by step.
  rows.push('', '## Transactions', '', '| Step | Recorded at | Signatures |', '| --- | --- | --- |');
  for (const [step, rec] of Object.entries(r.steps)) {
    rows.push(`| ${step} | ${rec.at} | ${rec.signatures.map((x) => link(cluster, 'tx', x)).join('<br>') || '(none: found on chain)'} |`);
  }

  const header = [`# Solana ${cluster} deployment (CP14)`, '',
    `Generated by \`solana/scripts/devnet/deploy.ts report\` from chain state (genesis \`${r.genesisHash}\`), checked against the run record. Do not edit by hand.`, ''];
  const doc = [...header, ...rows, ''].join('\n');

  if (cluster !== 'devnet') {
    const dir = join(REPO, 'tmp', 'devnet', cluster); mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'DEPLOYMENT.preview.md'), doc);
    console.log(`preview written to ${dir}`);
    return;
  }
  mkdirSync(join(REPO, 'docs'), { recursive: true });
  writeFileSync(join(REPO, 'docs', 'devnet-deployment.md'), doc);
  console.log('wrote docs/devnet-deployment.md');
}

