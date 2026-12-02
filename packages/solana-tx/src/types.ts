import type { Address, AddressesByLookupTableAddress, Instruction, TransactionSigner, createSolanaRpc } from '@solana/kit';
import type { ChainEvent, ConfirmedTransaction } from '@eros/chain';
import type { SolanaChain } from '@eros/chain/solana';

/** Operator-supplied native-fee limits; no exchange rate or EVM key is accepted. */
export type SolanaFeeBudget = {
  computeUnitMarginBps: bigint;
  maxPriorityFeeMicroLamports: bigint;
  maxFeeLamports: bigint;
  totalFeeLamports: bigint;
  maxTransactions: bigint;
  minBalanceLamports: bigint;
};

export type JournalIdentity = { genesisHash: string; role: string; payer: Address };
export type TxStatus = 'pending' | 'confirmed' | 'finalized' | 'expired';
export type TxAttempt = {
  signature: string;
  wire: string;
  lastValidBlockHeight: bigint;
  createdSlot: bigint;
  computeUnitLimit: number;
  computeUnitPriceMicroLamports: bigint;
  feeLamports: bigint;
  status: TxStatus;
  outcome?: 'succeeded' | 'failed' | 'expired';
  error?: unknown;
};

export type TxRecord = {
  id: string;
  requestHash: string;
  status: TxStatus;
  signature: string;
  wire: string;
  lastValidBlockHeight: bigint;
  attempts: TxAttempt[];
  outcome?: 'succeeded' | 'failed' | 'expired';
  /** Present only after successful finalized execution. */
  receipt?: ConfirmedTransaction;
};

export type SolanaTxRequest = {
  id: string;
  instructions: readonly Instruction[];
  lookupTables?: AddressesByLookupTableAddress;
};

export type SolanaRpc = ReturnType<typeof createSolanaRpc>;
export type SolanaTxServiceOptions = {
  chain: SolanaChain;
  rpc: SolanaRpc;
  signer: TransactionSigner;
  signers?: readonly TransactionSigner[];
};

export type EventCursor = { signature: string; slot: bigint };
export type ScannedEvent = { id: string; index: number; event: ChainEvent };
export type ScannedTransaction = EventCursor & {
  receipt: ConfirmedTransaction;
  events: ScannedEvent[];
};
export type IdempotentEventProcessor = (delivery: ScannedTransaction) => Promise<void>;
