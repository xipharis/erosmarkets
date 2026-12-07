import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const clients = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const generate = join(clients, 'scripts/generate.mjs');
const run = (...args: string[]) => spawnSync(process.execPath, [generate, ...args], { encoding: 'utf8' });
const files = (dir: string): string[] => readdirSync(dir, { withFileTypes: true })
  .flatMap(item => item.isDirectory() ? files(join(dir, item.name)).map(name => `${item.name}/${name}`) : [item.name])
  .sort();

test('clients_regenerate_deterministically_and_refuse_modified_missing_and_unexpected_files', () => {
  const dir = mkdtempSync(join(tmpdir(), 'eros-cp09-codegen-'));
  try {
    const first = run('--out', dir);
    assert.equal(first.status, 0, first.stderr);
    const original = new Map(files(dir).map(name => [name, readFileSync(join(dir, name))]));
    const unchanged = () => {
      assert.deepEqual(files(dir), [...original.keys()]);
      for (const [name, bytes] of original) assert.deepEqual(readFileSync(join(dir, name)), bytes, name);
    };
    const second = run('--out', dir);
    assert.equal(second.status, 0, second.stderr);
    unchanged();
    assert.equal(run('--check', '--out', dir).status, 0);
    const drift: string[] = [];
    for (const [path, mutate] of [
      ['engine/index.ts', () => writeFileSync(join(dir, 'engine/index.ts'), '// drift\n')],
      ['oracle/index.ts', () => rmSync(join(dir, 'oracle/index.ts'))],
      ['native/unexpected.ts', () => writeFileSync(join(dir, 'native/unexpected.ts'), '// drift\n')],
    ] as const) {
      mutate();
      drift.push(path);
      const check = run('--check', '--out', dir);
      assert.equal(check.status, 1, `${path}: ${check.stdout}\n${check.stderr}`);
      // Earlier corruption cannot mask a missed case: every new path must be reported.
      assert.equal(check.stderr, `Generated client drift:\n${drift.map(path => `  ${path}`).join('\n')}\n`);
    }
    assert.equal(run('--out', dir).status, 0);
    unchanged();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
