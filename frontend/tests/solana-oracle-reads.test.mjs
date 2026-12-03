// CP12 resolution reads on Solana (`lib/solana/oracle-reads.ts`): the EVM oracle snapshot from eros-oracle accounts,
// every account from one slot. Accounts are real layouts (the generated encoders); PDAs are derived here from the
// program's seed definitions (state.rs: "trust_set" + u32 LE, "globals" + u32 LE, "watchdog" + key).
// Expected values by hand:
//   bond: plan C.7, 2,000,000 lots × 1000 × 1112 bps / 10 000 = 222,400,000 atoms (above both 2,000,000 floors);
//   liveness: Layer 1 path with a heartbeat 100 s old and a 600 s max age is fresh → livenessL1 = 7,200;
//             601 s old is stale → livenessReviewed = 86,400;
//   claim: the template below with tau 0 (1970-01-01T00:00:00Z), outcome YES, and Layer 1 evidence
//          "Layer 1 CRE report, value 0x22…22, source https://feed.example/v1?id=42".
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { address, getAddressEncoder, getProgramDerivedAddress, getU32Encoder } from '@solana/kit';
import * as oracle from '@eros/solana-clients/oracle';
import * as venue from '@eros/solana-clients/venue';
import layouts from '../../solana/clients/layouts.json' with { type: 'json' };
import manifest from '../src/config/public-manifest.solana.json' with { type: 'json' };
import { readSolanaOracleSnapshot } from '../src/lib/solana/oracle-reads.ts';

const market = manifest.markets[0];
const program = address(manifest.programs.oracle.address), venueProgram = address(manifest.programs.venue.address);
const id = `0x${market.marketId}`, marketId = Uint8Array.from(Buffer.from(market.marketId, 'hex'));
const enc = (s) => new TextEncoder().encode(s), u32 = (n) => getU32Encoder().encode(n);
const vec = (b) => [...u32(b.length), ...b];
const pda = async (prog, seeds) => (await getProgramDerivedAddress({ programAddress: prog, seeds }))[0];
const zeroFill = (codec, over) => codec.encoder.encode({ ...codec.decoder.decode(new Uint8Array(codec.encoder.fixedSize)), ...over });
const codec = (name, mod = oracle) => ({ encoder: mod[`get${name}Encoder`](), decoder: mod[`get${name}Decoder`]() });
const NOW = 1_800_000_000n, ZERO = '11111111111111111111111111111111';
// Two distinct watchdog keys (any valid addresses; derived so they are real 32-byte keys).
const WD1 = (await getProgramDerivedAddress({ programAddress: program, seeds: ['test-watchdog-1'] }))[0];
const WD2 = (await getProgramDerivedAddress({ programAddress: program, seeds: ['test-watchdog-2'] }))[0];
const TEMPLATE = 'Q {{QUESTION}} R {{RULES}} T {{TAU_UTC}} X {{OUTCOME}} E {{EVIDENCE}} M {{MARKET_ID}} C {{CHAIN_ID}} O {{ORACLE}} H {{EVIDENCE_HASH}}';

const keys = {
  config: await pda(program, ['oracle']),
  core: await pda(program, ['market_core', marketId]),
  resolution: await pda(program, ['resolution', marketId]),
  text: await pda(program, ['market_text', marketId]),
  venue: await pda(venueProgram, ['venue']),
  trust: async (n) => pda(program, ['trust_set', u32(n)]),
  globals: await pda(program, ['globals', u32(1)]),
  watchdog: async (k) => pda(program, ['watchdog', getAddressEncoder().encode(k)]),
};

function resolutionBytes(over = {}) {
  return oracle.getResolutionEncoder().encode({ marketId, state: 7, proposed: 1, path: 1, attempts: 1, rejectedMask: 0, outcome: 0, finalReason: 0,
    voided: false, haltedAt: 1n, voidDeadline: 9_999_999_999n, l2StartedAt: 0n, retryOpensAt: 0n, earlyStartedAt: 0n, lastRequestAt: 0n,
    requestCount: 1, trustSetId: 1, globalsVersion: 1, oiHaltLots: 2_000_000n, evidenceHash: new Uint8Array(32).fill(0x33),
    valueHash: new Uint8Array(32).fill(0x22), assertionId: new Uint8Array(32), bond: 0n, proposer: ZERO, rewardAtoms: 0n,
    l1ObservableFrom: 0n, evidenceUri: enc('ipfs://unused-on-l1'), bump: 255, ...over });
}
const trustSetBytes = (n, watchdog) => oracle.getTrustSetEncoder().encode({ id: n, cfg: { forwarder: ZERO, forwarderState: ZERO, production: false,
  workflowIds: [new Uint8Array(32), new Uint8Array(32)], workflowOwner: new Uint8Array(20), workflowName: new Uint8Array(10), runnerAttestor: ZERO,
  committee: [], threshold: 1, watchdog, venue: venueProgram }, workflowIdRevoked: [false, false], attestorRevoked: false, watchdogRevoked: false,
  createdAt: 1n, memberRevoked: 0, bump: 255 });
const pack = Uint8Array.from([...new Uint8Array(layouts.oracleListingText.listingArgsLen), ...vec(enc('Will it?')), ...vec(enc('YES if so.')),
  ...vec(enc(TEMPLATE)), ...u32(0), ...vec(enc('https://feed.example/v1?id={id}')), ...vec(enc('42'))]);

/** A chain: account bytes by key, owners, a slot that advances on every read call, and a hook between calls. */
function chain({ resolution = resolutionBytes(), heartbeats = { [WD1]: NOW - 100n, [WD2]: NOW - 100n }, between, owners = {}, engine = market.engine } = {}) {
  const state = { calls: [], slot: 100n, resolution };
  const accounts = async () => ({
    [keys.config]: [zeroFill(codec('OracleConfig'), { creChainSelector: 16015286601757825753n }), program],
    [keys.core]: [zeroFill(codec('MarketCore'), { marketId, engine, tau: 0n, uma: { bondCurrency: manifest.mints.collateral.address, minBond: 2_000_000n,
      bondBps: 1112, livenessL1: 7_200n, livenessAuto: 14_400n, livenessReviewed: 86_400n } }), program],
    [keys.resolution]: [state.resolution, program],
    [keys.text]: [Uint8Array.from([...oracle.getMarketTextEncoder().encode({ marketId, lister: ZERO, totalLen: pack.length, consumed: true }), ...pack]), program],
    [keys.venue]: [zeroFill(codec('VenueConfig', venue), { minimumBond: 2_000_000n }), venueProgram],
    [await keys.trust(1)]: [trustSetBytes(1, WD1), program],
    [await keys.trust(2)]: [trustSetBytes(2, WD2), program],
    [keys.globals]: [zeroFill(codec('GlobalsAccount'), { version: 1, globals: { ...codec('GlobalsAccount').decoder.decode(new Uint8Array(codec('GlobalsAccount').encoder.fixedSize)).globals, heartbeatMaxAgeSecs: 600 } }), program],
    [await keys.watchdog(WD1)]: [zeroFill(codec('Watchdog'), { key: WD1, lastHeartbeat: heartbeats[WD1] }), program],
    [await keys.watchdog(WD2)]: [zeroFill(codec('Watchdog'), { key: WD2, lastHeartbeat: heartbeats[WD2] }), program],
  });
  const read = async (list) => {
    if (state.calls.length && between) await between(state);
    const all = await accounts();
    state.calls.push({ keys: [...list], slot: ++state.slot });
    return { slot: state.slot, timestamp: NOW, value: list.map((k) => all[k] ? { lamports: 1n, owner: owners[k] ?? all[k][1], data: all[k][0], executable: false } : null) };
  };
  return { state, read };
}
const hex = (b) => '0x' + b.toString(16).padStart(2, '0').repeat(32);
const text = (h) => Buffer.from(h.slice(2), 'hex').toString();

test('the oracle snapshot: question, rules, bond, liveness and the exact claim, all from one read at one slot', async () => {
  const { state, read } = chain();
  const s = await readSolanaOracleSnapshot(id, market.engine, read);
  const last = state.calls.at(-1);
  assert.equal(s.block, last.slot, 'the snapshot is the final read');
  for (const k of [keys.config, keys.core, keys.resolution, keys.text, keys.venue, await keys.trust(1), keys.globals, await keys.watchdog(WD1)]) {
    assert.ok(last.keys.includes(k), `final read includes ${k}`);
  }
  assert.equal(s.question, 'Will it?');
  assert.equal(s.rules, 'YES if so.');
  assert.equal(s.bond, 222_400_000n);
  assert.deepEqual(s.bondMint, { decimals: 6 });
  assert.equal(s.liveness, 7_200n);
  assert.equal(s.core.engine, market.engine);
  assert.equal(s.resolution.assertionVenue, venueProgram);
  assert.equal(text(s.claim), `Q Will it? R YES if so. T 1970-01-01T00:00:00Z X YES E Layer 1 CRE report, value ${hex(0x22)}, source https://feed.example/v1?id=42 M ${hex(0x13)} C 16015286601757825753 O ${program} H ${hex(0x33)}`);
});

test('a stale watchdog falls back to the reviewed liveness; with no proposal there is no claim', async () => {
  const stale = await readSolanaOracleSnapshot(id, market.engine, chain({ heartbeats: { [WD1]: NOW - 601n, [WD2]: NOW - 601n } }).read);
  assert.equal(stale.liveness, 86_400n);
  const none = await readSolanaOracleSnapshot(id, market.engine, chain({ resolution: resolutionBytes({ proposed: 0, path: 0 }) }).read);
  assert.equal(none.claim, '0x');
  assert.equal(none.liveness, 86_400n, 'no proposal: the reviewed liveness');
});

test('a trust set change between read rounds: the snapshot uses the new set and its watchdog, from one slot', async () => {
  // Watchdog 1 is fresh and watchdog 2 is stale, so the liveness shows which trust set the snapshot used.
  const c = chain({ heartbeats: { [WD1]: NOW - 100n, [WD2]: NOW - 601n },
    between: (st) => { if (st.calls.length === 1) st.resolution = resolutionBytes({ trustSetId: 2 }); } });
  const s = await readSolanaOracleSnapshot(id, market.engine, c.read);
  const last = c.state.calls.at(-1);
  assert.equal(s.block, last.slot);
  assert.equal(s.resolution.trustSetId, 2);
  assert.ok(last.keys.includes(await keys.trust(2)) && last.keys.includes(await keys.watchdog(WD2)), 'final read has trust set 2 and its watchdog');
  assert.ok(!last.keys.includes(await keys.watchdog(WD1)), 'the old watchdog is not used');
  assert.equal(s.liveness, 86_400n, 'watchdog 2 is stale');
});

test('refuses accounts from another program, another engine, or a market outside the deployment', async () => {
  await assert.rejects(readSolanaOracleSnapshot(id, market.engine, chain({ owners: { [keys.core]: venueProgram } }).read), /market core account is missing or not owned/);
  await assert.rejects(readSolanaOracleSnapshot(id, market.engine, chain({ engine: ZERO }).read), /does not match the verified engine/);
  await assert.rejects(readSolanaOracleSnapshot(`0x${'ab'.repeat(32)}`, undefined, chain().read), /not in the verified deployment/);
  await assert.rejects(readSolanaOracleSnapshot(id, ZERO, chain().read), /does not match the verified engine/);
});
