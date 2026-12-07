// CP12: the frontend reads a market's question and rules from its consumed MarketText (EVM getQuestion / getRules).
// The vector is a ListingPack prefix Borsh-encoded by Rust (engine-tests client_layouts writes layouts.json), so the
// expected strings never come from the decoder under test.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { getMarketTextEncoder } from '../dist/oracle/index.js';
import { decodeMarketListingText } from '../dist/layouts.js';

const { oracleListingText: L } = JSON.parse(readFileSync(new URL('../layouts.json', import.meta.url), 'utf8'));
const pack = Uint8Array.from(Buffer.from(L.sample.packPrefixHex, 'hex'));
const lister = '11111111111111111111111111111111';
const account = (body: Uint8Array, totalLen = body.length, consumed = true) => {
  const header = getMarketTextEncoder().encode({ marketId: new Uint8Array(32).fill(7), lister: lister as never, totalLen, consumed });
  assert.equal(header.length, L.marketTextHeader, 'the generated header encoder matches the Rust header size');
  return Uint8Array.from([...header, ...body]);
};

test('a listed market text yields the question, rules, claim template, allow-list and feed URL Rust encoded; a lister cannot get malformed text shown', () => {
  const utf8 = (s: string) => new TextEncoder().encode(s);
  const expected = { question: L.sample.question, rules: L.sample.rules, raw: { question: utf8(L.sample.question), rules: utf8(L.sample.rules),
    claimTemplate: utf8(L.sample.claimTemplate), allowList: L.sample.allowList.map(utf8), feed: { urlTemplate: utf8(L.sample.feedUrlTemplate), urlParam: utf8(L.sample.feedUrlParam) } } };
  assert.deepEqual(decodeMarketListingText(account(pack)), expected);
  // Space allocated beyond the declared pack (accounts are sized up front) is ignored.
  assert.deepEqual(decodeMarketListingText(account(Uint8Array.from([...pack, 0, 0, 0, 0]), pack.length)), expected);

  assert.throws(() => decodeMarketListingText(account(pack, pack.length, false)), /not a listed market/);
  assert.throws(() => decodeMarketListingText(account(pack, pack.length + 1)), /Invalid market text length/);
  // Declared length cuts the rules short: the rules string would read past the pack.
  assert.throws(() => decodeMarketListingText(account(pack, L.listingArgsLen + 4 + L.sample.question.length + 4 + 3)), /Invalid market text/);
  // The question's length prefix claims more bytes than the pack holds.
  const long = pack.slice(); new DataView(long.buffer).setUint32(L.listingArgsLen, pack.length, true);
  assert.throws(() => decodeMarketListingText(account(long)), /Invalid market text/);
  // Invalid UTF-8 in the question.
  const bad = pack.slice(); bad[L.listingArgsLen + 4] = 0xff;
  assert.throws(() => decodeMarketListingText(account(bad)), TypeError);
  // An allow-list count larger than the remaining bytes could hold (each entry is at least 4 bytes).
  const at = L.listingArgsLen + 4 + utf8(L.sample.question).length + 4 + utf8(L.sample.rules).length + 4 + utf8(L.sample.claimTemplate).length;
  const many = pack.slice(); new DataView(many.buffer).setUint32(at, 0xffffffff, true);
  assert.throws(() => decodeMarketListingText(account(many)), /Invalid market text/);
  // Another account type.
  const other = account(pack); other[0] ^= 1;
  assert.throws(() => decodeMarketListingText(other), /discriminator/);
});
