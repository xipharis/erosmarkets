import {
  appendTransactionMessageInstructions, assertIsFullySignedTransaction, assertIsTransactionWithinSizeLimit,
  address, blockhash, compileTransaction, compressTransactionMessageUsingAddressLookupTables,
  createSolanaRpc, createSolanaRpcSubscriptions, createTransactionMessage,
  getBase58Encoder, getBase64EncodedWireTransaction, getBase64Encoder,
  getCompiledTransactionMessageDecoder, getProgramDerivedAddress, getSignatureFromTransaction,
  getTransactionDecoder, getTransactionEncoder,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners, signature, isSolanaError, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR,
  type Address, type AddressesByLookupTableAddress, type Decoder, type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import { getSetComputeUnitLimitInstruction, getSetComputeUnitPriceInstruction } from '@solana-program/compute-budget';
import { decodeAnchorEvents, EVENT_CPI_TAG } from '@eros/solana-clients/events';
import { EROS_ENGINE_PROGRAM_ADDRESS } from '@eros/solana-clients/engine';
import { EROS_NATIVE_PROGRAM_ADDRESS } from '@eros/solana-clients/native';
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle';
import { EROS_VENUE_PROGRAM_ADDRESS } from '@eros/solana-clients/venue';
import { SolanaTransactionError } from '@eros/solana-clients/errors';
import type { ChainAdapter, ChainEvent, ChainIdentity, ConfirmedTransaction } from './index.js';

// Official ClusterType::get_genesis_hash values from Solana SDK v1.18.26. A loopback
// proxy to a public cluster is still a public writer even if its manifest matches.
const publicGenesis = new Set([
  '5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d',
  '4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY',
  'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG',
]);

const DEVNET_GENESIS = 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG';

/**
 * CP10 writes are authorized on an owned local validator. CP14 (owner decision 2026-12-06): devnet writes too, but
 * only when the RPC's genesis is devnet and the process sets EROS_ALLOW_DEVNET_WRITES=1. Mainnet and testnet stay
 * refused.
 */
export function assertLocalSolanaWrites(rpcUrl: string, genesisHash: string, env: Record<string, string | undefined> = process.env): void {
  if (genesisHash === DEVNET_GENESIS && env.EROS_ALLOW_DEVNET_WRITES === '1') return;
  const url = new URL(rpcUrl);
  if (!['localhost', '127.0.0.1', '[::1]'].includes(url.hostname) || publicGenesis.has(genesisHash)) {
    throw new Error('Public Solana spending requires separate owner approval.');
  }
}

/** Preserve the existing supervisor's transport classification across Kit's dev/production messages. */
export function solanaServiceError(error: unknown): string {
  if (isSolanaError(error, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR)) return `HTTP_${error.context.statusCode}`;
  return error instanceof Error ? error.message : String(error);
}

export type SolanaRead<T> =
  | { address: Address; decoder: Decoder<T>; expectedOwner?: Address }
  | { instruction: Instruction; decoder: Decoder<T> };
export type SolanaWrite = {
  instructions: readonly Instruction[];
  lookupTables?: AddressesByLookupTableAddress;
  computeUnitLimit?: number;
  computeUnitPriceMicroLamports?: bigint;
};
export type SolanaEventFilter = { programAddress: Address; onError?: (error: unknown) => void };
export type SolanaBuiltTransaction = {
  transaction: Awaited<ReturnType<typeof signTransactionMessageWithSigners>>;
  lastValidBlockHeight: bigint;
  instructions: readonly Instruction[];
};

/** Persist signed wire bytes, never signer handles or private key material. */
export type SerializedSolanaTransaction = {
  wire: string;
  signature: string;
  blockhash: string;
  lastValidBlockHeight: string;
  instructions: {
    programAddress: string;
    accounts?: { address: string; role: number }[];
    data?: number[];
  }[];
};

export function serializeSolanaTransaction(built: SolanaBuiltTransaction): SerializedSolanaTransaction {
  const lifetime = built.transaction.lifetimeConstraint;
  if (!('blockhash' in lifetime) || lifetime.lastValidBlockHeight !== built.lastValidBlockHeight) {
    throw new Error('A journaled service transaction requires its original blockhash lifetime.');
  }
  return {
    wire: getBase64EncodedWireTransaction(built.transaction), signature: getSignatureFromTransaction(built.transaction),
    blockhash: lifetime.blockhash, lastValidBlockHeight: built.lastValidBlockHeight.toString(),
    instructions: built.instructions.map(ix => ({ programAddress: ix.programAddress,
      ...(ix.accounts && { accounts: ix.accounts.map(a => ({ address: a.address, role: a.role })) }),
      ...(ix.data && { data: Array.from(ix.data) }),
    })),
  };
}

export function restoreSolanaTransaction(stored: SerializedSolanaTransaction): SolanaBuiltTransaction {
  if (!/^[0-9]+$/.test(stored.lastValidBlockHeight)) throw new Error('Invalid journaled block height.');
  const decoded = getTransactionDecoder().decode(getBase64Encoder().encode(stored.wire));
  assertIsFullySignedTransaction(decoded);
  assertIsTransactionWithinSizeLimit(decoded);
  if (getSignatureFromTransaction(decoded) !== stored.signature ||
      getBase64EncodedWireTransaction(decoded) !== stored.wire ||
      getCompiledTransactionMessageDecoder().decode(decoded.messageBytes).lifetimeToken !== stored.blockhash) {
    throw new Error('Journaled transaction identity does not match its signed wire bytes.');
  }
  const lastValidBlockHeight = BigInt(stored.lastValidBlockHeight);
  const instructions: Instruction[] = stored.instructions.map(ix => ({ programAddress: address(ix.programAddress),
    ...(ix.accounts && { accounts: ix.accounts.map(a => {
      if (![0, 1, 2, 3].includes(a.role)) throw new Error('Invalid journaled account role.');
      return { address: address(a.address), role: a.role as 0 | 1 | 2 | 3 };
    }) }),
    ...(ix.data && { data: Uint8Array.from(ix.data) }),
  }));
  return { transaction: { ...decoded, lifetimeConstraint: { blockhash: blockhash(stored.blockhash), lastValidBlockHeight } },
    lastValidBlockHeight, instructions };
}

const erosPrograms = new Set<string>([EROS_ENGINE_PROGRAM_ADDRESS, EROS_ORACLE_PROGRAM_ADDRESS,
  EROS_VENUE_PROGRAM_ADDRESS, EROS_NATIVE_PROGRAM_ADDRESS]);
const authorities = new Map<string, Promise<Address>>();

/** Decodes Eros event self-CPIs. Any program can emit tag-prefixed inner instructions,
 * so only the four Eros programs are inspected; their authority cannot be forged. */
export async function transactionEvents(keys: readonly string[],
  inner: readonly { instructions: readonly { programIdIndex: number; accounts: readonly number[]; data: string }[] }[]) {
  const events: ChainEvent[] = [];
  for (const group of inner) for (const ix of group.instructions) {
    const bytes = getBase58Encoder().encode(ix.data);
    if (!EVENT_CPI_TAG.every((byte, i) => bytes[i] === byte)) continue;
    const programAddress = keys[ix.programIdIndex];
    if (!erosPrograms.has(programAddress)) continue;
    let authority = authorities.get(programAddress);
    if (!authority) {
      authority = getProgramDerivedAddress({ programAddress: address(programAddress), seeds: ['__event_authority'] }).then(([key]) => key);
      authorities.set(programAddress, authority);
    }
    if (ix.accounts.length !== 1 || keys[ix.accounts[0]] !== await authority) {
      throw new Error(`Invalid event-CPI authority for program ${programAddress}.`);
    }
    events.push(...decodeAnchorEvents(programAddress, Uint8Array.from(bytes.slice(EVENT_CPI_TAG.length))));
  }
  return events;
}

function pause(ms: number, signal?: AbortSignal): Promise<void> {
  signal?.throwIfAborted();
  return new Promise((resolve, reject) => {
    const finish = () => { signal?.removeEventListener('abort', abort); resolve(); };
    const timer = setTimeout(finish, ms);
    const abort = () => { clearTimeout(timer); signal?.removeEventListener('abort', abort); reject(signal?.reason); };
    signal?.addEventListener('abort', abort, { once: true });
  });
}

/** `wsUrl` defaults to `rpcUrl` with a ws scheme on the same port; a local validator listens on RPC port + 1. */
export function createSolanaChain({ rpcUrl, wsUrl, signer, commitment = 'confirmed', timeoutMs = 60_000 }: {
  rpcUrl: string; wsUrl?: string; signer: TransactionSigner;
  commitment?: 'confirmed' | 'finalized'; timeoutMs?: number;
}) {
  const rpc = createSolanaRpc(rpcUrl);
  const submitted = new Map<string, bigint>();
  const transactionAtCommitment = (id: string, abortSignal?: AbortSignal) => rpc.getTransaction(signature(id), {
    commitment, encoding: 'json', maxSupportedTransactionVersion: 0,
  }).send({ abortSignal });
  type RpcTransaction = NonNullable<Awaited<ReturnType<typeof transactionAtCommitment>>>;

  async function receipt(id: string, raw: RpcTransaction): Promise<ConfirmedTransaction<RpcTransaction>> {
    if (!raw.meta) throw new Error(`Transaction ${id} has no execution metadata.`);
    const keys = [...raw.transaction.message.accountKeys,
      ...(raw.meta.loadedAddresses?.writable ?? []), ...(raw.meta.loadedAddresses?.readonly ?? [])];
    if (raw.meta.err) throw new SolanaTransactionError({ error: raw.meta.err, signature: id,
      logs: raw.meta.logMessages ?? [],
      programAddresses: raw.transaction.message.instructions.map(ix => keys[ix.programIdIndex]),
    });
    const events = await transactionEvents(keys, raw.meta.innerInstructions ?? []);
    const returned = raw.meta.returnData;
    return { id, block: raw.slot, events, raw,
      ...(returned && { returnData: { programAddress: returned.programId,
        data: Uint8Array.from(getBase64Encoder().encode(returned.data[0])) } }),
    };
  }

  async function prepareTx(request: SolanaWrite) {
    const { value: lifetime } = await rpc.getLatestBlockhash({ commitment }).send();
    const instructions = [
      ...(request.computeUnitLimit === undefined ? [] : [getSetComputeUnitLimitInstruction({ units: request.computeUnitLimit })]),
      ...(request.computeUnitPriceMicroLamports === undefined ? [] : [
        getSetComputeUnitPriceInstruction({ microLamports: request.computeUnitPriceMicroLamports }),
      ]),
      ...request.instructions,
    ];
    const message = appendTransactionMessageInstructions(instructions,
      setTransactionMessageLifetimeUsingBlockhash(lifetime,
        setTransactionMessageFeePayerSigner(signer, createTransactionMessage({ version: 0 }))));
    const compiledMessage = request.lookupTables
      ? compressTransactionMessageUsingAddressLookupTables(message, request.lookupTables) : message;
    const transaction = compileTransaction(compiledMessage);
    const bytes = getTransactionEncoder().encode(transaction).length;
    if (bytes > 1232) throw new Error(`Transaction is ${bytes} bytes; Solana permits 1232. Use an address lookup table or a smaller signature/URI bundle.`);
    return { message: compiledMessage, transaction, lastValidBlockHeight: lifetime.lastValidBlockHeight, instructions };
  }

  async function buildTx(request: SolanaWrite): Promise<SolanaBuiltTransaction> {
    const built = await prepareTx(request);
    const transaction = await signTransactionMessageWithSigners(built.message);
    assertIsTransactionWithinSizeLimit(transaction);
    return { transaction,
      lastValidBlockHeight: built.lastValidBlockHeight, instructions: built.instructions };
  }

  /** Unsigned probes cannot be broadcast by an RPC outside a service's journal. */
  async function buildSimulationTx(request: SolanaWrite) {
    const built = await prepareTx(request);
    return { transaction: built.transaction, lastValidBlockHeight: built.lastValidBlockHeight, instructions: built.instructions };
  }

  async function reads(request: { identity: true }): Promise<Extract<ChainIdentity, { chain: 'solana' }>>;
  async function reads<T>(request: SolanaRead<T>): Promise<{ data: T; slot: bigint }>;
  async function reads<T>(request: SolanaRead<T> | { identity: true }): Promise<
    { data: T; slot: bigint } | Extract<ChainIdentity, { chain: 'solana' }>> {
    if ('identity' in request) return { chain: 'solana' as const, genesisHash: await rpc.getGenesisHash().send() };
    if ('address' in request) {
      const response = await rpc.getAccountInfo(request.address, { encoding: 'base64', commitment }).send();
      if (!response.value) throw new Error(`Account ${request.address} does not exist.`);
      if (request.expectedOwner && response.value.owner !== request.expectedOwner) {
        throw new Error(`Account ${request.address} owner does not match ${request.expectedOwner}.`);
      }
      return { slot: response.context.slot, data: request.decoder.decode(getBase64Encoder().encode(response.value.data[0])) };
    }
    const built = await buildSimulationTx({ instructions: [request.instruction], computeUnitLimit: 1_260_000 });
    const result = await rpc.simulateTransaction(getBase64EncodedWireTransaction(built.transaction), {
      encoding: 'base64', commitment, sigVerify: false, replaceRecentBlockhash: true,
    }).send();
    if (result.value.err) throw new SolanaTransactionError({ error: result.value.err,
      logs: result.value.logs ?? [], programAddresses: built.instructions.map(ix => ix.programAddress) });
    const returned = result.value.returnData;
    if (!returned || returned.programId !== request.instruction.programAddress) {
      throw new Error(`Missing return data from program ${request.instruction.programAddress}.`);
    }
    return { slot: result.context.slot, data: request.decoder.decode(getBase64Encoder().encode(returned.data[0])) };
  }

  /** Expiry is detected only for signatures this instance sent; any other signature
   * (a subscription's, or one sent by another adapter) waits the full timeout. */
  async function confirm(id: string, abortSignal?: AbortSignal): Promise<ConfirmedTransaction<RpcTransaction>> {
    const until = Date.now() + timeoutMs;
    while (Date.now() < until) {
      abortSignal?.throwIfAborted();
      const raw = await transactionAtCommitment(id, abortSignal);
      if (raw) {
        submitted.delete(id);
        return receipt(id, raw);
      }
      const expiry = submitted.get(id);
      if (expiry !== undefined && await rpc.getBlockHeight({ commitment }).send({ abortSignal }) > expiry) {
        // Transaction metadata can lag a landed signature. Only a missing
        // historical signature proves expiration; otherwise keep reconciling.
        const statuses = await rpc.getSignatureStatuses([signature(id)], { searchTransactionHistory: true }).send({ abortSignal });
        if (statuses.value[0] === null) {
          submitted.delete(id);
          throw new Error(`Transaction ${id} expired before ${commitment} confirmation.`);
        }
      }
      await pause(200, abortSignal);
    }
    throw new Error(`Transaction ${id} confirmation timed out; reconcile its signature before retrying.`);
  }

  const adapter = {
    chain: 'solana' as const,
    reads, buildTx, buildSimulationTx,
    decodeReceipt: receipt,
    async receiptAt(id: string, at: 'confirmed' | 'finalized', abortSignal?: AbortSignal) {
      const raw = await rpc.getTransaction(signature(id), {
        commitment: at, encoding: 'json', maxSupportedTransactionVersion: 0,
      }).send({ abortSignal });
      return raw ? receipt(id, raw) : null;
    },
    async send(built: SolanaBuiltTransaction) {
      const id = getSignatureFromTransaction(built.transaction);
      try {
        const sent = await rpc.sendTransaction(getBase64EncodedWireTransaction(built.transaction), {
          encoding: 'base64', preflightCommitment: commitment,
        }).send();
        if (sent !== id) throw new Error('RPC returned a different transaction signature.');
        submitted.set(id, built.lastValidBlockHeight);
        return id;
      } catch (error) {
        throw new SolanaTransactionError({ error, signature: id,
          programAddresses: built.instructions.map(ix => ix.programAddress) });
      }
    },
    confirm,
    async subscribeEvents(filter: SolanaEventFilter, listener: (event: ChainEvent) => void) {
      const abort = new AbortController();
      const subscriptions = createSolanaRpcSubscriptions(wsUrl ?? rpcUrl.replace(/^http/, 'ws'));
      const stream = await subscriptions.logsNotifications({ mentions: [filter.programAddress] }, { commitment })
        .subscribe({ abortSignal: abort.signal });
      let failure: unknown;
      const task = (async () => {
        try {
          // Log notifications identify transactions; event payloads come from their self-CPIs.
          // One failed notification (RPC error, timeout, rejected receipt) is reported, not fatal.
          for await (const notification of stream) {
            if (abort.signal.aborted) break;
            if (notification.value.err) continue;
            try {
              const confirmed = await confirm(notification.value.signature, abort.signal);
              if (abort.signal.aborted) break;
              for (const event of confirmed.events) if (event.programAddress === filter.programAddress) listener(event);
            } catch (error) {
              if (abort.signal.aborted) break;
              failure = error; filter.onError?.(error);
            }
          }
        } catch (error) {
          if (!abort.signal.aborted) { failure = error; filter.onError?.(error); }
        }
      })();
      return async () => {
        abort.abort();
        await task;
        if (failure && !filter.onError) throw failure;
      };
    },
  };
  return adapter satisfies ChainAdapter<SolanaRead<unknown>, SolanaWrite, SolanaBuiltTransaction,
    ConfirmedTransaction, SolanaEventFilter>;
}

export type SolanaChain = ReturnType<typeof createSolanaChain>;
