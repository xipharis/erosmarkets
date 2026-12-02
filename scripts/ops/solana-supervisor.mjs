/** Additive Solana process supervision; EVM worker configuration stays selectable. */
import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, mkdirSync, writeFileSync, renameSync, existsSync, unlinkSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { exitPolicy, redact, STABLE_RUN_MS } from './market-supervisor.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const loader = join(root, 'packages/solana-tx/node_modules/tsx/dist/loader.mjs');
const entry = join(root, 'oracle/services/market-ops/src/solana-main.ts');
const [command, input] = process.argv.slice(2);
if (!input || !['check', 'run', 'runway'].includes(command)) throw Error('USAGE_SOLANA_SUPERVISOR_CHECK_RUN_OR_RUNWAY_CONFIG');
const configPath = resolve(input), config = JSON.parse(readFileSync(configPath, 'utf8'));
// A successful check verifies the actual deployment, independent build trust and every role key.
execFileSync(process.execPath, ['--import', loader, entry, command === 'runway' ? 'runway' : 'check', configPath], { cwd: root, stdio: 'inherit' });
if (command === 'run') {
  mkdirSync(config.stateDir, { recursive: true, mode: 0o700 });
  const lock = join(config.stateDir, 'supervisor.lock');
  if (existsSync(lock)) {
    const pid = Number(readFileSync(lock, 'utf8'));
    if (!Number.isSafeInteger(pid) || pid <= 0) throw Error('INVALID_SUPERVISOR_LOCK');
    try { process.kill(pid, 0); throw Error('SOLANA_SUPERVISOR_ALREADY_RUNNING'); }
    catch (error) { if (error.code !== 'ESRCH') throw error; }
    unlinkSync(lock);
  }
  writeFileSync(lock, String(process.pid), { flag: 'wx', mode: 0o600 });
  const workers = [{ name: 'market-ops', args: ['--import', loader, entry, 'run', configPath] },
    ...(config.publishers ?? []).map((publisher, i) => ({ name: `publisher-${i}`, args: [join(root, 'packages/pricefeed/dist/src/solana-service.js'), resolve(publisher.configPath)] })),
    ...(config.nativeTargets ?? []).map((native, i) => ({ name: `native-${i}`, args: [join(root, 'packages/pricefeed/dist/scripts/native-spot/solana-ops.js'), 'cp10-keeper', resolve(native.configPath)] }))];
  let stopping = false;
  const children = new Set();
  const state = { chain: 'solana', status: 'running', workers: {} };
  const save = () => { const file = join(config.stateDir, 'supervisor-status.json'); writeFileSync(file + '.next', JSON.stringify(state), { mode: 0o600 }); renameSync(file + '.next', file); };
  const stop = () => { stopping = true; for (const child of children) child.kill('SIGTERM'); };
  process.once('SIGINT', stop); process.once('SIGTERM', stop);
  try {
    await Promise.all(workers.map(async worker => {
      let restarts = 0;
      while (!stopping) {
        let output = '';
        const started = Date.now(), child = spawn(process.execPath, worker.args, { cwd: root, env: process.env, stdio: ['ignore', 'pipe', 'pipe'] });
        children.add(child); state.workers[worker.name] = { status: 'running', pid: child.pid }; save();
        const log = chunk => { const text = redact(chunk.toString()); output = (output + text).slice(-65_536); process.stdout.write(text); };
        child.stdout.on('data', log); child.stderr.on('data', log);
        let result;
        try { result = await new Promise((done, reject) => { child.once('error', reject); child.once('close', (code, signal) => done({ code, signal })); }); }
        finally { children.delete(child); }
        if (stopping) break;
        if (Date.now() - started >= STABLE_RUN_MS) restarts = 0;
        const policy = exitPolicy({ ...result, text: output, restarts });
        state.workers[worker.name] = { status: policy.action, reason: policy.reason }; save();
        if (policy.action !== 'restart') { state.status = 'blocked'; process.exitCode = 78; stop(); break; }
        restarts++; await sleep(policy.delayMs);
      }
    }));
  } finally {
    stop();
    // Keep the process fence until every writer has stopped and closed its
    // journal, including when one worker failed to spawn.
    while (children.size) await sleep(100);
    state.status = state.status === 'blocked' ? 'blocked' : 'stopped'; save(); unlinkSync(lock);
    process.removeListener('SIGINT', stop); process.removeListener('SIGTERM', stop);
  }
}
