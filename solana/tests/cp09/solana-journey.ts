import assert from 'node:assert/strict';
import {
  address, createKeyPairSignerFromBytes, createNoopSigner, createSolanaRpc, getAddressEncoder,
  getProgramDerivedAddress, getU32Decoder, getU32Encoder, getU256Decoder, getU256Encoder, getTransactionEncoder, isSignerRole,
  type Address, type Instruction,
} from '@solana/kit';
import { getTokenDecoder, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS, getAddressLookupTableDecoder, getCreateLookupTableInstructionAsync,
  getExtendLookupTableInstruction } from '@solana-program/address-lookup-table';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import { getBookOrderDecoder } from '@eros/solana-clients/layouts';
import { SolanaTransactionError } from '@eros/solana-clients/errors';
import { signObservation, ed25519Instruction, panelResultInstructions, reviewedProposalInstructions } from '@eros-oracle/oracle-sdk/solana';
import { readSolanaSettlement } from '@eros/risk-sdk/solana';
import { keccak256, hexToBytes } from 'viem';
import { readFile } from 'node:fs/promises';
import type { TradeJourney } from './journeys.js';

export type SolanaFixture = {
  rpcUrl: string; genesisHash: string; artifact: string; clock: { unixTimestamp: number };
  payer: number[]; trader: number[]; token: string; mint: string; governance: number[]; upgrade: number[];
  indexSigner: number[]; attestor: number[]; monitor: number[]; committee: number[][];
  clusterTag: number[]; sourceId: number[]; sourceRulesHash: number[];
  market: { id: number[]; market: string; book: string; traders: string; observations: string; reserve: string };
};
const delay = (ms: number) => new Promise<void>(done => setTimeout(done, ms));
export const pda = async (programAddress: Address, ...seeds: (string | Uint8Array)[]) =>
  (await getProgramDerivedAddress({ programAddress, seeds }))[0];

export async function executeSolanaTradeJourney(f: SolanaFixture): Promise<TradeJourney> {
  const owner = await createKeyPairSignerFromBytes(Uint8Array.from(f.trader));
  const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
  const chain = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: owner });
  let stopSubscription: (() => Promise<void>) | undefined;
  try {
  assert.deepEqual(await chain.reads({ identity: true }), { chain: 'solana', genesisHash: f.genesisHash });
  const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const eventAuthority = await pda(program, '__event_authority');
  const global = (await engine.findGlobalPda())[0];
  const vaultAccount = (await engine.findVaultAccountPda({ owner: owner.address }))[0];
  const core = { market: address(f.market.market), traders: address(f.market.traders),
    observations: address(f.market.observations), reserve: address(f.market.reserve), eventAuthority, program };
  const custody = { global, collateralVault: (await engine.findCollateralVaultPda())[0],
    vaultToken: (await engine.findVaultTokenPda())[0], mint: address(f.mint), ownerToken: address(f.token), vaultAccount, owner };
  const traderIndex = await pda(program, 'trader', Uint8Array.from(getAddressEncoder().encode(core.market)),
    Uint8Array.from(getAddressEncoder().encode(owner.address)));
  const trade = { ...core, owner, book: address(f.market.book), traderIndex };
  let confirmedTransactions = 0, decodedEvents = 0, engineEvents = 0;
  const computeUnits: bigint[] = [];
  const send = async (instructions: readonly Instruction[]) => {
    const tx = await chain.buildTx({ instructions, computeUnitLimit: 1_260_000 });
    const receipt = await chain.confirm(await chain.send(tx));
    confirmedTransactions++; decodedEvents += receipt.events.length;
    engineEvents += receipt.events.filter(event => event.programAddress === program).length;
    const cu = (receipt.raw as { meta: { computeUnitsConsumed: bigint } }).meta.computeUnitsConsumed;
    computeUnits.push(cu);
    assert.ok(cu <= 1_260_000n, `transaction uses ${cu} CU`);
    return receipt;
  };
  const balance = async () => (await chain.reads({ address: address(f.token), decoder: getTokenDecoder(), expectedOwner: TOKEN_PROGRAM_ADDRESS })).data.amount;
  const free = async () => (await chain.reads({ address: vaultAccount, decoder: engine.getVaultAccountDecoder(), expectedOwner: program })).data.freeAtoms
    .reduce((value, limb, i) => value + (limb << BigInt(64 * i)), 0n);
  // Guarded release needs a complete 60-second FastTestnet INDEX window.
  // A signed historical constant-price sample carries for the existing 120s;
  // publishedAt is the actual fixture clock and never a future timestamp.
  const source = await createKeyPairSignerFromBytes(Uint8Array.from(f.indexSigner));
  const obs = { marketId: Uint8Array.from(f.market.id), sourceId: Uint8Array.from(f.sourceId), sequence: 1n,
    observedAt: BigInt(f.clock.unixTimestamp) - 65n, publishedAt: BigInt(f.clock.unixTimestamp),
    priceWad: getU256Encoder().encode(500_000_000_000_000_000n), impactBidWad: getU256Encoder().encode(490_000_000_000_000_000n),
    impactAskWad: getU256Encoder().encode(510_000_000_000_000_000n), bidDepthLots: getU256Encoder().encode(500n),
    askDepthLots: getU256Encoder().encode(500n), sourceRulesHash: Uint8Array.from(f.sourceRulesHash) };
  await send([ed25519Instruction([await signObservation(source, { programAddress: program, clusterTag: Uint8Array.from(f.clusterTag) }, obs)]),
    engine.getSubmitObservationInstruction({ ...core, obs })]);
  const initialTokenAtoms = await balance();
  let subscriptionEvents = 0;
  const stop = await chain.subscribeEvents({ programAddress: program }, () => { subscriptionEvents++; });
  stopSubscription = stop;
  const windowStart = engineEvents;
  await send([engine.getDepositInstruction({ ...custody, eventAuthority, program, atoms: 1_000_000n })]);
  const depositedAtoms = initialTokenAtoms - await balance();
  assert.equal(await free(), 1_000_000n);
  const freeBeforeAllocation = await free();
  await send([engine.getAllocateInstruction({ ...trade, global, vaultAccount, atoms: 1_000_000n })]);
  const allocatedAtoms = freeBeforeAllocation - await free();
  const trader = (await chain.reads({ address: traderIndex, decoder: engine.getTraderIndexDecoder(), expectedOwner: program })).data;
  const risk = await chain.reads({ instruction: engine.getViewAccountRiskInstruction({ ...core, trader: trader.id }),
    decoder: engine.getViewAccountRiskReturnDecoder() });
  assert.equal(getU256Decoder().decode(risk.data.cashQ), 1_000_000n * 10n ** 18n);
  // A view needs no signature: an adapter on a noop signer reads the same data.
  const viewer = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: createNoopSigner(owner.address) });
  const riskView = engine.getViewAccountRiskInstruction({ ...core, trader: trader.id });
  assert.deepEqual((await viewer.reads({ instruction: riskView, decoder: engine.getViewAccountRiskReturnDecoder() })).data,
    (await chain.reads({ instruction: riskView, decoder: engine.getViewAccountRiskReturnDecoder() })).data);
  const settlement = await readSolanaSettlement(chain, core);
  assert.equal(settlement.status, 'LIVE'); assert.equal(settlement.claimable, false);
  const placed = await send([engine.getPlaceOrderInstruction({ ...trade, args: {
    kind: 2, isBuy: true, reduceOnly: false, tick: 500, size: 2n, maxFills: 8, expirySlot: 0n,
  } })]);
  assert.equal(placed.returnData?.programAddress, program);
  // Canonical run_place_order calls set_return_data(&id.to_le_bytes()), u32.
  assert.equal(placed.returnData!.data.length, 4);
  const id = getU32Decoder().decode(placed.returnData!.data);
  assert.ok(id > 0);
  const readOrder = async () => (await chain.reads({ address: trade.book, decoder: getBookOrderDecoder(id), expectedOwner: program })).data;
  const order = await readOrder(); assert.ok(order);
  assert.equal(order.owner, trader.id);
  assert.equal(placed.events.find(event => event.name === 'OrderPlaced')?.data.id, id);
  await send([engine.getCancelInstruction({ ...trade, orderId: id })]);
  const orderPresentAfterCancel = (await readOrder()) !== undefined;
  await send([engine.getReleaseInstruction({ ...trade, vaultAccount, atoms: 1_000_000n })]);
  const freeAtomsAfterRelease = await free();
  await send([engine.getWithdrawInstruction({ ...custody, atoms: 1_000_000n })]);
  const windowEvents = engineEvents - windowStart;
  for (let i = 0; subscriptionEvents < windowEvents && i < 200; i++) await delay(50);
  const unsubscribeStart = Date.now();
  await stop(); assert.ok(Date.now() - unsubscribeStart < 2000, 'subscription cleanup is prompt');
  const before = subscriptionEvents;
  // A real preflight failure retains the engine's IDL identity. Withdrawing 1 atom
  // from an empty vault underflows freeAtoms (EVM: CollateralVault panic 0x11), which
  // eros-risk maps to Arith.
  const idl = JSON.parse(await readFile(new URL('../../idl/eros_engine.json', import.meta.url), 'utf8')) as
    { address: string; errors: { code: number; name: string }[] };
  const arith = idl.errors.find(error => error.name === 'Arith')!;
  const invalid = await chain.buildTx({ instructions: [engine.getWithdrawInstruction({ ...custody, atoms: 1n })] });
  await assert.rejects(chain.send(invalid), error => error instanceof SolanaTransactionError
    && error.programAddress === idl.address && error.code === arith.code && error.identity?.name === arith.name);
  // A ready second subscriber proves the post-unsubscribe cleanup event was delivered.
  let cleanupEvents = 0;
  stopSubscription = await chain.subscribeEvents({ programAddress: program }, event => {
    if (event.name === 'AllOrdersCancelled') cleanupEvents++;
  });
  await send([engine.getCancelAllInstruction(trade)]);
  for (let i = 0; cleanupEvents === 0 && i < 200; i++) await delay(50);
  assert.equal(cleanupEvents, 1, 'the live subscriber receives the existing CancelAll event');
  return { depositedAtoms, allocatedAtoms, order: { lots: order.size, tick: order.tick, isBid: order.isBuy },
    orderPresentAfterCancel, freeAtomsAfterRelease, freeAtomsAfterWithdraw: await free(), initialTokenAtoms,
    finalTokenAtoms: await balance(), confirmedTransactions, decodedEvents, subscriptionEvents: before,
    eventsAfterUnsubscribe: subscriptionEvents - before, returnDataChecked: true, computeUnits };
  } finally { await stopSubscription?.(); }
}

export async function acceptSdkPanelSignature(f: SolanaFixture): Promise<Address> {
  const payer = await createKeyPairSignerFromBytes(Uint8Array.from(f.payer));
  const monitor = await createKeyPairSignerFromBytes(Uint8Array.from(f.monitor));
  const signer = await createKeyPairSignerFromBytes(Uint8Array.from(f.attestor));
  const chain = createSolanaChain({ rpcUrl: f.rpcUrl, signer: payer });
  const program = oracle.EROS_ORACLE_PROGRAM_ADDRESS, engineProgram = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const id = Uint8Array.from(f.market.id), eventAuthority = await pda(program, '__event_authority');
  const core = await pda(program, 'market_core', id), resolution = await pda(program, 'resolution', id);
  const engineAccounts = { engineGlobal: (await engine.findGlobalPda())[0], engineMarket: address(f.market.market),
    engineTraders: address(f.market.traders), engineObservations: address(f.market.observations), engineReserve: address(f.market.reserve),
    engineEventAuthority: await pda(engineProgram, '__event_authority'), engineProgram };
  async function send(instructions: readonly Instruction[]) {
    return chain.confirm(await chain.send(await chain.buildTx({ instructions, computeUnitLimit: 1_260_000 })));
  }
  await send([engine.getRequestReduceOnlyInstruction({ caller: monitor, market: engineAccounts.engineMarket,
    traders: engineAccounts.engineTraders, observations: engineAccounts.engineObservations, reserve: engineAccounts.engineReserve,
    eventAuthority: engineAccounts.engineEventAuthority, program: engineProgram, reason: new Uint8Array(32).fill(1) })]);
  await send([oracle.getRequestEarlyCheckInstruction({ monitor, core, resolution, ...engineAccounts, eventAuthority, program })]);
  const market = (await chain.reads({ address: core, decoder: oracle.getMarketCoreDecoder(), expectedOwner: program })).data;
  const evidenceURI = 'ipfs://cp09-live-signature';
  const p = { marketId: id, phase: 1, attempt: 0, labels: new Uint8Array([1, 1, 1]), calibratedBps: [9500, 9500, 9500],
    evidenceHash: new Uint8Array(32).fill(8), evidenceUriHash: hexToBytes(keccak256(new TextEncoder().encode(evidenceURI))),
    gateHash: market.gateHash, flags: 0, trustSetId: 1, deadline: BigInt(f.clock.unixTimestamp) + 600n };
  const instructions = await panelResultInstructions(signer, { programAddress: program, clusterTag: Uint8Array.from(f.clusterTag) }, p, evidenceURI, {
    config: await pda(program, 'oracle'), core, resolution,
    trustSet: await pda(program, 'trust_set', Uint8Array.from(getU32Encoder().encode(1))),
    category: await pda(program, 'category', new Uint8Array(32).fill(6)),
    globals: await pda(program, 'globals', Uint8Array.from(getU32Encoder().encode(1))), eventAuthority,
  });
  const receipt = await send(instructions);
  const actual = (await chain.reads({ address: resolution, decoder: oracle.getResolutionDecoder(), expectedOwner: program })).data;
  assert.equal(actual.state, 2, 'valid early panel signature routes EarlyCheck to EarlyReview');
  assert.ok(receipt.events.some(event => event.name === 'PanelResultAccepted'));
  const committee = await Promise.all(f.committee.map(bytes => createKeyPairSignerFromBytes(Uint8Array.from(bytes))));
  assert.equal(committee.length, 3);
  const reviewedURI = 'ipfs://cp09-review/' + 'r'.repeat(256 - 'ipfs://cp09-review/'.length);
  const reviewedInstructions = await reviewedProposalInstructions([...committee].reverse(),
    { programAddress: program, clusterTag: Uint8Array.from(f.clusterTag) }, {
      marketId: id, outcome: 2, evidenceHash: new Uint8Array(32).fill(8),
      evidenceUriHash: hexToBytes(keccak256(new TextEncoder().encode(reviewedURI))), noteHash: new Uint8Array(32).fill(9),
      attempt: 0, rejectedMask: 0, early: true, trustSetId: 1, deadline: p.deadline,
    }, reviewedURI, {
      config: await pda(program, 'oracle'), core, resolution,
      trustSet: await pda(program, 'trust_set', Uint8Array.from(getU32Encoder().encode(1))),
      group: address('11111111111111111111111111111111'), resolutionSigner: await pda(program, 'resolution_signer'),
      ...engineAccounts, eventAuthority,
    });
  // CP07 reviewed_journey.rs: a valid early reviewed NO proposal halts the
  // engine and records Proposed/NO/REVIEWED, under the active trust set.
  let withoutLookupBytes = 0;
  await assert.rejects(chain.buildTx({ instructions: reviewedInstructions, computeUnitLimit: 1_260_000 }),
    error => {
      const match = error instanceof Error && /^Transaction is (\d+) bytes; Solana permits 1232\./.exec(error.message);
      assert.ok(match, 'the oversized signed packet is refused with its byte count');
      withoutLookupBytes = Number(match[1]);
      return withoutLookupBytes > 1232;
    });
  const rpc = createSolanaRpc(f.rpcUrl);
  const create = await getCreateLookupTableInstructionAsync({ authority: payer.address, payer,
    recentSlot: await rpc.getSlot({ commitment: 'finalized' }).send() });
  const lookupTable = create.accounts[0].address;
  const lookupAddresses = [...new Set(reviewedInstructions.flatMap(instruction => (instruction.accounts ?? [])
    .filter(account => !isSignerRole(account.role)).map(account => account.address)))];
  await send([create, getExtendLookupTableInstruction({ address: lookupTable, authority: payer, payer, addresses: lookupAddresses })]);
  const table = await chain.reads({ address: lookupTable, decoder: getAddressLookupTableDecoder(),
    expectedOwner: ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS });
  assert.deepEqual(table.data.addresses, lookupAddresses);
  // ALT entries become usable only after the extension slot; wait until that
  // slot is finalized as well, because the manifest verifies finalized state.
  for (let i = 0; await rpc.getSlot({ commitment: 'finalized' }).send() <= table.data.lastExtendedSlot; i++) {
    assert.ok(i < 240, 'lookup table activation reaches finalized state within 60 seconds');
    await delay(250);
  }
  const reviewedTransaction = await chain.buildTx({ instructions: reviewedInstructions,
    computeUnitLimit: 1_260_000, lookupTables: { [lookupTable]: table.data.addresses } });
  const withLookupBytes = getTransactionEncoder().encode(reviewedTransaction.transaction).length;
  assert.ok(withLookupBytes <= 1232);
  const reviewedSignature = await chain.send(reviewedTransaction);
  const reviewedReceipt = await createSolanaChain({ rpcUrl: f.rpcUrl, signer: payer, commitment: 'finalized' }).confirm(reviewedSignature);
  const reviewedState = (await chain.reads({ address: resolution, decoder: oracle.getResolutionDecoder(), expectedOwner: program })).data;
  assert.deepEqual([reviewedState.state, reviewedState.proposed, reviewedState.path, reviewedState.trustSetId], [7, 2, 3, 1]);
  assert.ok(reviewedState.haltedAt > 0n && reviewedState.haltedAt < market.tau, 'reviewed proposal halts before T');
  assert.equal(reviewedState.voidDeadline, market.tau + BigInt(market.voidSecs));
  assert.deepEqual([...reviewedState.evidenceUri], [...new TextEncoder().encode(reviewedURI)]);
  // EVM getSettlementStatus after a halt with no final outcome: phase HALTED,
  // finalOutcome UNSET, finality not accepted, claims disabled.
  const settlement = await readSolanaSettlement(chain, { market: engineAccounts.engineMarket,
    traders: engineAccounts.engineTraders, observations: engineAccounts.engineObservations,
    reserve: engineAccounts.engineReserve });
  assert.deepEqual([settlement.status, settlement.claimable, settlement.data.phase, settlement.data.halted,
    settlement.data.finalOutcome, settlement.data.oracleFinalityAccepted, settlement.data.claimsEnabled,
    settlement.data.recoveryRequired], ['HALTED_AWAITING_OUTCOME', false, 1, true, 0, false, false, false]);
  assert.ok(reviewedReceipt.events.some(event => event.programAddress === program && event.name === 'ProposalRecorded'
    && event.data.outcome === 2 && event.data.path === 3));
  const panelComputeUnits = (receipt.raw as { meta: { computeUnitsConsumed: bigint } }).meta.computeUnitsConsumed;
  const reviewedComputeUnits = (reviewedReceipt.raw as { meta: { computeUnitsConsumed: bigint } }).meta.computeUnitsConsumed;
  assert.ok(panelComputeUnits <= 1_260_000n && reviewedComputeUnits <= 1_260_000n);
  console.log('CP09_SIGNATURE_METRICS:' + JSON.stringify({ withoutLookupBytes, withLookupBytes,
    panelComputeUnits: panelComputeUnits.toString(), reviewedComputeUnits: reviewedComputeUnits.toString(), lookupTable }));
  return lookupTable;
}
