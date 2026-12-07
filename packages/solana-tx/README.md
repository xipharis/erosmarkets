# Solana service transactions and event history

This package adds durable service recovery to CP09's `@eros/chain/solana` adapter.
The adapter remains responsible for transaction construction, signing, sending,
wire restoration and event-CPI decoding. Local keypairs and KMS implementations
both supply the existing Kit `TransactionSigner` interface. The optional keypair
loader requires a private file and checks a separately configured role address
when supplied. Permissionless roles may discover the address from that file;
service startup still rejects shared keys across roles.

Create one `SolanaTxJournal` with an outside-repository private `path`,
`identity: { genesisHash, role, payer }`, and an explicit `SolanaFeeBudget`.
Only genesis, role and payer are immutable. Configured caps apply at the next
open, including reductions below already reserved fees. `totalFeeLamports` and
`maxTransactions` reset at 00:00 UTC; the per-transaction cap is unchanged. Every
signed attempt counts against its signing day, including failed and expired
attempts. Pending fees from earlier days still count toward the balance check.
Restart within a day never resets reservations. Pre-window journals lack signing
timestamps, so their legacy reservations conservatively count against the day of
the first upgrade, then reset at the next midnight. No history is deleted.

Create `SolanaTxService({ chain, rpc, signer, signers?, journal })` and call
`submit({ id, instructions, lookupTables? })`. An operation id permanently binds
its instruction bytes and account identities. `resume(id)` performs one bounded
reconciliation/send step; the caller schedules subsequent steps. `journal.get(id)`
returns the last durable state. Simulated compute units receive the configured
integer margin. Recent writable-account priority quotes are capped by the
configured per-unit, per-transaction and daily fee allowances. The native
fee quote includes the actual message's required signatures. ALT contents pass
through unchanged to the shared adapter.

The first signed bytes, signature and last valid block height are persisted
before send, initially reserving the full remaining per-message allowance. The
exact signed message's fee quote reduces that reservation atomically before
broadcast. A pricing/balance RPC failure retains the signature and its allowance
for recovery. A pending operation rebroadcasts those exact bytes. Rebuilding
requires finalized block height beyond every attempted lifetime, absent
historical signature statuses and finalized transactions, and retained history
from each attempt's creation slot. An RPC error or pruned ledger cannot establish
absence. Finalized success stores its decoded receipt. Finalized failure has
`outcome: 'failed'`, and never supplies a successful receipt. `journal.pending()`
uses a status index and includes only pending/confirmed operations.
`journal.list({ outcome: 'failed' })` queries terminal failures. Consumers persist
and deduplicate failures in their own durable state before clearing their pending
work; they decide whether to submit a new operation. Daily totals and unresolved
fees update atomically with operation state. Full integrity checks run at open
and after another SQLite connection writes, rather than on every build.

`resume(id, { rebuild: false })` performs those same checks but permanently retires
an absent operation as `status: 'expired', outcome: 'expired'`. This is distinct
from a finalized transaction. A stale publisher packet may be replaced under a
new operation id at the same observation sequence only after this proven absence
or finalized failure. An explicitly retired id can never be resurrected.

`ProgramEventScanner({ rpc, chain, journal, programAddress, consumer,
initialCursor?, startSlot?, pageSize? })` polls finalized history. A new consumer
must supply a known cursor or the verified deployment slot; resuming consumers
use the durable cursor. RPC retention must include that anchor. Pages are
discovered back to the anchor before delivering transactions oldest first.
Discovery spools to a temporary SQLite file; memory holds one RPC page (at most
1,000 rows) plus SQLite's page cache, rather than all history since the cursor.
`scan(process)` awaits each processor, then durably advances `{ signature, slot }`.
The processor receives a finalized receipt and filtered events with stable
`signature:eventIndex` ids. It must durably deduplicate those ids with its side
effects. A crash after a side effect but before the cursor commit deliberately
redelivers; a missing transaction or cursor stops progress.

`roleFeeBudgets`, `assessSolRunway` and `readSolRunway` use integer lamports and
explicit role rates/reserves. They only report runway; they never transfer funds.

Shared service helpers exported here:
- `parseFeeBudget(env: unknown): SolanaFeeBudget` accepts exactly the six budget
  fields as canonical unsigned decimal strings, with no defaults.
- `assertPrivatePath(path: string, { dir }: { dir: boolean }): void` checks the
  requested file/directory type, ownership, symlinks and group/other mode bits.
- `exclusiveProcessLock(path: string): () => void` owns a private SQLite lock
  until its idempotent release callback or process death. A live or foreign-host
  owner is never evicted. Keep the database on release. This accepts the existing
  local-integration SQLite lock schema; text pidfiles need caller-side migration.
- `pda(programAddress: Address, ...seeds: (string | ReadonlyUint8Array)[]): Promise<Address>`,
  `bytesHex(bytes: ReadonlyUint8Array): \`0x${string}\`` and
  `now(rpc: SolanaRpc): Promise<bigint>` share PDA derivation, lowercase hex, and
  finalized chain time in Unix seconds (`SOLANA_CLOCK_UNAVAILABLE` on missing time).

`npm test` uses the real CP09 private-validator deployment, the single reusable
`test/fault-proxy.ts`, and W2's publisher fixture callback. It kills a real sender
after the validator accepts its wire, drops another send until genuine blockhash
expiry, verifies non-idempotent deposits apply once, and exercises scanner paging,
cursor restart and duplicate delivery. The proxy injects transport failures;
successful RPC payloads and all execution results come from the validator. The
fixture keys travel through stdin and temporary private directories are removed.
