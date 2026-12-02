# Solana policy review

`eros-solana-trade.json` and `eros-solana-protect.json` are generated from the checked-in CP09 localnet manifest and canonical engine IDL. They are review artifacts, not uploaded policies or evidence that Privy enforced them. Regenerate for the independently verified target deployment before provisioning a real app.

From `frontend/`:

```sh
npm run privy:policies -- --solana src/config/public-manifest.solana.json ../services/automation/solana.example.json
```

The active definitions allow `signTransaction` for `place_order`, `cancel` and `cancel_all`, with the engine program and named market account constrained together. Protection additionally requires reduce-only IOC orders. They also include the two owner-approved Compute Budget instructions below. No transfer, key export, message signing, other engine instruction or other Compute Budget instruction is allowed. The signer exposes only transaction signing; W1 persists and broadcasts the signed bytes.

During CP10, the owner explicitly approved `SetComputeUnitLimit` up to the existing 1,400,000-CU protocol limit and `SetComputeUnitPrice` up to each role's explicit `maxPriorityFeeMicroLamports` (SD-40). Both active policies require the exact Compute Budget program and instruction discriminator, with the decoded amount bounded. Generation requires an automation configuration; runtime matching uses that same role's configured cap and rejects widened or different policies. The example contains zero priority fee and zero spend budgets. No spending allowance or default cap is inferred.

The native instruction IDL uses the installed canonical Compute Budget client's one-byte discriminators and field layouts. Privy's handling of those native one-byte IDLs must be verified against a real Solana-enabled app; current public examples cover Anchor programs. Do not replace a rejected narrow rule with an unrestricted Compute Budget program allowance.

Privy's [policy evaluation rules](https://docs.privy.io/controls/policies/overview) apply per requested RPC method and require every Solana instruction to be allowed. Its [IDL conditions](https://docs.privy.io/controls/policies/example-policies/solana-idls) support instruction, argument and named-account constraints. Those fields are newer than the pinned Node SDK's policy types; the generator uses the documented JSON shape without upgrading the SDK. The [ALT limitation](https://docs.privy.io/controls/policies/example-policies/solana#known-limitations) prevents checking market addresses loaded from lookup tables, so delegated automation uses static keys and retains the existing packet-size rejection.

The live enforcement workflow remains unverified: with a real delegated Solana app, prove that a reduce-only IOC succeeds and that a transfer, another program, another market, a non-reduce-only order, an excessive compute limit/price and another Compute Budget instruction are rejected by Privy. Local structural checks and transport doubles do not satisfy that workflow.
