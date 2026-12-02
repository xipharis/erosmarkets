import { z } from 'zod';
import { address } from '@solana/kit';

const key = z.string().regex(/^[1-9A-HJ-NP-Za-km-z]{32,44}$/).refine(value => {
  try { address(value); return true; } catch { return false; }
});
const hash = z.string().regex(/^[0-9a-f]{64}$/);
// JSON preserves every u64 slot/amount as a decimal string.
const uint64 = z.string().regex(/^(0|[1-9][0-9]*)$/).refine(value => BigInt(value) <= 0xffff_ffff_ffff_ffffn);
const uint32 = z.number().int().min(0).max(0xffff_ffff);
const mint = z.strictObject({ address: key, decimals: z.number().int().min(0).max(255), mintAuthority: key.nullable(), freezeAuthority: key.nullable() });
const program = z.strictObject({
  address: key, programData: key, buildSha256: hash, buildBytes: z.number().int().positive().max(Number.MAX_SAFE_INTEGER),
  upgradeAuthority: key.nullable(), deploySlot: uint64,
});
const outcome = z.strictObject({
  vault: key, escrow: key, yes: mint, no: mint,
});

/** One canonical runtime schema for the generator, SDK and frontend verifier. */
export const solanaManifestSchema = z.strictObject({
  manifestVersion: z.literal(2),
  chain: z.literal('solana'),
  cluster: z.enum(['localnet', 'devnet']),
  genesisHash: key,
  programs: z.strictObject({ engine: program, oracle: program, venue: program, native: program }),
  pdas: z.strictObject({
    global: key, registry: key, registrySigner: key, resolutionSigner: key,
    collateralVault: key, collateralVaultToken: key, treasury: key, treasuryToken: key,
    venue: key, venueEscrow: key, nativeConfig: key.nullable(),
  }),
  configuration: z.strictObject({
    governance: key, oracleGovernance: key, guardian: key, lister: key, factory: key, treasury: key, backstopAllocator: key,
    clusterTag: hash, creChainSelector: uint64, pricingProfile: z.number().int().min(0).max(255),
    globalsVersion: uint32, activeTrustSetId: uint32, simMode: z.boolean(),
    venue: z.strictObject({ arbiter: key, minimumBond: uint64, burnedBondBps: z.number().int().min(0).max(10_000) }),
    native: z.strictObject({ governance: key }).nullable(),
  }),
  mints: z.strictObject({ collateral: mint }),
  markets: z.array(z.strictObject({
    marketId: hash, marketCore: key, resolution: key, engine: key, engineProgram: key,
    kind: z.literal('perpetual'), listingHash: hash, sourceId: hash, rulesHash: hash, specHash: hash, gateHash: hash,
    scheduledT: uint64, globalsVersion: uint32, trustSetId: uint32,
    book: key, traders: key, observations: key, reserve: key,
    outcomes: outcome.nullable(),
  })).min(1),
  addressLookupTables: z.array(z.strictObject({
    address: key, authority: key.nullable(), addresses: z.array(key),
    deactivationSlot: uint64, lastExtendedSlot: uint64,
  })),
  deploySlot: uint64,
  verifiedAt: z.strictObject({ slot: uint64, blockhash: key }),
});

export type SolanaManifest = z.infer<typeof solanaManifestSchema>;
export type ProgramName = keyof SolanaManifest['programs'];

export function parseSolanaManifest(value: unknown): SolanaManifest {
  const parsed = solanaManifestSchema.safeParse(value);
  if (!parsed.success) throw new Error('MANIFEST_SCHEMA_INVALID');
  const manifest = parsed.data;
  if (new Set(manifest.markets.map(m => m.marketId)).size !== manifest.markets.length
    || new Set(manifest.addressLookupTables.map(a => a.address)).size !== manifest.addressLookupTables.length) {
    throw new Error('MANIFEST_DUPLICATE_IDENTITY');
  }
  return manifest;
}
