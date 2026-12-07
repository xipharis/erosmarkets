/** Transport identity; Solana addresses and genesis hashes remain case-sensitive. */
export type ChainIdentity =
  | { chain: 'evm'; chainId: number }
  | { chain: 'solana'; genesisHash: string };

export type ChainEvent = {
  programAddress: string;
  name: string;
  data: Record<string, unknown>;
};

export type ConfirmedTransaction<Raw = unknown> = {
  id: string;
  block: bigint;
  events: readonly ChainEvent[];
  returnData?: { programAddress: string; data: Uint8Array };
  raw: Raw;
};

/** The shared lifecycle; request/receipt types retain each chain's actual semantics. */
export interface ChainAdapter<Read, Write, Built, Receipt, Filter> {
  readonly chain: ChainIdentity['chain'];
  reads(request: Read): Promise<unknown>;
  buildTx(request: Write): Promise<Built>;
  send(transaction: Built): Promise<string>;
  confirm(id: string): Promise<Receipt>;
  subscribeEvents(filter: Filter, listener: (event: ChainEvent) => void): Promise<() => Promise<void>>;
}
