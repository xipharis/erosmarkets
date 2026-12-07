/** Supervises the Solana market-ops workers (keeper, makers, sampler) for one deployment. */
import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, mkdirSync, writeFileSync, renameSync, existsSync, unlinkSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { exitPolicy, redact, STABLE_RUN_MS } from './exit-policy.mjs';
import { exclusiveProcessLock } from '../../packages/solana-tx/dist/index.js';

const root = fileURLToPath(new URL('../../', import.meta.url));
const entry = join(root, 'oracle/services/market-ops/out/solana-main.js');

export function solanaExitPolicy(result) {
  if (/\b(?:[A-Z]+_)?WRITER_FENCED\b/.test(result.text ?? ''))
    return { action: 'block', reason: 'writer-fenced', scope: 'all' };
  return { ...exitPolicy(result), scope: 'group' };
}

export async function superviseSolana({ stateDir, workers }) {
  mkdirSync(stateDir, { recursive: true, mode: 0o700 });
  const lock = join(stateDir, 'supervisor.lock');
  const release = exclusiveProcessLock(lock + '.sqlite');
  try {
    // Keep a legacy PID marker while old launchers may still use the text fence.
    if (existsSync(lock)) {
      const pid = Number(readFileSync(lock, 'utf8'));
      if (!Number.isSafeInteger(pid) || pid <= 0) throw Error('INVALID_SUPERVISOR_LOCK');
      try { process.kill(pid, 0); throw Error('SOLANA_SUPERVISOR_ALREADY_RUNNING'); }
      catch (error) { if (error.code !== 'ESRCH') throw error; }
      unlinkSync(lock);
    }
    writeFileSync(lock, String(process.pid), { flag: 'wx', mode: 0o600 });
  } catch (error) { release(); throw error; }
  let stopping = false;
  const children = new Map(), blocked = new Set();
  const abort = new AbortController();
  const state = { chain: 'solana', status: 'running', workers: {} };
  const save = () => { const file = join(stateDir, 'supervisor-status.json'); writeFileSync(file + '.next', JSON.stringify(state), { mode: 0o600 }); renameSync(file + '.next', file); };
  const stop = () => { stopping = true; abort.abort(); for (const child of children.keys()) child.kill('SIGTERM'); };
  const stopGroup = group => {
    blocked.add(group);
    for (const [child, owner] of children) if (owner === group) child.kill('SIGTERM');
  };
  process.once('SIGINT', stop); process.once('SIGTERM', stop);
  try {
    await Promise.all(workers.map(async worker => {
      let restarts = 0;
      const group = worker.group ?? worker.name;
      while (!stopping && !blocked.has(group)) {
        let output = '';
        const started = Date.now(), child = spawn(process.execPath, worker.args, { cwd: root, env: process.env, stdio: ['ignore', 'pipe', 'pipe'] });
        children.set(child, group); state.workers[worker.name] = { status: 'running', pid: child.pid }; save();
        const log = chunk => { const text = redact(chunk.toString()); output = (output + text).slice(-65_536); process.stdout.write(text); };
        child.stdout.on('data', log); child.stderr.on('data', log);
        let result;
        try { result = await new Promise((done, reject) => { child.once('error', reject); child.once('close', (code, signal) => done({ code, signal })); }); }
        finally { children.delete(child); }
        if (stopping || blocked.has(group)) { state.workers[worker.name] = { status: 'stopped' }; save(); break; }
        if (Date.now() - started >= STABLE_RUN_MS) restarts = 0;
        const policy = solanaExitPolicy({ ...result, text: output, restarts });
        state.workers[worker.name] = { status: policy.action, reason: policy.reason }; save();
        if (policy.action !== 'restart') {
          state.status = 'blocked'; process.exitCode = 78; save();
          if (policy.scope === 'all') stop(); else stopGroup(group);
          break;
        }
        restarts++;
        await sleep(policy.delayMs, undefined, { signal: abort.signal }).catch(error => { if (error.name !== 'AbortError') throw error; });
      }
      if (state.workers[worker.name]?.status === 'restart') { state.workers[worker.name] = { status: 'stopped' }; save(); }
    }));
  } finally {
    stop();
    // Keep the process fence until every writer has stopped and closed its
    // journal, including when one worker failed to spawn.
    while (children.size) await sleep(100);
    try { state.status = state.status === 'blocked' ? 'blocked' : 'stopped'; save(); unlinkSync(lock); }
    finally { release(); process.removeListener('SIGINT', stop); process.removeListener('SIGTERM', stop); }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [command, input] = process.argv.slice(2);
  if (!input || !['check', 'run', 'runway'].includes(command)) throw Error('USAGE_SOLANA_SUPERVISOR_CHECK_RUN_OR_RUNWAY_CONFIG');
  const configPath = resolve(input), config = JSON.parse(readFileSync(configPath, 'utf8'));
  // Verify the deployment, independent build trust and every role key before spawning writers.
  execFileSync(process.execPath, [entry, command === 'runway' ? 'runway' : 'check', configPath], { cwd: root, stdio: 'inherit' });
  if (command === 'run') await superviseSolana({ stateDir: config.stateDir, workers: [
    { name: 'market-ops', args: [entry, 'run', configPath] },
    ...(config.publishers ?? []).map((publisher, i) => ({ name: `publisher-${i}`, args: [join(root, 'packages/pricefeed/dist/src/solana-service.js'), resolve(publisher.configPath)] })),
    ...(config.nativeTargets ?? []).map((native, i) => ({ name: `native-${i}`, args: [join(root, 'packages/pricefeed/dist/scripts/native-spot/solana-ops.js'), 'cp10-keeper', resolve(native.configPath)] })),
  ] });
}
