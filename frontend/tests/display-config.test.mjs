// Display rules: explorer links on the manifest's cluster (devnet explorer for devnet; a custom-RPC link for
// localnet), and address shortening that never case-folds.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import manifest from '../src/config/public-manifest.solana.json' with { type: 'json' };
import { solanaExplorer } from '../src/config/solana.ts';
import { shortAddr } from '../src/lib/units.ts';

test('explorer links follow the cluster; addresses and signatures are never case-folded', () => {
  const engine = manifest.programs.engine.address;
  const devnet = solanaExplorer('devnet');
  assert.equal(devnet.address(engine), `https://explorer.solana.com/address/${engine}?cluster=devnet`);
  const sig = '5'.repeat(88);
  assert.equal(devnet.tx(sig), `https://explorer.solana.com/tx/${sig}?cluster=devnet`);
  const local = solanaExplorer('localnet', 'http://127.0.0.1:8899');
  assert.equal(local.address(engine), `https://explorer.solana.com/address/${engine}?cluster=custom&customUrl=${encodeURIComponent('http://127.0.0.1:8899')}`);
  assert.throws(() => solanaExplorer('mainnet-beta'), /cluster/i, 'mainnet is not authorized');
});

test('addresses shorten to the first 6 and last 4 characters, case preserved', () => {
  const a = manifest.programs.engine.address;
  assert.equal(shortAddr(a), `${a.slice(0, 6)}…${a.slice(-4)}`);
  assert.equal(shortAddr('0x1111111111111111111111111111111111111111'), '0x1111…1111');
});
