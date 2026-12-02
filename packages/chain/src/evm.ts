import {
  decodeEventLog, type Abi, type Address, type Hash, type PublicClient,
  type ReadContractParameters, type SimulateContractParameters, type WalletClient,
  type WriteContractParameters, type Log, type Chain, type Account,
} from 'viem';
import type { ChainAdapter, ChainEvent, ChainIdentity, ConfirmedTransaction } from './index.js';

export type EvmRead = ReadContractParameters;
export type EvmWrite = SimulateContractParameters<Abi, string, readonly unknown[], Chain | undefined, Chain | undefined, Account | Address>;
export type EvmEventFilter = { address: Address; abi: Abi; eventName?: string; onError?: (error: Error) => void };

export function createEvmChain({ publicClient, walletClient, confirmations = 1 }: {
  publicClient: PublicClient; walletClient: WalletClient; confirmations?: number;
}) {
  const submitted = new Map<Hash, Abi>();
  type Built = { request: WriteContractParameters; result: unknown; abi: Abi };
  function decode(log: Log, abi: Abi): ChainEvent | undefined {
    try {
      const event: { eventName?: string; args?: unknown } = decodeEventLog({ abi, data: log.data, topics: log.topics });
      if (event.eventName) return { programAddress: log.address, name: event.eventName,
        data: Object.assign({}, event.args) };
    } catch { /* Other contracts' logs remain available on the raw receipt. */ }
  }
  async function reads(request: { identity: true }): Promise<Extract<ChainIdentity, { chain: 'evm' }>>;
  async function reads(request: EvmRead): Promise<unknown>;
  async function reads(request: EvmRead | { identity: true }) {
    return 'identity' in request ? { chain: 'evm' as const, chainId: await publicClient.getChainId() }
      : publicClient.readContract(request);
  }
  const adapter = {
    chain: 'evm' as const,
    reads,
    async buildTx(request: EvmWrite): Promise<Built> {
      const account = request.account ?? walletClient.account;
      if (!account) throw new Error('A wallet account is required to build a transaction.');
      const built = await publicClient.simulateContract({ ...request, account } as EvmWrite);
      return { result: built.result, abi: request.abi, request: { ...built.request, account,
        chain: walletClient.chain } as WriteContractParameters };
    },
    async send(built: Built) {
      const hash = await walletClient.writeContract(built.request);
      submitted.set(hash, built.abi);
      return hash;
    },
    async confirm(id: string): Promise<ConfirmedTransaction> {
      const hash = id as Hash;
      const receipt = await publicClient.waitForTransactionReceipt({ hash, confirmations });
      const abi = submitted.get(hash);
      submitted.delete(hash);
      if (receipt.status !== 'success') throw new Error(`Transaction ${id} reverted in block ${receipt.blockNumber}.`);
      const events: ChainEvent[] = [];
      if (abi) for (const log of receipt.logs) {
        const event = decode(log, abi);
        if (event) events.push(event);
      }
      return { id, block: receipt.blockNumber, events, raw: receipt };
    },
    async subscribeEvents(filter: EvmEventFilter, listener: (event: ChainEvent) => void) {
      let closed = false;
      const stop = publicClient.watchContractEvent({ ...filter, onLogs(logs) {
        if (!closed) for (const log of logs) {
          const event = decode(log, filter.abi);
          if (event) listener(event);
        }
      }});
      return async () => { closed = true; stop(); };
    },
  } satisfies ChainAdapter<EvmRead, EvmWrite, Built, ConfirmedTransaction, EvmEventFilter>;
  return adapter;
}

export type EvmChain = ReturnType<typeof createEvmChain>;
