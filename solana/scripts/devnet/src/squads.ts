// SD-31: oracle governance is the vault of a Squads v4 multisig (2-of-3, time lock). This module creates the
// multisig and runs governed oracle instructions through it: create a vault transaction and proposal per action,
// approve with two members, wait the time lock once for the whole batch, then execute in order.
import * as multisig from '@sqds/multisig';
import {
  Connection, Keypair, PublicKey, TransactionInstruction, TransactionMessage, type Signer,
} from '@solana/web3.js';
import { AccountRole, type Instruction } from '@solana/kit';

export const SQUADS_PROGRAM = multisig.PROGRAM_ID;
const { Permissions } = multisig.types;

export const toWeb3 = (ix: Instruction): TransactionInstruction => new TransactionInstruction({
  programId: new PublicKey(ix.programAddress),
  keys: (ix.accounts ?? []).map((a) => ({
    pubkey: new PublicKey(a.address),
    isSigner: a.role === AccountRole.READONLY_SIGNER || a.role === AccountRole.WRITABLE_SIGNER,
    isWritable: a.role === AccountRole.WRITABLE || a.role === AccountRole.WRITABLE_SIGNER,
  })),
  data: Buffer.from(ix.data ?? new Uint8Array()),
});

export const keypair = (bytes: Uint8Array) => Keypair.fromSecretKey(bytes);

async function confirmSig(c: Connection, sig: string, label: string) {
  for (let i = 0; i < 360; i++) {
    // Some RPC providers refuse `searchTransactionHistory`; recent statuses cover a just-sent transaction, and
    // a finalized getTransaction covers one that has left the status cache.
    const s = (await c.getSignatureStatuses([sig])).value[0];
    if (s?.err) throw new Error(`${label}: ${sig} failed: ${JSON.stringify(s.err)}`);
    if (s?.confirmationStatus === 'finalized') { console.error(`  ✓ ${label}  ${sig}  (slot ${s.slot})`); return s.slot; }
    if (!s && i % 10 === 9) {
      const t = await c.getTransaction(sig, { commitment: 'finalized', maxSupportedTransactionVersion: 0 });
      if (t?.meta?.err) throw new Error(`${label}: ${sig} failed: ${JSON.stringify(t.meta.err)}`);
      if (t) { console.error(`  ✓ ${label}  ${sig}  (slot ${t.slot})`); return t.slot; }
    }
    await new Promise((ok) => setTimeout(ok, 1_000));
  }
  throw new Error(`${label}: ${sig} not finalized in 6 minutes; reconcile before retrying`);
}

export type Squads = {
  multisigPda: PublicKey;
  vault: PublicKey;
  members: Keypair[];
};

export function squadsFor(createKey: PublicKey, members: Keypair[]): Squads {
  const [multisigPda] = multisig.getMultisigPda({ createKey });
  const [vault] = multisig.getVaultPda({ multisigPda, index: 0 });
  return { multisigPda, vault, members };
}

/** Creates the multisig if it does not exist; returns the signature (or null when it already existed). */
export async function createMultisig(c: Connection, payer: Keypair, createKey: Keypair, s: Squads, threshold: number, timeLock: number) {
  if (await c.getAccountInfo(s.multisigPda, 'finalized')) return null;
  const [programConfigPda] = multisig.getProgramConfigPda({});
  const config = await multisig.accounts.ProgramConfig.fromAccountAddress(c, programConfigPda);
  const sig = await multisig.rpc.multisigCreateV2({
    connection: c, treasury: config.treasury, createKey, creator: payer, multisigPda: s.multisigPda,
    configAuthority: null, threshold, timeLock, rentCollector: null,
    members: s.members.map((m) => ({ key: m.publicKey, permissions: Permissions.all() })),
    sendOptions: { preflightCommitment: 'confirmed' },
  });
  await confirmSig(c, sig, 'squads: create multisig');
  return sig;
}

/** Reads the deployed multisig: threshold, time lock, members (SD-31 verification from chain state). */
export async function readMultisig(c: Connection, s: Squads) {
  const m = await multisig.accounts.Multisig.fromAccountAddress(c, s.multisigPda, 'finalized');
  return {
    threshold: m.threshold, timeLock: m.timeLock, configAuthority: m.configAuthority.toBase58(),
    members: m.members.map((x) => x.key.toBase58()), transactionIndex: BigInt(m.transactionIndex.toString()),
  };
}

export type GovernedAction = { label: string; instructions: Instruction[] };

/** Runs `actions` through the multisig vault. Every action becomes one vault transaction; all are proposed and
 * approved first, the time lock is waited once, then they execute in order. Returns each action's signatures. */
export async function governed(c: Connection, payer: Keypair, s: Squads, actions: GovernedAction[], timeLockSeconds: number) {
  const [creator, second] = s.members as [Keypair, Keypair];
  const out: { label: string; index: bigint; signatures: string[] }[] = [];
  let index = (await readMultisig(c, s)).transactionIndex;
  for (const a of actions) {
    index += 1n;
    const { blockhash } = await c.getLatestBlockhash('finalized');
    const message = new TransactionMessage({ payerKey: s.vault, recentBlockhash: blockhash, instructions: a.instructions.map(toWeb3) });
    const sigs: string[] = [];
    const run = async (label: string, f: () => Promise<string>) => { const sig = await f(); await confirmSig(c, sig, `${a.label}: ${label}`); sigs.push(sig); };
    const signers: Signer[] = [creator];
    await run('propose', () => multisig.rpc.vaultTransactionCreate({ connection: c, feePayer: payer, multisigPda: s.multisigPda,
      transactionIndex: index, creator: creator.publicKey, rentPayer: payer.publicKey, vaultIndex: 0, ephemeralSigners: 0,
      transactionMessage: message, signers, sendOptions: { preflightCommitment: 'confirmed' } }));
    await run('proposal', () => multisig.rpc.proposalCreate({ connection: c, feePayer: payer, creator, rentPayer: payer,
      multisigPda: s.multisigPda, transactionIndex: index, sendOptions: { preflightCommitment: 'confirmed' } }));
    for (const member of [creator, second]) {
      await run(`approve ${member.publicKey.toBase58().slice(0, 6)}`, () => multisig.rpc.proposalApprove({ connection: c,
        feePayer: payer, member, multisigPda: s.multisigPda, transactionIndex: index, sendOptions: { preflightCommitment: 'confirmed' } }));
    }
    out.push({ label: a.label, index, signatures: sigs });
  }
  if (out.length === 0) return out;
  // The time lock counts from each proposal's approval; the last approval is the latest.
  const waitMs = (timeLockSeconds + 15) * 1_000;
  console.error(`  … time lock: waiting ${timeLockSeconds + 15} s before executing ${out.length} governed action(s)`);
  await new Promise((ok) => setTimeout(ok, waitMs));
  for (const o of out) {
    for (let attempt = 1; ; attempt++) {
      try {
        const sig = await multisig.rpc.vaultTransactionExecute({ connection: c, feePayer: payer, multisigPda: s.multisigPda,
          transactionIndex: o.index, member: creator.publicKey, signers: [creator], sendOptions: { preflightCommitment: 'confirmed' } });
        await confirmSig(c, sig, `${o.label}: execute`);
        o.signatures.push(sig);
        break;
      } catch (e) {
        // TimeLockNotReleased: the chain clock can lag wall time; wait and retry a few times.
        if (attempt >= 6 || !/TimeLockNotReleased|0x1782|6018/.test(String((e as Error).message) + JSON.stringify((e as { logs?: unknown }).logs ?? ''))) throw e;
        console.error(`  … ${o.label}: time lock not yet released on chain, retrying in 30 s`);
        await new Promise((ok) => setTimeout(ok, 30_000));
      }
    }
  }
  return out;
}

/** SD-31 test support: executing before the time lock must fail. Returns the error text (or throws if it executed). */
export async function executeEarlyMustFail(c: Connection, payer: Keypair, s: Squads, action: GovernedAction) {
  const [creator, second] = s.members as [Keypair, Keypair];
  const index = (await readMultisig(c, s)).transactionIndex + 1n;
  const { blockhash } = await c.getLatestBlockhash('finalized');
  const message = new TransactionMessage({ payerKey: s.vault, recentBlockhash: blockhash, instructions: action.instructions.map(toWeb3) });
  await confirmSig(c, await multisig.rpc.vaultTransactionCreate({ connection: c, feePayer: payer, multisigPda: s.multisigPda,
    transactionIndex: index, creator: creator.publicKey, rentPayer: payer.publicKey, vaultIndex: 0, ephemeralSigners: 0,
    transactionMessage: message, signers: [creator] }), 'early test: propose');
  await confirmSig(c, await multisig.rpc.proposalCreate({ connection: c, feePayer: payer, creator, rentPayer: payer,
    multisigPda: s.multisigPda, transactionIndex: index }), 'early test: proposal');
  for (const member of [creator, second]) {
    await confirmSig(c, await multisig.rpc.proposalApprove({ connection: c, feePayer: payer, member, multisigPda: s.multisigPda,
      transactionIndex: index }), 'early test: approve');
  }
  try {
    const sig = await multisig.rpc.vaultTransactionExecute({ connection: c, feePayer: payer, multisigPda: s.multisigPda,
      transactionIndex: index, member: creator.publicKey, signers: [creator] });
    await confirmSig(c, sig, 'early test: execute');
  } catch (e) {
    return { index, error: String((e as Error).message).slice(0, 300) };
  }
  throw new Error('SD-31 violated: a governed action executed before the time lock');
}
