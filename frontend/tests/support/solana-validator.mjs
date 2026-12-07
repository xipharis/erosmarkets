// A private solana-test-validator for frontend workflow tests: random ports, a 0700 ledger directory that is
// removed afterwards, loopback only. Returns null when the Agave binary is not installed (the caller skips and
// says so; a skipped check is unverified, never passed).
import { spawn, execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, chmodSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { createServer } from 'node:net';

const bin = () => {
  for (const dir of (process.env.PATH ?? '').split(':').concat(join(homedir(), '.local/share/solana/install/active_release/bin'))) {
    try { execFileSync(join(dir, 'solana-test-validator'), ['--version'], { stdio: 'ignore' }); return join(dir, 'solana-test-validator'); } catch {}
  }
  return null;
};
const freePort = () => new Promise((ok) => { const s = createServer().listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => ok(p)); }); });

let shared, users = 0;

// With --test-isolation=none, each file keeps its own wallets and hooks while borrowing one validator.
export async function startValidator() {
  shared ??= launchValidator();
  let validator;
  try { validator = await shared; } catch (error) { shared = undefined; throw error; }
  if (!validator) { shared = undefined; return null; }
  users++;
  let released = false;
  return { url: validator.url, async stop() {
    if (released) return;
    released = true;
    if (--users === 0) {
      try { await validator.stop(); } finally { shared = undefined; }
    }
  } };
}

async function launchValidator() {
  const exe = bin();
  if (!exe) return null;
  const ledger = mkdtempSync(join(tmpdir(), 'eros-cp12-ledger-'));
  chmodSync(ledger, 0o700);
  const rpcPort = await freePort();
  // Gossip, faucet and the dynamic range (Agave 4.1 needs ≥ 26 ports) in a random 40-port window.
  const base = 20000 + Math.floor(Math.random() * 30000);
  const child = spawn(exe, ['--ledger', ledger, '--rpc-port', String(rpcPort), '--bind-address', '127.0.0.1',
    '--gossip-port', String(base), '--dynamic-port-range', `${base + 1}-${base + 30}`, '--faucet-port', String(base + 31),
    '--limit-ledger-size', '10000', '--quiet', '--reset'], { stdio: 'ignore' });
  const url = `http://127.0.0.1:${rpcPort}`;
  for (let i = 0; i < 120; i++) {
    try {
      const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getHealth' }) });
      if ((await r.json()).result === 'ok') break;
    } catch {}
    if (child.exitCode !== null) throw new Error(`solana-test-validator exited with ${child.exitCode}`);
    await sleep(500);
  }
  return {
    url,
    async stop() { child.kill('SIGTERM'); await new Promise((ok) => (child.exitCode !== null ? ok() : child.once('exit', ok))); rmSync(ledger, { recursive: true, force: true }); },
  };
}
