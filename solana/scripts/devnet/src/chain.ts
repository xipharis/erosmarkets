// Sending for the deployment: simulate to size the compute limit, send through the shared @eros/chain adapter,
// confirm at `finalized` (each step builds on settled state). Signers are the kit signers attached to the
// instructions; the fee payer is the first argument.
import {
  createSolanaRpc, getBase64EncodedWireTransaction, type Address, type Instruction, type TransactionSigner,
} from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';

export type Rpc = ReturnType<typeof createSolanaRpc>;

export type Sender = {
  rpc: Rpc;
  url: string;
  /** Sends `instructions` in one transaction paid by `payer`; returns the signature and its slot. */
  send(payer: TransactionSigner, instructions: readonly Instruction[], label: string): Promise<{ signature: string; slot: bigint }>;
  exists(a: Address): Promise<boolean>;
  balance(a: Address): Promise<bigint>;
  waitFinalized(slot: bigint): Promise<void>;
};

const MAX_CU = 1_400_000;

export function sender(url: string, priorityMicroLamports: bigint): Sender {
  const rpc = createSolanaRpc(url);
  const chains = new Map<string, ReturnType<typeof createSolanaChain>>();
  const chainFor = (payer: TransactionSigner) => {
    let c = chains.get(payer.address);
    if (!c) chains.set(payer.address, c = createSolanaChain({ rpcUrl: url, signer: payer, commitment: 'finalized', timeoutMs: 180_000 }));
    return c;
  };
  const priority = priorityMicroLamports > 0n ? { computeUnitPriceMicroLamports: priorityMicroLamports } : {};

  async function send(payer: TransactionSigner, instructions: readonly Instruction[], label: string) {
    const chain = chainFor(payer);
    const probe = await chain.buildSimulationTx({ instructions, computeUnitLimit: MAX_CU });
    const sim = await rpc.simulateTransaction(getBase64EncodedWireTransaction(probe.transaction), {
      encoding: 'base64', commitment: 'confirmed', sigVerify: false, replaceRecentBlockhash: true,
    }).send();
    if (sim.value.err) {
      throw new Error(`${label}: simulation failed: ${JSON.stringify(sim.value.err, (_, v) => typeof v === 'bigint' ? v.toString() : v)}\n`
        + (sim.value.logs ?? []).slice(-25).join('\n'));
    }
    const used = Number(sim.value.unitsConsumed ?? 200_000n);
    const computeUnitLimit = Math.min(MAX_CU, Math.ceil(used * 1.1) + 1_000);
    for (let attempt = 1; ; attempt++) {
      const built = await chain.buildTx({ instructions, computeUnitLimit, ...priority });
      const id = await chain.send(built);
      try {
        const receipt = await chain.confirm(id);
        console.error(`  ✓ ${label}  ${id}  (slot ${receipt.block}, ${used} CU)`);
        return { signature: id, slot: receipt.block };
      } catch (e) {
        // Only an expired blockhash is retried (the transaction provably did not land); anything else stops.
        if (attempt >= 3 || !/expired before/.test((e as Error).message)) throw e;
        console.error(`  … ${label}: expired, resending (${attempt})`);
      }
    }
  }

  return {
    rpc, url, send,
    exists: async (a) => (await rpc.getAccountInfo(a, { encoding: 'base64', commitment: 'finalized' }).send()).value !== null,
    balance: async (a) => (await rpc.getBalance(a, { commitment: 'confirmed' }).send()).value,
    async waitFinalized(slot) {
      while (await rpc.getSlot({ commitment: 'finalized' }).send() < slot) await new Promise((ok) => setTimeout(ok, 500));
    },
  };
}
