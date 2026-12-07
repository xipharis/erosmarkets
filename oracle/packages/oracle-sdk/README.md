# @eros-oracle/oracle-sdk

Shared oracle types and helpers (bond math, claim rendering, model ids, signed-payload digests) and the Solana
oracle client, `@eros-oracle/oracle-sdk/solana`:

- `createSolanaOracleClient(chain, manifest)` uses `@eros/chain/solana` for configuration
  and resolution reads, checks the manifest's genesis identity, and uses the generated
  account decoders. Verify the deployment with `verifySolanaManifest` and independent
  build pins before using a candidate manifest.
- `panelResultDigest`, `reviewedProposalDigest`, and `observationDigest` encode the
  generated payload types and apply SD-08's SHA-256 domain. Signing takes a Kit
  `MessagePartialSigner` and never handles private keys itself.
- `panelResultInstructions` and `reviewedProposalInstructions` validate the nonempty
  evidence URI and its keccak256 hash, then pair the Ed25519 precompile with the
  generated program instruction. Keep that pair adjacent. Pass the actual market ALT
  to `chain.buildTx({ instructions, lookupTables })` when needed; the adapter checks
  the final signed 1,232-byte limit. The existing six-signature and 256-byte URI
  limits remain unchanged.
- `renderSolanaClaim` uses the CRE chain selector and base58 oracle address (SD-26).
  Bond math and feedspec evaluation are shared. `specHash` remains keccak256 over
  the ABI-style tuple encoding of 32-byte words (SD-25).

Commands from the repository root:

```sh
bun run --cwd oracle/packages/oracle-sdk typecheck
bun test oracle/packages/oracle-sdk
bun oracle/packages/feedspec/src/cli.ts solana-hash --input feed.json
bun oracle/packages/oracle-cli/src/cli.ts solana-claim --input claim.json
bun oracle/packages/oracle-cli/src/cli.ts solana-sign --input digest-payload.json --keypair keypair.json
bun oracle/packages/oracle-cli/src/cli.ts solana-read --input manifest.json --rpc "$RPC_URL"
```

The signing input contains `purpose` (`panel`, `reviewed`, or `observation`),
`programAddress`, `clusterTag` (32 bytes as hex without `0x`), and `payload` (the
canonical generated Borsh bytes, also hex). The output contains only public
signing data and a precompile instruction. `solana-read --market-id <hex>` reads
that manifest market's resolution; without it, the command reads OracleConfig.
