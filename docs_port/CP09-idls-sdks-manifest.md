# CP09: IDLs, SDKs and the Solana deployment manifest

## Goal
Give every off-chain consumer typed Solana clients and one verified deployment manifest. They should replace ABIs, viem contract bindings and EIP-712 helpers without changing what the consumers do.

## Prerequisites
CP05 and CP07 done. CP08 is optional here; add its IDL when it lands.

## Inputs
- Anchor IDLs from `solana/target/idl/*.json`
- `oracle/packages/oracle-sdk/src/*` (abi, bond, browser, claim, deployments, eip712, indexer, models, trading-manifest, trading), `oracle/packages/feedspec`, `oracle/packages/oracle-cli`
- `packages/risk-sdk/src/*` (accounting, settlement)
- `frontend/src/abi/*`, `frontend/scripts/gen-abis.mjs`, `scripts/export-risk-abis.py`, `oracle/abi/*`
- `frontend/src/config/public-manifest.json`, `frontend/src/config/deployment.ts`, `frontend/src/lib/deployment-check.ts`

## Tasks
1. **Client generation.** Generate TS clients from the IDLs with Codama (`solana/clients/{engine,oracle,venue,native}`). Commit both the generated code and the IDL hashes, and add a CI check that regenerating gives the same result.
2. **Chain adapter interface.** Create a shared `@eros/chain` package with one interface: `reads`, `buildTx`, `send`, `confirm` and `subscribeEvents`. It has two implementations:
   - `evm`, which wraps today's viem code without changing behaviour;
   - `solana`, which uses `@solana/kit` and the generated clients.
   The frontend and services move to this interface in CP10 and CP12.
3. **SDK ports.**
   - Port `oracle-sdk` (claim rendering, bond math, feedspec, trading manifest, indexer queries) so it is chain-agnostic, with signing helpers for ed25519 digests that match CP07's vectors.
   - Port `risk-sdk` accounting and settlement on top of the CP02 preview-math package.
   - `feedspec` and `oracle-cli` gain Solana commands.
4. **Manifest v2.** A schema (`solana/manifest.schema.json`) with: `chain: "solana"`, `cluster`, `genesisHash`, program ids with their verifiable-build hashes and upgrade authorities, the PDAs of `Global`, registry, vaults and markets, the mints with their decimals, the ALT addresses, `deploySlot`, and `verifiedAt` `{slot, blockhash}`. Write a generator script that derives everything from chain state (never typed in by hand). Port `deployment-check.ts` so it checks on-chain program hashes, account owners and discriminators against the manifest.
5. **Error mapping.** Turn Anchor error codes into the same user-facing messages `frontend/src/lib/transaction-errors.ts` produces today.

## Deliverables
Generated clients, the `@eros/chain` package (evm + solana), ported SDKs, the manifest schema, generator and verifier, and the error map.

## Workflow tests
- **Manifest round-trip on a local validator.** Deploy the programs → create a market → generate the manifest → the verifier passes. Then tamper with one program id, one PDA and one mint decimals value. The verifier must reject each tampered manifest with a precise message.
- **SDK trade journey through the adapter.** Using only `@eros/chain` (solana) on a local validator: deposit → place → read the order back → cancel → withdraw. Run the same journey through `@eros/chain` (evm) against anvil, to prove the interface fits both chains.
- **Signing parity.** Digests from the SDK's ed25519 helpers equal CP07's vectors, and the program accepts their signatures in a live transaction.
- **Codegen drift.** CI regenerates the clients and fails on any diff.

## Exit criteria
- Package tests → 0 for `@eros/chain`, the oracle SDK and the risk SDK
- The manifest round-trip passes on a local validator
- Standing suite R1–R9 and R12 Journey A pass. The EVM frontend still builds against the unchanged `evm` adapter.

## Don't-break rules
Existing ABI files and `public-manifest.json` (EVM) stay as they are. The Solana manifest is a new file, `frontend/src/config/public-manifest.solana.json`.

## Human inputs needed
None.

## Risks / notes
Keep the adapter interface small. If a consumer needs chain-specific behaviour, add an explicit capability flag rather than leaking chain details everywhere.
