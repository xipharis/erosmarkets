// CP12: resolution actions on Solana (the EVM ResolutionOracle buttons, `proposePermissionless` and the venue
// dispute). Account wiring follows the CP10 Solana keeper (oracle/services/keeper/src/solana.ts), which runs these
// same instructions against the local programs; here the connected wallet is the payer. Built from one oracle
// snapshot (lib/solana/oracle-reads.ts), so every account comes from the same slot.
import { address, createNoopSigner, getAddressEncoder, getBytesDecoder, getProgramDerivedAddress, getU64Encoder, type Address, type Instruction } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import { keccak256, toBytes } from "viem";
import * as engine from "@eros/solana-clients/engine";
import * as oracle from "@eros/solana-clients/oracle";
import * as venue from "@eros/solana-clients/venue";
import type { readSolanaOracleSnapshot } from "./oracle-reads";
import type { SolanaAccount, SolanaPinnedRead } from "./pinned-read";

export type OracleSnapshot = Awaited<ReturnType<typeof readSolanaOracleSnapshot>>;
type Read = (keys: Address[]) => Promise<SolanaPinnedRead<(SolanaAccount | null)[]>>;
export type OracleAction = "haltScheduled" | "requestResolution" | "escalateToL2" | "openAfterDeadline" | "assertProposal"
  | "syncAssertion" | "finalizeMarket" | "voidMarket" | "expireEarly";

const zero = (b: ArrayLike<number>) => Array.from(b).every((x) => x === 0);
const key = (a: string) => getAddressEncoder().encode(address(a));
const pda = async (program: Address, ...seeds: (string | ArrayLike<number>)[]) =>
  (await getProgramDerivedAddress({ programAddress: program, seeds: seeds.map((x) => (typeof x === "string" ? x : Uint8Array.from(x))) }))[0];

/** `keccak256(market_id ‖ payer ‖ nonce as u64 LE)`: the venue's assertion id (eros-venue lib.rs). The nonce is the
 * resolution's `attempts` when the assertion is made (assertions.rs `assert`). */
export function assertionIdFor(marketId: Uint8Array, payer: string, attempts: number): Uint8Array {
  return toBytes(keccak256(Uint8Array.from([...marketId, ...key(payer), ...getU64Encoder().encode(BigInt(attempts))])));
}

async function accounts(d: OracleSnapshot, owner: string) {
  const s = d.solana, program = s.program, v = s.venueProgram;
  const m = s.market;
  const groupAddress = s.core.groupExclusive && !zero(s.core.groupId) ? await pda(program, "group", s.core.groupId) : s.coreAddress;
  const event = { eventAuthority: await pda(program, "__event_authority"), program };
  const progress = { core: s.coreAddress, resolution: s.resolutionAddress, ...event };
  const engineAccounts = { engineGlobal: (await engine.findGlobalPda())[0], engineMarket: address(m.engine),
    engineTraders: address(m.traders), engineObservations: address(m.observations), engineReserve: address(m.reserve),
    engineEventAuthority: await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, "__event_authority"), engineProgram: engine.EROS_ENGINE_PROGRAM_ADDRESS };
  const venueAccounts = async (assertionId: ArrayLike<number>) => ({
    venueEscrow: await pda(v, "escrow"), venueAssertion: await pda(v, "assertion", assertionId), venueEventAuthority: await pda(v, "__event_authority"),
  });
  return { program, v, groupAddress, event, progress, engineAccounts, venueAccounts, signer: createNoopSigner(address(owner)),
    treasuryAddress: (await oracle.findTreasuryPda())[0], treasuryToken: await pda(program, "treasury", "token"),
    commitment: await pda(program, "commitment", s.marketId) };
}

/** The venue assertion row for the recorded proposal (bound to this market and id). */
async function assertionRow(d: OracleSnapshot, read: Read) {
  const s = d.solana, k = await pda(s.venueProgram, "assertion", s.resolution.assertionId);
  const r = await read([k]);
  const a = r.value[0];
  if (!a || a.owner !== s.venueProgram) throw new Error("The venue assertion is missing.");
  const row = venue.getAssertionDecoder().decode(a.data);
  if (!zero(row.marketId.map((b, i) => b ^ s.marketId[i]!)) || !zero(row.id.map((b, i) => b ^ s.resolution.assertionId[i]!))) {
    throw new Error("The venue assertion does not match this market.");
  }
  return { key: k, row };
}

/** The instruction for one resolution action, paid by `owner`. */
export async function oracleActionInstruction(d: OracleSnapshot, action: OracleAction, owner: string, read: Read): Promise<Instruction> {
  const a = await accounts(d, owner), s = d.solana, r = s.resolution;
  const lifecycle = { ...a.progress, ...a.engineAccounts, globals: s.globalsAddress };
  switch (action) {
    case "haltScheduled": return oracle.getHaltScheduledInstructionAsync(lifecycle, { programAddress: a.program });
    case "requestResolution": return oracle.getRequestResolutionInstructionAsync(lifecycle, { programAddress: a.program });
    case "expireEarly": return oracle.getExpireEarlyInstruction(a.progress, { programAddress: a.program });
    case "escalateToL2": return oracle.getEscalateToL2Instruction(a.progress, { programAddress: a.program });
    case "openAfterDeadline": return oracle.getOpenAfterDeadlineInstruction(a.progress, { programAddress: a.program });
    case "syncAssertion": return oracle.getSyncAssertionInstructionAsync({ resolution: s.resolutionAddress, ...a.event, ...await a.venueAccounts(r.assertionId) }, { programAddress: a.program });
    case "assertProposal": {
      if (!s.trustSet || !s.watchdogAddress) throw new Error("This market has no trust set yet.");
      if (s.trustSet.cfg.venue !== s.venueProgram) throw new Error("The trust set names another venue.");
      return oracle.getAssertProposalInstructionAsync({ ...a.progress, keeper: a.signer, trustSet: s.trustSetAddress, watchdog: s.watchdogAddress,
        globals: s.globalsAddress, text: s.textAddress, group: a.groupAddress, commitment: a.commitment, bondToken: a.treasuryToken,
        ...await a.venueAccounts(assertionIdFor(s.marketId, a.treasuryAddress, r.attempts)) }, { programAddress: a.program });
    }
    case "finalizeMarket": case "voidMarket": {
      const asserted = !zero(r.assertionId) ? (await assertionRow(d, read)).row : undefined;
      const winnerToken = asserted ? (!zero(key(asserted.disputer)) && asserted.resolved && !asserted.truthful ? asserted.disputerToken : asserted.asserterToken)
        : a.treasuryToken;
      const proposerToken = zero(key(r.proposer)) ? a.treasuryToken
        : (await findAssociatedTokenPda({ mint: s.config.usdc, owner: r.proposer, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
      const args = { ...a.progress, ...a.engineAccounts, group: a.groupAddress, commitment: a.commitment, proposerToken,
        owed: await pda(a.program, "owed", key(r.proposer)), payer: a.signer, bondMint: s.config.usdc, winnerToken, ...await a.venueAccounts(r.assertionId) };
      return action === "finalizeMarket" ? oracle.getFinalizeMarketInstructionAsync(args, { programAddress: a.program })
        : oracle.getVoidMarketInstructionAsync(args, { programAddress: a.program });
    }
  }
}

/** `proposePermissionless(outcome, uri, hash)`: the proposer bonds from their own token account. */
export async function proposeInstruction(d: OracleSnapshot, owner: string, outcome: number, uri: string, evidenceHash: Uint8Array): Promise<Instruction> {
  const a = await accounts(d, owner), s = d.solana;
  if (!s.trustSet || !s.watchdogAddress) throw new Error("This market has no trust set yet.");
  if (s.trustSet.cfg.venue !== s.venueProgram) throw new Error("The trust set names another venue.");
  const [bondToken] = await findAssociatedTokenPda({ mint: s.core.uma.bondCurrency, owner: address(owner), tokenProgram: TOKEN_PROGRAM_ADDRESS });
  return oracle.getProposePermissionlessInstructionAsync({ ...a.progress, keeper: a.signer, trustSet: s.trustSetAddress, watchdog: s.watchdogAddress,
    globals: s.globalsAddress, text: s.textAddress, group: a.groupAddress, commitment: a.commitment, bondToken,
    ...await a.venueAccounts(assertionIdFor(s.marketId, owner, s.resolution.attempts)),
    outcome, evidenceUri: new TextEncoder().encode(uri), evidenceHash }, { programAddress: a.program });
}

/** The venue's public dispute of the recorded assertion: the disputer posts the same bond from their token account. */
export async function disputeInstruction(d: OracleSnapshot, owner: string, read: Read): Promise<{ instruction: Instruction; bond: bigint; expiresAt: bigint }> {
  const s = d.solana, { key: assertion, row } = await assertionRow(d, read);
  const [payerToken] = await findAssociatedTokenPda({ mint: s.core.uma.bondCurrency, owner: address(owner), tokenProgram: TOKEN_PROGRAM_ADDRESS });
  const instruction = await venue.getDisputeInstructionAsync({ payer: createNoopSigner(address(owner)), payerToken, assertion,
    eventAuthority: await pda(s.venueProgram, "__event_authority"), program: s.venueProgram }, { programAddress: s.venueProgram });
  return { instruction, bond: row.bond, expiresAt: row.expiresAt };
}

export const ACTIONS: readonly OracleAction[] = ["haltScheduled", "requestResolution", "escalateToL2", "openAfterDeadline", "assertProposal",
  "syncAssertion", "finalizeMarket", "voidMarket", "expireEarly"];
/** The keeper's rule: an action is available when it simulates and does something (a one-byte result is non-zero;
 * finalizeMarket returns its outcome). */
export const actionDoesSomething = (action: OracleAction, value: Uint8Array) => action === "finalizeMarket" ? value.length > 0 : value.length === 1 ? value[0] !== 0 : true;
export const rawReturn = getBytesDecoder();
