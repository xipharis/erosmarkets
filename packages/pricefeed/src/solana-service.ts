import { randomUUID } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { resolve, join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { setTimeout as sleep } from 'node:timers/promises';
import { address, createSolanaRpc, getBase64Encoder, getProgramDerivedAddress,
  type MessagePartialSigner, type TransactionSigner, type AddressesByLookupTableAddress } from '@solana/kit';
import { createSolanaChain, assertLocalSolanaWrites, solanaServiceError } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { decodeEngineListing, decodeEngineServiceState } from '@eros/solana-clients/layouts';
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust } from '@eros/solana-clients/manifest';
import { SolanaTxJournal, SolanaTxService, readSolanaRoleSigner, type SolanaFeeBudget } from '@eros/solana-tx';
import { parseConfig } from './config.js';
import { parseRules } from './rules.js';
import { Journal } from './journal.js';
import { PublicPolymarket, RequestLimiter } from './polymarket.js';
import { Worker } from './worker.js';
import { SourceSnapshotBuffer } from './source-buffer.js';
import { json } from './math.js';
import { SolanaPublisherJournal, SolanaPublisherPipeline, type SourceCheckpoint } from './solana-pipeline.js';
import { prepareSolanaPolymarketObservation, observationHex, type SolanaPublicationBinding } from './solana-publication.js';

export function parseSolanaFeeBudget(raw: unknown): SolanaFeeBudget {
  if (!raw || typeof raw !== 'object') throw new Error('SOLANA_FEE_BUDGET_REQUIRED');
  const fields = ['computeUnitMarginBps', 'maxPriorityFeeMicroLamports', 'maxFeeLamports',
    'totalFeeLamports', 'maxTransactions', 'minBalanceLamports'] as const;
  const result = {} as SolanaFeeBudget;
  for (const field of fields) {
    const value = (raw as Record<string, unknown>)[field];
    if (typeof value !== 'string' || !/^(0|[1-9]\d*)$/.test(value)) throw new Error('SOLANA_FEE_BUDGET_DECIMAL_STRINGS_REQUIRED');
    result[field] = BigInt(value);
  }
  return result;
}

/** Shared by both publication kinds. All writes go through W1's single durable
 * sender; each market/source has its own observation and fee-payer journals. */
export async function openSolanaPublisher(options: { rpcUrl: string; stateDirectory: string; binding: SolanaPublicationBinding;
  signer: MessagePartialSigner; payer: TransactionSigner; budget: SolanaFeeBudget; minimumHeadroomMs: bigint;
  sourceState: () => Promise<SourceCheckpoint>; now?: () => bigint; lookupTables?: AddressesByLookupTableAddress }) {
  const rpc = createSolanaRpc(options.rpcUrl), genesisHash = await rpc.getGenesisHash().send();
  assertLocalSolanaWrites(options.rpcUrl, genesisHash);
  if (genesisHash !== options.binding.genesisHash) throw new Error('SOLANA_PUBLISHER_GENESIS_MISMATCH');
  if (options.signer.address === options.payer.address) throw new Error('SOLANA_PUBLISHER_ROLES_MUST_BE_SEPARATE');
  const observationsPath = join(options.stateDirectory, 'observations.sqlite');
  const transactionsPath = join(options.stateDirectory, 'transactions.sqlite');
  if (existsSync(observationsPath) !== existsSync(transactionsPath)) throw new Error('SOLANA_PUBLISHER_JOURNAL_SET_INCOMPLETE');
  const journal = new SolanaPublisherJournal(observationsPath, options.binding);
  let transactions: SolanaTxJournal | undefined;
  try {
    transactions = new SolanaTxJournal({ path: transactionsPath, budget: options.budget,
      identity: { genesisHash, role: 'publisher-fee-payer', payer: options.payer.address } });
    const chain = createSolanaChain({ rpcUrl: options.rpcUrl, signer: options.payer });
    const sender = new SolanaTxService({ chain, rpc, signer: options.payer, journal: transactions });
    const pipeline = new SolanaPublisherPipeline({ ...options, journal, now: options.now ?? (() => BigInt(Date.now())),
      relay: { get: id => transactions!.get(id) ?? null, submit: request => sender.submit(request),
        resume: (id, settings) => sender.resume(id, settings) } });
    return { journal, transactions, pipeline, close() { journal.close(); transactions!.close(); } };
  } catch (error) { transactions?.close(); journal.close(); throw error; }
}

export async function runSolanaPublisher(configPath: string, signal: AbortSignal): Promise<void> {
  const raw = JSON.parse(readFileSync(configPath, 'utf8')) as Record<string, unknown>;
  const text = (field: string) => { const value = raw[field]; if (typeof value !== 'string' || !value) throw new Error(`SOLANA_CONFIG_${field}_REQUIRED`); return value; };
  if (raw.chain !== 'solana' || raw.kind !== 'polymarket-perp') throw new Error('SOLANA_POLYMARKET_SERVICE_REQUIRED');
  const rpcUrl = text('rpcUrl'), rpc = createSolanaRpc(rpcUrl);
  const manifest = parseSolanaManifest(JSON.parse(readFileSync(text('manifestFile'), 'utf8')));
  const trusted = JSON.parse(readFileSync(text('trustFile'), 'utf8')) as ManifestTrust;
  assertLocalSolanaWrites(rpcUrl, await rpc.getGenesisHash().send());
  await verifySolanaManifest(manifest, { rpc, trusted });
  const selected = manifest.markets.find(m => m.marketId === text('marketId'));
  if (!selected) throw new Error('SOLANA_PUBLISHER_MARKET_NOT_ALLOWLISTED');
  const market = address(selected.engine), programAddress = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const source = parseConfig(JSON.parse(readFileSync(text('sourceConfigFile'), 'utf8')));
  const rules = parseRules(JSON.parse(readFileSync(text('rulesFile'), 'utf8')));
  if (source.enabled || source.destination !== null || source.requiredFeedUntil === null) throw new Error('SOLANA_SOURCE_RECORDING_HORIZON_REQUIRED');
  const readState = async () => {
    const result = await rpc.getAccountInfo(market, { encoding: 'base64', commitment: 'finalized' }).send();
    if (!result.value || result.value.owner !== programAddress || result.value.executable) throw new Error('SOLANA_PUBLISHER_MARKET_OWNER_MISMATCH');
    const bytes = getBase64Encoder().encode(result.value.data[0]);
    if (!engine.MARKET_ACCOUNT_DISCRIMINATOR.every((v, i) => bytes[i] === v)) throw new Error('SOLANA_PUBLISHER_MARKET_DISCRIMINATOR_MISMATCH');
    const account = engine.getMarketAccountDecoder().decode(bytes);
    return { account, listing: decodeEngineListing(account.engine), state: decodeEngineServiceState(account.engine), slot: result.context.slot };
  };
  const initial = await readState(), listing = initial.listing;
  const globalAddress = (await engine.findGlobalPda())[0];
  const global = await engine.fetchGlobal(rpc, globalAddress, { commitment: 'finalized' });
  if (global.programAddress !== programAddress) throw new Error('SOLANA_PUBLISHER_GLOBAL_OWNER_MISMATCH');
  const binding: SolanaPublicationBinding = { genesisHash: manifest.genesisHash, programAddress, market,
    marketId: Uint8Array.from(initial.account.marketId), clusterTag: Uint8Array.from(global.data.clusterTag),
    sourceId: listing.indexSourceId, sourceRulesHash: listing.indexRulesHash, signer: listing.indexSigner,
    traders: initial.account.traders, observations: initial.account.observations, reserve: initial.account.reserve,
    eventAuthority: (await getProgramDerivedAddress({ programAddress, seeds: ['__event_authority'] }))[0],
    scheduledT: listing.scheduledT, depthNLots: listing.depthNLots, maxSpreadWad: listing.maxSpreadWad };
  if (observationHex(binding.marketId) !== selected.marketId || initial.state.sourceConfigured !== 1 ||
    listing.scheduledT < listing.listedAt + 86400n || listing.scheduledT + listing.captureGraceSecs > listing.listedAt + listing.voidSecs ||
    BigInt(source.requiredFeedUntil) < listing.scheduledT) throw new Error('SOLANA_PUBLISHER_LISTING_OR_HORIZON_MISMATCH');
  const signer = await readSolanaRoleSigner({ path: text('publisherKeypair'), role: 'publisher', expectedAddress: binding.signer });
  const payer = await readSolanaRoleSigner({ path: text('feePayerKeypair'), role: 'publisher-fee-payer', expectedAddress: address(text('feePayerAddress')) });
  const stateDirectory = resolve(text('stateDirectory'));
  const sourceState = async () => {
    const current = await readState();
    if (json(current.listing) !== json(listing) || current.account.traders !== binding.traders || current.account.observations !== binding.observations ||
      current.account.reserve !== binding.reserve || current.state.sourceConfigured !== 1) throw new Error('SOLANA_PUBLISHER_LISTING_CHANGED');
    const blockTime = await rpc.getBlockTime(current.slot).send();
    const now = BigInt(Date.now());
    if (blockTime === null || blockTime * 1000n > now || now - blockTime * 1000n > 30000n) throw new Error('SOLANA_PUBLISHER_CHAIN_CLOCK_STALE');
    if (blockTime > BigInt(source.requiredFeedUntil!)) throw new Error('RECORDING_DEADLINE_PASSED');
    return { sequence: current.state.sourceLastSequence, observedAt: current.state.sourceLastObservedAt };
  };
  const lookupTables = Object.fromEntries(manifest.addressLookupTables.map(table => [table.address, table.addresses.map(address)])) as AddressesByLookupTableAddress;
  const runtime = await openSolanaPublisher({ rpcUrl, stateDirectory, binding, signer, payer, budget: parseSolanaFeeBudget(raw.budget),
    minimumHeadroomMs: BigInt(source.poll.minimumHeadroomMs), sourceState, lookupTables });
  const sourceJournal = new Journal(join(stateDirectory, 'source.sqlite'));
  const worker = new Worker(source, new PublicPolymarket(source.poll, new RequestLimiter(100, 200)), sourceJournal, randomUUID());
  const snapshots = new SourceSnapshotBuffer(worker), stop = new AbortController();
  const abort = () => stop.abort(); signal.addEventListener('abort', abort, { once: true });
  if (signal.aborted) stop.abort();
  let collectionError: unknown;
  const collection = snapshots.run(stop.signal).catch(error => { collectionError = error; stop.abort(); });
  try {
    if (!sourceJournal.verify()) throw new Error('SOLANA_SOURCE_JOURNAL_CORRUPT');
    while (!stop.signal.aborted) {
      try {
        const result = await runtime.pipeline.tick(async (sequence, last) => {
          const snapshot = await snapshots.poll();
          if (!snapshot.book || !snapshot.event || !snapshot.metadata || !snapshots.publicationReady())
            throw new Error(`OBSERVATION_UNAVAILABLE:${snapshot.inspection.reason}`);
          return prepareSolanaPolymarketObservation(source, rules, binding, { bookBody: snapshot.book.body,
            event: snapshot.event.data, metadata: snapshot.metadata.data, bookReceivedAtMs: snapshot.book.receivedAtMs,
            eventReceivedAtMs: snapshot.event.receivedAtMs, metadataReceivedAtMs: snapshot.metadata.receivedAtMs },
          sequence, BigInt(Date.now()), BigInt(source.poll.minimumHeadroomMs), last);
        });
        console.log(json(result));
      } catch (error) {
        const reason = error instanceof Error ? error.message : String(error);
        if (reason === 'RECORDING_DEADLINE_PASSED') break;
        if (!/OBSERVATION_UNAVAILABLE|SOURCE_TIME_NOT_ADVANCED|INSUFFICIENT.*HEADROOM/.test(reason)) throw error;
        console.log(json({ state: 'withheld', reason }));
      }
      await sleep(source.poll.intervalMs, undefined, { signal: stop.signal }).catch(error => { if (!stop.signal.aborted) throw error; });
    }
    if (collectionError) throw collectionError;
  } finally {
    stop.abort(); await collection; worker.releaseLease(); sourceJournal.close(); runtime.close();
    signal.removeEventListener('abort', abort);
  }
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  if (!process.argv[2] || process.argv.length !== 3) throw new Error('Usage: node dist/src/solana-service.js PRIVATE_CONFIG.json');
  const stop = new AbortController();
  for (const signal of ['SIGTERM', 'SIGINT'] as const) process.once(signal, () => stop.abort());
  try {
    await runSolanaPublisher(process.argv[2], stop.signal);
  } catch (error) {
    console.error(json({ fatal: true, error: solanaServiceError(error) }));
    process.exitCode = 1;
  }
}
