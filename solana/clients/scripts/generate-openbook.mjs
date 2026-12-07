#!/usr/bin/env node
// CP12 task 7: a @solana/kit client for the pinned OpenBook v2 program (the CP08 DEX), generated like the Eros
// clients, so the browser builds OpenBook instructions without web3.js/anchor. Source IDL: the pinned SDK's
// (`@openbook-dex/openbook-v2`, as used by packages/pricefeed) with the upstream account names restored, which must
// hash to `idl_sha256` in solana/tests/fixtures/openbook-pin.json (the same check as packages/pricefeed's
// native-dex test). The program id is the pin's. Usage: generate-openbook.mjs [--check]
import { createHash } from 'node:crypto';
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { createFromRoot, setFixedAccountSizesVisitor, transformU8ArraysToBytesVisitor, visit } from 'codama';
import { rootNodeFromAnchorWithoutDefaultVisitor } from '@codama/nodes-from-anchor';
import { renderVisitor } from '@codama/renderers-js';

const clients = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const repo = resolve(clients, '../..');
const check = process.argv.includes('--check');
const pin = JSON.parse(readFileSync(join(repo, 'solana/tests/fixtures/openbook-pin.json'), 'utf8'));
const sdk = join(repo, 'packages/pricefeed/node_modules/@openbook-dex/openbook-v2/dist/esm/openbook_v2.js');
const { IDL } = await import(pathToFileURL(sdk).href);
const upstream = { ...IDL, accounts: IDL.accounts.map((a) => ({ ...a, name: a.name[0].toUpperCase() + a.name.slice(1) })) };
const text = JSON.stringify(upstream, null, 2) + '\n';
const sha = createHash('sha256').update(text).digest('hex');
if (sha !== pin.idl_sha256) throw new Error(`OpenBook IDL ${sha} is not the pinned ${pin.idl_sha256}`);

const temp = mkdtempSync(join(tmpdir(), 'eros-openbook-generate-'));
try {
  let root = rootNodeFromAnchorWithoutDefaultVisitor({ ...upstream, metadata: { address: pin.program_id } });
  root = visit(root, setFixedAccountSizesVisitor());
  root = visit(root, transformU8ArraysToBytesVisitor());
  await createFromRoot(root).accept(renderVisitor(temp, { generatedFolder: 'openbook', syncPackageJson: false, importExtension: 'js',
    erasableSyntax: true, kitImportStrategy: 'rootOnly', dependencyVersions: { '@solana/kit': '8.6.0' } }));
  const generated = existsSync(join(temp, 'openbook')) ? join(temp, 'openbook') : temp;
  const target = join(clients, 'openbook');
  const list = (dir) => !existsSync(dir) ? [] : readdirSync(dir, { withFileTypes: true, recursive: true })
    .filter((e) => e.isFile()).map((e) => join(e.parentPath ?? e.path, e.name).slice(dir.length + 1)).sort();
  if (check) {
    const a = list(generated), b = list(target);
    const same = a.length === b.length && a.every((f, i) => f === b[i] && readFileSync(join(generated, f)).equals(readFileSync(join(target, f))));
    if (!same) throw new Error('solana/clients/openbook is stale: run node scripts/generate-openbook.mjs');
    console.log(`openbook client current (IDL ${sha})`);
  } else {
    rmSync(target, { recursive: true, force: true });
    cpSync(generated, target, { recursive: true });
    console.log(`wrote solana/clients/openbook (${list(target).length} files, IDL ${sha}, program ${pin.program_id})`);
  }
} finally { rmSync(temp, { recursive: true, force: true }); }
