// CP12: type-check the app as the Solana build sees it. `next.config.ts` swaps modules by import name
// (solana-aliases.json); plain `tsc` resolves those names to the EVM files, so components were never checked
// against the Solana modules. This writes a temporary tsconfig whose exact `paths` entries win over `@/*`
// (TypeScript picks the longest matching pattern), runs tsc, and removes it.
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const base = ts.parseConfigFileTextToJson('tsconfig.json', readFileSync(join(app, 'tsconfig.json'), 'utf8')).config;
const aliases = JSON.parse(readFileSync(join(app, 'solana-aliases.json'), 'utf8'));
const tmp = join(app, 'tsconfig.solana-check.json');
// The EVM originals of swapped modules are never in a Solana bundle, and the tests exercise the EVM path.
const replaced = Object.keys(aliases).map((k) => k.replace(/^@\//, 'src/')).flatMap((k) => [`${k}.ts`, `${k}.tsx`]);
writeFileSync(tmp, JSON.stringify({ extends: './tsconfig.json', exclude: [...(base.exclude ?? []), 'tests', 'e2e', ...replaced],
  compilerOptions: { incremental: false,
  paths: { ...Object.fromEntries(Object.entries(aliases).map(([k, v]) => [k, [`./${v}`]])), ...base.compilerOptions.paths } } }, null, 2));
try { execFileSync(join(app, 'node_modules/.bin/tsc'), ['--noEmit', '-p', tmp], { cwd: app, stdio: 'inherit' }); }
catch { process.exitCode = 1; }
finally { rmSync(tmp, { force: true }); }
