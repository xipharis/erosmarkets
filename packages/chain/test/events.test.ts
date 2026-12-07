import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { address, getBase58Decoder, getProgramDerivedAddress } from '@solana/kit';
import { transactionEvents } from '../src/solana.ts';

// Expected bytes come from the committed IDL and Anchor's event-CPI rule:
// Anchor's EVENT_IX_TAG_LE is the u64 sha256("anchor:event")[..8] (big-endian) written
// little-endian, then come the event discriminator and its Borsh fields.
const idl = JSON.parse(readFileSync(new URL('../../../solana/idl/eros_engine.json', import.meta.url), 'utf8'));
const engine = address(idl.address);
const tag = createHash('sha256').update('anchor:event').digest().subarray(0, 8).reverse();
const bookGrown = idl.events.find((e: { name: string }) => e.name === 'BookGrown').discriminator;

test('event extraction: foreign self-CPI ignored, Eros authority enforced, engine event decoded', async () => {
  const [authority] = await getProgramDerivedAddress({ programAddress: engine, seeds: ['__event_authority'] });
  const foreign = address('Stake11111111111111111111111111111111111111');
  const [foreignAuthority] = await getProgramDerivedAddress({ programAddress: foreign, seeds: ['__event_authority'] });
  // BookGrown { market: pubkey, capacity: u32 = 7 }
  const marketBytes = Uint8Array.from(createHash('sha256').update('m').digest());
  const market = getBase58Decoder().decode(marketBytes);
  const data = getBase58Decoder().decode(Uint8Array.from([...tag, ...bookGrown, ...marketBytes, 7, 0, 0, 0]));
  const keys = [market, engine, authority, foreign, foreignAuthority];
  const inner = (programIdIndex: number, accounts: number[]) => [{ instructions: [{ programIdIndex, accounts, data }] }];
  const rows: [string, ReturnType<typeof inner>, unknown][] = [
    ['foreign program with the tag and two accounts', inner(3, [4, 0]), []],
    ['engine with a non-authority account', inner(1, [0]), /Invalid event-CPI authority/],
    ['engine with an extra account', inner(1, [2, 0]), /Invalid event-CPI authority/],
    ['engine BookGrown', inner(1, [2]),
      [{ programAddress: engine, name: 'BookGrown', data: { market, capacity: 7 } }]],
  ];
  for (const [name, instructions, expected] of rows) {
    const decoded = transactionEvents(keys, instructions);
    if (expected instanceof RegExp) await assert.rejects(decoded, expected, name);
    else assert.deepEqual(await decoded, expected, name);
  }
});
