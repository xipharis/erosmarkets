import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const transport = ['solana-finality', 'solana-pinned-read', 'solana-rpc-proxy', 'solana-send'].map((name) => `${name}.test.mjs`);
const programs = ['solana-ticket-preview', 'solana-ui-calls', 'solana-spot'].map((name) => `${name}.test.mjs`);
const validators = new Set([...transport, ...programs]);
const mode = process.argv[2];
if (mode !== 'unit' && mode !== 'validator') throw new Error('Expected unit or validator');
const groups = mode === 'unit'
  ? [readdirSync(new URL('../', import.meta.url)).filter((name) => name.endsWith('.test.mjs') && !validators.has(name)).sort()]
  : [transport, programs];

for (const files of groups) {
  const result = spawnSync(process.execPath, ['--import', 'tsx', '--test', '--test-concurrency=1',
    ...(files === transport ? ['--test-isolation=none'] : []), ...process.argv.slice(3),
    ...files.map((name) => `tests/${name}`)], {
    cwd: fileURLToPath(new URL('../../', import.meta.url)), stdio: 'inherit',
    env: mode === 'validator' ? { ...process.env, EROS_CP12_VALIDATOR: '1' } : process.env,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) process.exit(result.status ?? 1);
}
