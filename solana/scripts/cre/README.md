# CP07 CRE local simulation

From `solana/`, with the pinned toolchain on PATH:

```sh
anchor build
bash scripts/cre/build-forwarder.sh
bash scripts/cre/simulate.sh
```

`build-forwarder.sh` builds Chainlink's official mock forwarder from pinned source and a locked dependency graph. `simulate.sh` exports a listed, halted market from the tested programs, starts a disposable Agave local validator on `127.0.0.1:18999`, typechecks the workflow, and invokes the real CRE CLI with Solana Write and `--broadcast`. It checks the resulting resolution account against the expected proposal. The CLI requires an EVM identity during initialization, so the script generates a disposable one; the workflow sends no EVM transaction. The temporary Solana signing key and validator are removed on exit; generated fixtures stay under the ignored `solana/target/` directory.

The workflow is a local delivery fixture: it supplies a deterministic report for the exported market. It is not the CP10 production feed-observation workflow. The receiver checks the report's market, spec hash, selector, outcome and observation window on-chain. The signed account hash binds the receiver through its program-specific forwarder authority PDA, which the receiver independently verifies.

The local check passed on 2026-11-30 with CRE CLI v1.36.0 and Agave 4.1.2, after the owner refreshed the CRE login. The real CLI compiled and broadcast the report, and the resulting resolution account matched the expected proposal byte for byte. Default simulation limits stayed enabled. The 114-byte application payload produces a 259-byte raw report, within the 265-byte Solana limit. The earlier 146-byte payload exceeded that limit; removing the redundant receiver key preserves its binding through the signed account hash. The LiteSVM journeys also reject redirection to another receiver and replay. These official-mock runs do not prove a production DON signature.

Upstream source: [Chainlink Solana revision a4c4e8a](https://github.com/smartcontractkit/chainlink-solana/tree/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs).
