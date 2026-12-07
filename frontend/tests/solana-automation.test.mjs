import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { address, getProgramDerivedAddress } from "@solana/kit";
import { getSetComputeUnitLimitInstruction } from "@solana-program/compute-budget";
import { expectedSolanaPolicy, solanaPolicyMatches } from "../src/server/policy.ts";
import { SolanaAutomation, validateSolanaIntent } from "../../services/automation/solana.ts";
import { createRequire } from "node:module";
// SolanaAutomation (via services/automation, CommonJS) loads `src/server/privy` through require; an ESM import
// here would be a second module instance with its own Privy client, so mocks would miss and calls reach Privy.
const load = createRequire(import.meta.url);
const { solanaPrivy } = load("../src/server/privy");
// Likewise PublicError: the service recognises only its own module instance's class.
const { PublicError } = load("../src/lib/public-error");

const manifest = JSON.parse(readFileSync(new URL("../src/config/public-manifest.solana.json", import.meta.url)));
const idl = JSON.parse(readFileSync(new URL("../../solana/idl/eros_engine.json", import.meta.url)));

// Structural checks against canonical IDL and hand-authored requirements. These
// are not a Privy policy-enforcement test: no remote app is configured here.
test("solana_delegation_policies_reject_widened_instructions_and_markets", () => {
  const caps = { trade: "1234", protect: "5" };
  for (const mode of ["trade", "protect"]) {
    const cap = caps[mode], policy = expectedSolanaPolicy(mode, manifest, cap);
    assert.equal(policy.chain_type, "solana");
    assert.equal(policy.rules.length, 5);
    assert.equal(solanaPolicyMatches(policy, mode, manifest, cap), true);
    for (const [index, name] of ["place_order", "cancel", "cancel_all"].entries()) {
      const rule = policy.rules[index];
      assert.equal(rule.method, "signTransaction");
      assert.equal(rule.action, "ALLOW");
      assert.deepEqual(rule.conditions[0], { field_source: "solana_program_instruction", field: "programId", operator: "eq", value: manifest.programs.engine.address });
      assert.deepEqual(rule.conditions[1].idl.instructions, [idl.instructions.find(i => i.name === name)]);
      assert.equal(rule.conditions[1].field, "instruction_name");
      assert.equal(rule.conditions[1].value, name);
      assert.equal(rule.conditions[2].field, `${name}.accounts.core.market`);
      assert.deepEqual(rule.conditions[2].value, manifest.markets.map(m => m.engine));
      if (name === "place_order") assert.deepEqual(rule.conditions[1].idl.types, [idl.types.find(t => t.name === "PlaceArgs")]);
      if (mode === "protect" && name === "place_order") {
        assert.equal(rule.conditions[3].field, "place_order.args.args.reduce_only");
        assert.equal(rule.conditions[3].value, "true");
        assert.equal(rule.conditions[4].field, "place_order.args.args.kind");
        assert.equal(rule.conditions[4].value, "1");
      }
    }
    for (const [index, name, discriminator, field, type, limit] of [
      [3, "set_compute_unit_limit", 2, "units", "u32", "1400000"],
      [4, "set_compute_unit_price", 3, "micro_lamports", "u64", cap],
    ]) {
      const rule = policy.rules[index];
      assert.equal(rule.method, "signTransaction");
      assert.equal(rule.action, "ALLOW");
      assert.equal(rule.conditions.length, 3);
      assert.deepEqual(rule.conditions[0], { field_source: "solana_program_instruction", field: "programId", operator: "eq",
        value: getSetComputeUnitLimitInstruction({ units: 1400000 }).programAddress });
      assert.equal(rule.conditions[1].field, "instruction_name");
      assert.equal(rule.conditions[1].value, name);
      assert.deepEqual(rule.conditions[1].idl, { instructions: [{ name, discriminator: [discriminator], accounts: [], args: [{ name: field, type }] }] });
      assert.equal(rule.conditions[2].field, `${name}.args.${field}`);
      assert.equal(rule.conditions[2].operator, "lte");
      assert.equal(rule.conditions[2].value, limit);
    }
    for (const mutate of [
      p => p.rules.push({ action: "ALLOW", method: "signMessage", conditions: [] }),
      p => p.rules[0].conditions.shift(),
      p => p.rules[0].conditions[2].value.push(manifest.programs.oracle.address),
      p => p.rules[0].conditions[1].idl.instructions[0].accounts.reverse(),
      p => p.rules[0].method = "signAndSendTransaction",
      p => p.rules[3].conditions[2].value = "1400001",
      p => p.rules[4].conditions[2].value = (BigInt(cap) + 1n).toString(),
      p => p.rules[4].conditions[2].operator = "gte",
      p => p.rules[3].conditions.splice(1),
      p => p.rules[3].conditions[1].idl.instructions[0].discriminator = [1],
      p => p.rules[3].conditions[1].value = "request_heap_frame",
    ]) {
      const widened = structuredClone(policy); mutate(widened);
      assert.equal(solanaPolicyMatches(widened, mode, manifest, cap), false);
    }
    for (const missing of [undefined, "", "-1", "18446744073709551616"]) assert.throws(() => expectedSolanaPolicy(mode, manifest, missing));
    assert.equal(solanaPolicyMatches(policy, mode, manifest, "0"), false);
  }
  const protect = expectedSolanaPolicy("protect", manifest, caps.protect);
  protect.rules[0].conditions[3].value = "false";
  assert.equal(solanaPolicyMatches(protect, "protect", manifest, caps.protect), false);
});

// Privy stores a policy's rules in its own order (observed 2026-12-04 on the owner's app: trade came back as cancel,
// set_compute_unit_limit, cancel_all, set_compute_unit_price, place_order). Rules are an allow-set, so the order
// carries no meaning; the set itself must still match exactly.
test("solana_policy_matches_privy_reordered_rules_but_not_a_different_set", () => {
  const cap = "0";
  for (const mode of ["trade", "protect"]) {
    const policy = expectedSolanaPolicy(mode, manifest, cap);
    const reordered = structuredClone(policy);
    reordered.rules = [1, 3, 2, 4, 0].map(i => ({ id: `rule-${i}`, ...policy.rules[i] }));
    assert.equal(solanaPolicyMatches({ ...reordered, id: "policy", owner_id: null, created_at: 1 }, mode, manifest, cap), true);
    const swapped = structuredClone(policy); swapped.rules[0] = structuredClone(policy.rules[1]); // same count, one rule twice
    assert.equal(solanaPolicyMatches(swapped, mode, manifest, cap), false);
    const doubled = structuredClone(policy); doubled.rules.push(structuredClone(policy.rules[2]));
    assert.equal(solanaPolicyMatches(doubled, mode, manifest, cap), false);
  }
});

test("solana_request_validation_preserves_policy_bounds", () => {
  const input = { chain: "solana", wallet: manifest.configuration.governance, engine: manifest.markets[0].engine,
    previewSlot: "1000", clientNonce: "protection_request_001", action: "placeOrder",
    place: { kind: 1, isBuy: false, reduceOnly: true, tick: 380, size: "1000", maxFills: 8, expirySlot: "1150" } };
  assert.deepEqual(validateSolanaIntent(input, manifest, "protect"), input);
  for (const bad of [
    { ...input, wallet: "0x" + "ab".repeat(20) },
    { ...input, engine: manifest.programs.oracle.address },
    { ...input, action: "transfer" },
    { ...input, place: { ...input.place, reduceOnly: false } },
    { ...input, place: { ...input.place, kind: 0 } },
    { ...input, place: { ...input.place, size: "18446744073709551616" } },
    { ...input, maxTransactions: "999999" },
    { ...input, unexpected: true },
  ]) assert.throws(() => validateSolanaIntent(bad, manifest, "protect"));
});

test("solana_automation_reopens_requests_and_reconciles_original_signature", async (t) => {
  const directory = mkdtempSync(join(tmpdir(), "eros-solana-automation-"));
  const path = join(directory, "requests.sqlite");
  let store = new DatabaseSync(path), stages = [];
  store.exec("CREATE TABLE requests(id TEXT PRIMARY KEY,user TEXT,wallet TEXT,owner TEXT,engine TEXT,mode TEXT,status TEXT,signature TEXT,intent TEXT); CREATE TABLE rules(id TEXT,engine TEXT,request TEXT,status TEXT)");
  store.prepare("INSERT INTO requests VALUES('original','alice',NULL,? ,?,'protect','pending',NULL,'{}')").run(manifest.configuration.governance, manifest.markets[0].engine);
  try {
    process.env.PRIVY_SOLANA_APP_ID = "local-test-app"; process.env.PRIVY_SOLANA_APP_SECRET = "local-test-secret";
    const sdk = solanaPrivy(), owner = manifest.configuration.governance;
    t.mock.method(sdk.users(), "_get", async () => ({ linked_accounts: [{ type: "wallet", chain_type: "solana", address: owner, wallet_client_type: "privy", id: "alice-solana" }] }));
    t.mock.method(sdk.wallets(), "get", async () => ({ id: "alice-solana", address: owner, chain_type: "solana", additional_signers: [] }));
    const feeBudget = { computeUnitMarginBps: "1000", maxPriorityFeeMicroLamports: "0", maxFeeLamports: "50000", totalFeeLamports: "1000000", maxTransactions: "20", minBalanceLamports: "0" };
    const bound = new SolanaAutomation({ stateDirectory: directory, rpcUrl: "http://127.0.0.1:8899", budgets: { protect: feeBudget } }, manifest, store, async options => {
      assert.equal(options.marketId.length, 32);
      assert.equal(Buffer.from(options.marketId).toString("hex"), manifest.markets[0].marketId);
      const [derived] = await getProgramDerivedAddress({ programAddress: address(manifest.programs.engine.address), seeds: ["market", options.marketId] });
      assert.equal(derived, manifest.markets[0].engine);
      assert.equal(options.genesisHash, manifest.genesisHash);
      return {};
    });
    const session = await bound.session("alice", owner, manifest.markets[0].engine, "protect");
    session.journal.close();
    // The operator may change every wallet's daily cap without discarding its journal.
    bound.config.budgets.protect = { ...feeBudget, totalFeeLamports: "500000", maxTransactions: "10" };
    const reopened = await bound.session("alice", owner, manifest.markets[0].engine, "protect");
    try {
      assert.equal(reopened.journal.budget.totalFeeLamports, 500000n);
      assert.equal(reopened.journal.budget.maxTransactions, 10n);
    } finally { reopened.journal.close(); }
    for (const status of ["pending", "confirmed", "finalized"]) {
      store.close(); store = new DatabaseSync(path);
      const service = new SolanaAutomation({}, manifest, store);
      // W1 transport is doubled; SQLite and this service's recovery path are real.
      const record = { id: "original", signature: "original-solana-signature", status, ...(status === "finalized" ? { outcome: "succeeded" } : {}) };
      service.session = async () => ({ journal: { get: id => id === "original" ? record : undefined, close() {} }, tx: {
        resume: async (id, options) => { assert.equal(id, "original"); assert.deepEqual(options, { rebuild: false }); stages.push(status); return record; },
        submit: async () => assert.fail("reconciliation must not create another operation"),
      } });
      await service.reconcile("original");
      const saved = store.prepare("SELECT status,signature FROM requests WHERE id='original'").get();
      assert.equal(saved.signature, "original-solana-signature");
      assert.equal(saved.status, status);
    }
    assert.deepEqual(stages, ["pending", "confirmed", "finalized"]);
  } finally { store.close(); rmSync(directory, { recursive: true, force: true }); }
});

test("solana_automation_stops_failed_requests_and_preserves_first_error", async (t) => {
  const credentials = { PRIVY_SOLANA_APP_ID: "local-test-app", PRIVY_SOLANA_APP_SECRET: "local-test-secret",
    PRIVY_SOLANA_PROTECT_SIGNER_ID: "local-protect-signer", PRIVY_SOLANA_POLICY_PROTECT_ID: "local-protect-policy",
    PRIVY_SOLANA_PROTECT_AUTHORIZATION_PRIVATE_KEY: "local-protect-key" };
  const previous = Object.fromEntries(Object.keys(credentials).map(key => [key, process.env[key]]));
  Object.assign(process.env, credentials);
  t.after(() => { for (const [key, value] of Object.entries(previous)) { if (value === undefined) delete process.env[key]; else process.env[key] = value; } });
  const store = new DatabaseSync(":memory:"), resumed = [];
  store.exec(`CREATE TABLE requests(id TEXT PRIMARY KEY,user TEXT,wallet TEXT,owner TEXT,engine TEXT,mode TEXT,status TEXT,signature TEXT,intent TEXT);
    CREATE TABLE rules(id TEXT PRIMARY KEY,user TEXT,wallet TEXT,engine TEXT,body TEXT,request TEXT,status TEXT,message TEXT,checked INTEGER DEFAULT 0);
    CREATE TABLE journal(rule_id TEXT,slot TEXT,message TEXT,signature TEXT);
    CREATE TABLE service(id TEXT PRIMARY KEY,value INTEGER);`);
  const service = new SolanaAutomation({}, manifest, store), owner = manifest.configuration.governance;
  for (const id of ["failed", "succeeded"]) {
    store.prepare("INSERT INTO requests VALUES(?,?,?, ?,?,'protect','pending',NULL,'{}')").run(id, id, id, owner, manifest.markets[0].engine);
    store.prepare("INSERT INTO rules(id,engine,request,status) VALUES(?,?,?,'uncertain')").run(id, manifest.markets[0].engine, id);
  }
  store.prepare("INSERT INTO rules(id,user,wallet,engine,status) VALUES('read','read',?,?,'active')").run(owner, manifest.markets[0].engine);
  let reads = 0;
  service.session = async user => {
    if (user === "read") {
      if (++reads === 1) throw new PublicError("Solana chain head is stale.");
      throw new Error("Transport error containing private credentials");
    }
    const record = { id: user, signature: `${user}-signature`, status: "finalized", outcome: user };
    return { journal: { get: () => record, close() {} }, tx: {
      resume: async (id, options) => { assert.deepEqual(options, { rebuild: false }); resumed.push(id); return record; },
      submit: async () => assert.fail("finalized requests must not be resubmitted"),
    } };
  };
  try {
    await service.process();
    assert.equal(store.prepare("SELECT status FROM requests WHERE id='failed'").get().status, "failed");
    assert.equal(store.prepare("SELECT status FROM rules WHERE id='failed'").get().status, "failed");
    assert.equal(store.prepare("SELECT status FROM requests WHERE id='succeeded'").get().status, "finalized");
    assert.equal(store.prepare("SELECT status FROM rules WHERE id='succeeded'").get().status, "completed");
    assert.equal(store.prepare("SELECT message FROM rules WHERE id='read'").get().message, "Solana chain head is stale.");
    await service.process();
    assert.equal(store.prepare("SELECT message FROM rules WHERE id='read'").get().message, "Solana chain head is stale.");
    assert.deepEqual(resumed, ["failed", "succeeded"]);
    assert.equal(store.prepare("SELECT count(*) AS n FROM journal").get().n, 2);
  } finally { service.close(); }
});
