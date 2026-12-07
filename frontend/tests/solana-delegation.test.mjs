// CP12 task 8: Solana delegated trading and protection, wired to the CP10 automation (fakes; no Privy app or keys).
// - The client's request for a ticket call must pass the CP10 service's own validator (`validateSolanaIntent`),
//   which is the contract between them; protection mode still refuses an order that is not reduce-only IOC.
// - The client reconciles a sent request until it is final and reports a failed one.
// - The routes: "not configured" answers without the service; a missing login is refused; a request can only be
//   reconciled by the user who made it; a request that reached the transaction journal is answered "pending" with
//   its id (reconcile, don't resend).
// Expected behaviour comes from the EVM routes' responses and CP10's request states, not from the code under test.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
// Same module instances as the route code (see solana-automation.test.mjs): mocks and error classes must match.
const load = createRequire(import.meta.url);
const { solanaPrivy } = load("../src/server/privy");
const delegation = load("../src/server/solana-delegation");
const { validateSolanaIntent } = load("../src/server/solana-automation");
const { solanaDelegatedIntent, sendSolanaDelegated } = load("../src/lib/solana/delegated");

const manifest = JSON.parse(readFileSync(new URL("../src/config/public-manifest.solana.json", import.meta.url)));
const engine = manifest.markets[0].engine, wallet = manifest.configuration.governance;
const order = (o = {}) => ({ address: engine, functionName: "placeOrder", label: "place order",
  args: [{ kind: 0, isBuy: true, reduceOnly: false, tick: 490, size: 1000n, maxFills: 8, expiryBlock: 0n, ...o }] });

test("the client's delegated request is exactly what the CP10 service accepts", () => {
  const nonce = crypto.randomUUID();
  const place = solanaDelegatedIntent(wallet, order(), 1234n, nonce);
  assert.deepEqual(validateSolanaIntent(place, manifest, "trade"), place);
  assert.deepEqual(place.place, { kind: 0, isBuy: true, reduceOnly: false, tick: 490, size: "1000", maxFills: 8, expirySlot: "0" });
  for (const call of [{ address: engine, functionName: "cancel", args: [7] }, { address: engine, functionName: "cancelAll", args: [] }]) {
    const body = solanaDelegatedIntent(wallet, call, 1234n, nonce);
    assert.deepEqual(validateSolanaIntent(body, manifest, "trade"), body);
  }
  // Protection: only reduce-only IOC (kind 1) orders.
  const protect = solanaDelegatedIntent(wallet, order({ kind: 1, reduceOnly: true }), 1234n, nonce);
  assert.deepEqual(validateSolanaIntent(protect, manifest, "protect"), protect);
  assert.throws(() => validateSolanaIntent(place, manifest, "protect"), /reduce-only IOC/);
  // Anything that moves money still needs the wallet.
  assert.throws(() => solanaDelegatedIntent(wallet, { address: engine, functionName: "withdraw", args: [1n] }, 1n, nonce), /wallet confirmation/);
});

test("the client reconciles a sent request until it is final, and reports a failed one", async () => {
  const intent = solanaDelegatedIntent(wallet, order(), 1n, crypto.randomUUID());
  const replies = [{ id: "r1", signature: "S", status: "sent", complete: false, failed: false },
    { id: "r1", signature: "S", status: "confirmed", complete: false, failed: false },
    { id: "r1", signature: "S", status: "finalized", outcome: "succeeded", complete: true, failed: false }];
  const posts = [], steps = [];
  const r = await sendSolanaDelegated(async (body) => { posts.push(body); return replies[posts.length - 1]; }, intent, (s) => steps.push(s), { waitMs: 0 });
  assert.equal(r.status, "finalized");
  assert.deepEqual(posts, [intent, { reconcile: "r1" }, { reconcile: "r1" }], "sent once, then reconciled by id (never resent)");
  await assert.rejects(sendSolanaDelegated(async () => ({ id: "r2", signature: "S", status: "finalized", outcome: "failed", complete: true, failed: true }), intent, () => {}, { waitMs: 0 }), /did not succeed \(failed\)/);
  await assert.rejects(sendSolanaDelegated(async () => ({ id: "r3", signature: null, status: "sent", complete: false, failed: false }), intent, () => {}, { waitMs: 0, attempts: 2 }), /not final yet/);
});

const request = (path, init = {}) => new Request(`http://localhost:3000${path}`, init);
const post = (path, body, token = "token") => request(path, { method: "POST", body: JSON.stringify(body),
  headers: { "content-type": "application/json", ...(token && { authorization: `Bearer ${token}` }) } });

test("routes answer 'not configured' without the automation service, as EVM does", async () => {
  delete process.env.SOLANA_AUTOMATION_CONFIG; delegation.setSolanaAutomation(undefined);
  assert.deepEqual(await (await delegation.solanaPermissionsGET(request("/api/permissions?wallet=x"))).json(), { configured: false, modes: [] });
  const trade = await delegation.solanaTradePOST(post("/api/trade", {}));
  assert.equal(trade.status, 503);
  assert.equal((await trade.json()).delivery, "rejected");
  assert.equal((await (await delegation.solanaProtectionGET(request("/api/protection?wallet=x"))).json()).configured, false);
  assert.equal((await delegation.solanaProtectionPOST(post("/api/protection", {}))).status, 503);
});

test("routes: login required, reconcile only your own request, a journaled failure is 'pending' with its id", async (t) => {
  Object.assign(process.env, { SOLANA_AUTOMATION_CONFIG: "/unused", PRIVY_SOLANA_APP_ID: "app", NEXT_PUBLIC_PRIVY_APP_ID: "app",
    PRIVY_SOLANA_APP_SECRET: "secret", PRIVY_SOLANA_TRADE_SIGNER_ID: "s1", PRIVY_SOLANA_POLICY_TRADE_ID: "p1",
    PRIVY_SOLANA_TRADE_AUTHORIZATION_PRIVATE_KEY: "k1" });
  t.after(() => { for (const k of ["SOLANA_AUTOMATION_CONFIG", "PRIVY_SOLANA_TRADE_SIGNER_ID", "PRIVY_SOLANA_POLICY_TRADE_ID", "PRIVY_SOLANA_TRADE_AUTHORIZATION_PRIVATE_KEY"]) delete process.env[k]; delegation.setSolanaAutomation(undefined); });
  t.mock.method(solanaPrivy().utils().auth(), "verifyAccessToken", async (token) => {
    if (token !== "alice-token") throw new Error("invalid token");
    return { user_id: "alice" };
  });
  const calls = [];
  const fake = {
    requestUser: (id) => (id === "alice-request" ? "alice" : "bob"),
    reconcile: async (id) => { calls.push(["reconcile", id]); return { id, signature: "S", status: "finalized", outcome: "succeeded" }; },
    trade: async (user, body) => {
      calls.push(["trade", user]);
      if (body.fail === "journaled") throw Object.assign(new Error("RPC timeout"), { delivery: "pending", requestId: "req-9" });
      throw Object.assign(new Error("Market preview is stale."), { delivery: "rejected", requestId: "req-8" });
    },
  };
  delegation.setSolanaAutomation(fake);

  const noLogin = await delegation.solanaTradePOST(post("/api/trade", { reconcile: "alice-request" }, ""));
  assert.equal(noLogin.status, 400);
  assert.match((await noLogin.json()).error, /Log in again/);

  const other = await delegation.solanaTradePOST(post("/api/trade", { reconcile: "bob-request" }, "alice-token"));
  assert.equal(other.status, 400);
  assert.deepEqual(calls, [], "another user's request is never reconciled");

  const own = await (await delegation.solanaTradePOST(post("/api/trade", { reconcile: "alice-request" }, "alice-token"))).json();
  assert.deepEqual([own.status, own.complete, own.failed], ["finalized", true, false]);

  const journaled = await delegation.solanaTradePOST(post("/api/trade", { fail: "journaled" }, "alice-token"));
  assert.equal(journaled.status, 409);
  const j = await journaled.json();
  assert.equal(j.delivery, "pending");
  assert.equal(j.requestId, "req-9", "the client is told which request to reconcile");
  assert.equal(typeof j.error, "string");

  const rejected = await delegation.solanaTradePOST(post("/api/trade", { fail: "early" }, "alice-token"));
  assert.equal(rejected.status, 400);
  const rj = await rejected.json();
  assert.equal(rj.delivery, "rejected");
  assert.equal(rj.requestId, undefined, "nothing to reconcile");
});
