#!/usr/bin/env node
// Compares artifacts/port/CP12/visual/{evm,solana}/layout.json (written by e2e/support/layout.mjs).
// Horizontal layout (x, width) must match exactly for every region: that is the page grid and doesn't depend on data.
// Inside the order ticket, each control's offset from the ticket top and its height must also match, because the
// ticket shows no addresses. Vertical positions outside the ticket depend on the fixture's text (question length,
// row counts), so they are reported but not failed: the fixtures differ by chain.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
const dir = resolve(import.meta.dirname, '../../artifacts/port/CP12/visual');
const [evm, sol] = ['evm', 'solana'].map((c) => JSON.parse(readFileSync(resolve(dir, c, 'layout.json'), 'utf8')).boxes);
const inTicket = new Set(['Trade direction and outcome', 'Order type', 'Target leverage']);
const failures = [], notes = [];
for (const name of Object.keys(evm)) {
  const a = evm[name], b = sol[name];
  if (!a && !b) { notes.push(`${name}: absent on both`); continue; }
  if (!a || !b) { failures.push(`${name}: present on ${a ? 'EVM' : 'Solana'} only`); continue; }
  for (const k of ['x', 'width']) if (a[k] !== b[k]) failures.push(`${name}.${k}: EVM ${a[k]} vs Solana ${b[k]}`);
  if (inTicket.has(name)) {
    const ta = evm['Order ticket'], tb = sol['Order ticket'];
    if (a.y - ta.y !== b.y - tb.y) failures.push(`${name}: offset in ticket EVM ${a.y - ta.y} vs Solana ${b.y - tb.y}`);
    if (a.height !== b.height) failures.push(`${name}.height: EVM ${a.height} vs Solana ${b.height}`);
  } else if (a.y !== b.y || a.height !== b.height) notes.push(`${name}: y/height EVM ${a.y}/${a.height} vs Solana ${b.y}/${b.height} (data-dependent)`);
}
const report = { pass: failures.length === 0, failures, notes };
writeFileSync(resolve(dir, 'report.json'), JSON.stringify(report, null, 2) + '\n');
console.log(JSON.stringify(report, null, 2));
process.exit(report.pass ? 0 : 1);
