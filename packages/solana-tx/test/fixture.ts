import { address, createKeyPairSignerFromBytes, createSolanaRpc, getProgramDerivedAddress } from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { SolanaTxJournal, SolanaTxService, type SolanaFeeBudget } from '../src/index.js';

export type Fixture = {
  rpcUrl: string; genesisHash: string; artifact: string; clock: { unixTimestamp: number };
  trader: number[]; token: string; mint: string;
  market: { id: number[]; market: string; book: string; traders: string; observations: string; reserve: string };
};

// Test-only native-fee allowance. No production budget or monetary default is set.
export const TEST_BUDGET: SolanaFeeBudget = { computeUnitMarginBps: 1_000n, maxPriorityFeeMicroLamports: 0n,
  maxFeeLamports: 20_000n, totalFeeLamports: 60_000n, maxTransactions: 3n, minBalanceLamports: 0n };

export async function fixtureService(f: Fixture, path: string, rpcUrl = f.rpcUrl) {
  const signer = await createKeyPairSignerFromBytes(Uint8Array.from(f.trader));
  const rpc = createSolanaRpc(rpcUrl);
  const chain = createSolanaChain({ rpcUrl, signer });
  const journal = new SolanaTxJournal({ path, identity: { genesisHash: f.genesisHash, role: 'publisher-chain-test', payer: signer.address },
    budget: TEST_BUDGET, leaseMs: 1_000 });
  const service = new SolanaTxService({ rpc, chain, signer, journal });
  const [eventAuthority] = await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, seeds: ['__event_authority'] });
  const [vaultAccount] = await engine.findVaultAccountPda({ owner: signer.address });
  const deposit = engine.getDepositInstruction({ global: (await engine.findGlobalPda())[0],
    collateralVault: (await engine.findCollateralVaultPda())[0], vaultToken: (await engine.findVaultTokenPda())[0],
    mint: address(f.mint), ownerToken: address(f.token), vaultAccount, owner: signer,
    eventAuthority, program: engine.EROS_ENGINE_PROGRAM_ADDRESS, atoms: 100_000n });
  return { signer, rpc, chain, journal, service, deposit, vaultAccount };
}
