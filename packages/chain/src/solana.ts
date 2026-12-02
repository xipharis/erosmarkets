import {
  appendTransactionMessageInstructions, compressTransactionMessageUsingAddressLookupTables,
  createSolanaRpc, createSolanaRpcSubscriptions, createTransactionMessage,
  getBase58Encoder, getBase64EncodedWireTransaction, getBase64Encoder,
  getProgramDerivedAddress, getSignatureFromTransaction, getTransactionEncoder,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners, signature,
  type Address, type AddressesByLookupTableAddress, type Decoder, type Instruction,
  type TransactionSigner,
} from '@solana/kit';
import { getSetComputeUnitLimitInstruction } from '@solana-program/compute-budget';
import { decodeAnchorEvents, EVENT_CPI_TAG } from '@eros/solana-clients/events';
import { SolanaTransactionError } from '@eros/solana-clients/errors';
import type { ChainAdapter, ChainEvent, ChainIdentity, ConfirmedTransaction } from './index.js';

export type SolanaRead<T> =
  | { address: Address; decoder: Decoder<T>; expectedOwner?: Address }
  | { instruction: Instruction; decoder: Decoder<T> };
export type SolanaWrite = {
  instructions: readonly Instruction[];
  lookupTables?: AddressesByLookupTableAddress;
  computeUnitLimit?: number;
};
export type SolanaEventFilter = { programAddress: Address; onError?: (error: unknown) => void };
export type SolanaBuiltTransaction = {
  transaction: Awaited<ReturnType<typeof signTransactionMessageWithSigners>>;
  lastValidBlockHeight: bigint;
  instructions: readonly Instruction[];
};

function pause(ms: number, signal?: AbortSignal): Promise<void> {
  signal?.throwIfAborted();
  return new Promise((resolve, reject) => {
    const finish = () => { signal?.removeEventListener('abort', abort); resolve(); };
    const timer = setTimeout(finish, ms);
    const abort = () => { clearTimeout(timer); signal?.removeEventListener('abort', abort); reject(signal?.reason); };
    signal?.addEventListener('abort', abort, { once: true });
  });
}

export function createSolanaChain({ rpcUrl, wsUrl, signer, commitment = 'confirmed', timeoutMs = 60_000 }: {
  rpcUrl: string; wsUrl?: string; signer: TransactionSigner;
  commitment?: 'confirmed' | 'finalized'; timeoutMs?: number;
}) {
  const rpc = createSolanaRpc(rpcUrl);
  const submitted = new Map<string, bigint>();
  const authorities = new Map<string, Promise<Address>>();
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
    const events: ChainEvent[] = [];
    for (const group of raw.meta.innerInstructions ?? []) for (const ix of group.instructions) {
      const bytes = getBase58Encoder().encode(ix.data);
      if (!EVENT_CPI_TAG.every((byte, i) => bytes[i] === byte)) continue;
      const programAddress = keys[ix.programIdIndex];
      let authority = authorities.get(programAddress);
      if (!authority) {
        authority = getProgramDerivedAddress({ programAddress, seeds: ['__event_authority'] }).then(([key]) => key);
        authorities.set(programAddress, authority);
      }
      if (ix.accounts.length !== 1 || keys[ix.accounts[0]] !== await authority) {
        throw new Error(`Invalid event-CPI authority for program ${programAddress}.`);
      }
      events.push(...decodeAnchorEvents(programAddress, Uint8Array.from(bytes.slice(EVENT_CPI_TAG.length))));
    }
    const returned = raw.meta.returnData;
    return { id, block: raw.slot, events, raw,
      ...(returned && { returnData: { programAddress: returned.programId,
        data: Uint8Array.from(getBase64Encoder().encode(returned.data[0])) } }),
    };
  }

  async function buildTx(request: SolanaWrite): Promise<SolanaBuiltTransaction> {
    const { value: lifetime } = await rpc.getLatestBlockhash({ commitment }).send();
    const instructions = request.computeUnitLimit === undefined ? request.instructions : [
      getSetComputeUnitLimitInstruction({ units: request.computeUnitLimit }), ...request.instructions,
    ];
    const message = appendTransactionMessageInstructions(instructions,
      setTransactionMessageLifetimeUsingBlockhash(lifetime,
        setTransactionMessageFeePayerSigner(signer, createTransactionMessage({ version: 0 }))));
    const transaction = await signTransactionMessageWithSigners(request.lookupTables
      ? compressTransactionMessageUsingAddressLookupTables(message, request.lookupTables) : message);
    const bytes = getTransactionEncoder().encode(transaction).length;
    if (bytes > 1232) throw new Error(`Transaction is ${bytes} bytes; Solana permits 1232. Use an address lookup table or a smaller signature/URI bundle.`);
    return { transaction, lastValidBlockHeight: lifetime.lastValidBlockHeight, instructions };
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
    const built = await buildTx({ instructions: [request.instruction], computeUnitLimit: 1_260_000 });
    const result = await rpc.simulateTransaction(getBase64EncodedWireTransaction(built.transaction), {
      encoding: 'base64', commitment, sigVerify: true,
    }).send();
    if (result.value.err) throw new SolanaTransactionError({ error: result.value.err,
      logs: result.value.logs ?? [], programAddresses: built.instructions.map(ix => ix.programAddress) });
    const returned = result.value.returnData;
    if (!returned || returned.programId !== request.instruction.programAddress) {
      throw new Error(`Missing return data from program ${request.instruction.programAddress}.`);
    }
    return { slot: result.context.slot, data: request.decoder.decode(getBase64Encoder().encode(returned.data[0])) };
  }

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
    reads, buildTx,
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
          for await (const notification of stream) {
            if (abort.signal.aborted) break;
            if (notification.value.err) continue;
            const confirmed = await confirm(notification.value.signature, abort.signal);
            if (abort.signal.aborted) break;
            for (const event of confirmed.events) if (event.programAddress === filter.programAddress) listener(event);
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
  } satisfies ChainAdapter<SolanaRead<unknown>, SolanaWrite, SolanaBuiltTransaction,
    ConfirmedTransaction, SolanaEventFilter>;
  return adapter;
}

export type SolanaChain = ReturnType<typeof createSolanaChain>;
