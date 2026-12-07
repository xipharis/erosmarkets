import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { getProgramDerivedAddress, getAddressEncoder } from "@solana/kit";
import { createSolanaFaucet } from "../src/server/solana-faucet.ts";

// CP14 (owner, 2026-12-06): test USDC in the devnet app. The server pays and sends the oracle's permissionless testnet
// `faucet` instruction into the user's associated token account. Expected bytes are derived here by hand: Anchor's
// discriminator sha256("global:faucet")[..8], then the amount as u64 LE; 1,000 tUSDC at 6 decimals = 1,000,000,000.
// PDA seeds from solana/idl/eros_oracle.json: the oracle config is ["oracle"], the faucet authority ["faucet"].
const ORACLE = "8F6cBj6Zi3okNKK1bo2hn6AAsVyxegwdbdjj4RTojy6v";
const MINT = "D4GrX2fARciWGRpoAKKUEkfaW5ia7y6AwbZssnaHo7Lz";
const TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const ATA_PROGRAM = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const USER = "BwSBS4CXvMt5TJA8xKZJRXfki8xTJt5YS5Syv5wfhuru";
const PAYER = "7nRU1BBrz68UaHSAJ5iYUYWpuxippwEhNjjVJ1Z1ZJ4e";
const enc = getAddressEncoder();
const pda = async (program, ...seeds) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];

function harness(overrides = {}) {
  const sent = [];
  let clock = 1_000_000;
  const handler = createSolanaFaucet({
    cluster: "devnet", upstreamUrl: "http://127.0.0.1:1", now: () => clock,
    devnetUsdc: { oracleProgram: ORACLE, mint: MINT, decimals: 6, payer: PAYER,
      send: async (instructions) => { sent.push(instructions); return `sig${sent.length}`; }, maxPerHour: 3 },
    ...overrides,
  });
  const ask = (body, headers = {}) => handler(new Request("http://localhost:3000/api/solana-faucet",
    { method: "POST", headers: { "content-type": "application/json", host: "localhost:3000", ...headers }, body: JSON.stringify(body) }));
  return { sent, ask, tick: (ms) => { clock += ms; } };
}

test("devnet_usdc_sends_create_ata_and_faucet_instruction_with_exact_bytes_and_accounts", async () => {
  const { sent, ask } = harness();
  const r = await ask({ address: USER, kind: "usdc" });
  assert.equal(r.status, 200);
  assert.deepEqual(await r.json(), { signature: "sig1", atoms: "1000000000" });
  assert.equal(sent.length, 1);
  const [createAta, faucet] = sent[0];
  const ata = await pda(ATA_PROGRAM, enc.encode(USER), enc.encode(TOKEN), enc.encode(MINT));
  // Associated token program, idempotent create (instruction 1), payer funds the account.
  assert.equal(createAta.programAddress, ATA_PROGRAM);
  assert.deepEqual([...createAta.data], [1]);
  assert.deepEqual(createAta.accounts.slice(0, 4).map((a) => a.address), [PAYER, ata, USER, MINT]);
  // Oracle faucet: discriminator, then 1,000,000,000 as u64 LE.
  assert.equal(faucet.programAddress, ORACLE);
  const want = Buffer.alloc(16);
  createHash("sha256").update("global:faucet").digest().copy(want, 0, 0, 8);
  want.writeBigUInt64LE(1_000_000_000n, 8);
  assert.deepEqual(Buffer.from(faucet.data), want);
  assert.deepEqual(faucet.accounts.map((a) => [a.address, a.role]), [
    [await pda(ORACLE, "oracle"), 0], [MINT, 1], [ata, 1], [await pda(ORACLE, "faucet"), 0], [TOKEN, 0]]);
});

test("devnet_usdc_rate_limits_each_address_per_minute_and_all_requests_per_hour", async () => {
  const { sent, ask, tick } = harness();
  assert.equal((await ask({ address: USER, kind: "usdc" })).status, 200);
  assert.equal((await ask({ address: USER, kind: "usdc" })).status, 429);          // same address within a minute
  tick(61_000);
  assert.equal((await ask({ address: USER, kind: "usdc" })).status, 200);          // after a minute
  assert.equal((await ask({ address: PAYER, kind: "usdc" })).status, 200);         // third in the hour
  assert.equal((await ask({ address: MINT, kind: "usdc" })).status, 429);          // hourly cap (3) reached
  tick(3_600_000);
  assert.equal((await ask({ address: MINT, kind: "usdc" })).status, 200);          // window moved on
  assert.equal(sent.length, 4);
});

test("a_failed_send_is_reported_and_does_not_consume_the_address_limit", async () => {
  let fail = true;
  const sent = [];
  const handler = createSolanaFaucet({ cluster: "devnet", upstreamUrl: "http://127.0.0.1:1", now: () => 5,
    devnetUsdc: { oracleProgram: ORACLE, mint: MINT, decimals: 6, payer: PAYER, maxPerHour: 10,
      send: async (ix) => { if (fail) throw new Error("blockhash not found https://secret-rpc.example/?api_key=x"); sent.push(ix); return "ok"; } } });
  const ask = () => handler(new Request("http://localhost:3000/api/solana-faucet", { method: "POST",
    headers: { "content-type": "application/json" }, body: JSON.stringify({ address: USER, kind: "usdc" }) }));
  const r = await ask();
  assert.equal(r.status, 502);
  assert.doesNotMatch(await r.text(), /secret-rpc|api_key/);                        // upstream detail is never echoed
  fail = false;
  assert.equal((await ask()).status, 200);
  assert.equal(sent.length, 1);
});

test("devnet_usdc_without_a_configured_payer_stays_unavailable_and_other_clusters_are_refused", async () => {
  const off = createSolanaFaucet({ cluster: "devnet", upstreamUrl: "http://127.0.0.1:1" });
  const req = (body, url = "http://localhost:3000/api/solana-faucet", headers = {}) =>
    new Request(url, { method: "POST", headers: { "content-type": "application/json", ...headers }, body: JSON.stringify(body) });
  const r = await off(req({ address: USER, kind: "usdc" }));
  assert.equal(r.status, 503);
  assert.match((await r.json()).error, /not available/);
  const { ask } = harness({ cluster: "mainnet" });
  assert.equal((await ask({ address: USER, kind: "usdc" })).status, 403);
  const h = harness();
  assert.equal((await h.ask({ address: USER, kind: "usdc" }, { origin: "https://evil.example" })).status, 403);
  assert.equal((await h.ask({ address: "not-an-address", kind: "usdc" })).status, 400);
  assert.equal(h.sent.length, 0);
});
