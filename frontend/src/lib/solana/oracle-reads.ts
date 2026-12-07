// CP12 resolution reads on Solana: the EVM `readOracleSnapshot` shape (MarketRegistry getQuestion / getRules /
// getMarketCore, ResolutionOracle getResolution / evidenceURIOf / bondFor / livenessFor / renderClaim) from the
// eros-oracle accounts. bondFor, livenessFor and renderClaim are SDK functions over account state (MAPPING.md;
// `@eros/solana-clients/oracle-views`, vector-tested). Every account is read at one slot: the accounts that depend on
// others (trust set, globals, watchdog) are discovered first, then everything is read again in one batch and the
// dependencies are re-checked against that batch.
import { address, getAddressEncoder, getProgramDerivedAddress, getU32Encoder, type Address } from "@solana/kit";
import * as oracle from "@eros/solana-clients/oracle";
import * as venue from "@eros/solana-clients/venue";
import { decodeMarketListingText } from "@eros/solana-clients/layouts";
import { bondFor, claimFor, isWatchdogFresh, livenessFor } from "@eros/solana-clients/oracle-views";
import { PublicError } from "@/lib/public-error";
import { solanaManifest } from "@/config/solana";
import type { SolanaAccount, SolanaPinnedRead } from "./pinned-read";

type Read = (keys: Address[]) => Promise<SolanaPinnedRead<(SolanaAccount | null)[]>>;
const hexOf = (b: ArrayLike<number>) => `0x${Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("")}` as `0x${string}`;
const bytesOf = (hex: string) => Uint8Array.from((hex.replace(/^0x/, "").match(/../g) ?? []).map((h) => parseInt(h, 16)));
const u32le = (n: number) => getU32Encoder().encode(n);

function owned(a: SolanaAccount | null | undefined, program: Address, what: string): Uint8Array {
  if (!a || a.owner !== program) throw new PublicError(`The ${what} account is missing or not owned by its program.`);
  return a.data;
}

export async function readSolanaOracleSnapshot(id: `0x${string}`, engine: string | undefined, read: Read) {
  const m = solanaManifest();
  const market = m.markets.find((x) => x.marketId.replace(/^0x/, "").toLowerCase() === id.replace(/^0x/, "").toLowerCase());
  if (!market) throw new PublicError("This market is not in the verified deployment.");
  if (engine && market.engine !== engine) throw new PublicError("Oracle record does not match the verified engine.");
  const program = address(m.programs.oracle.address), venueProgram = address(m.programs.venue.address);
  const marketId = bytesOf(market.marketId);
  if (marketId.length !== 32) throw new PublicError("Invalid market id.");
  const pda = (seeds: (string | ArrayLike<number>)[]) => getProgramDerivedAddress({ programAddress: program, seeds: seeds.map((x) => (typeof x === "string" ? x : Uint8Array.from(x))) }).then(([k]) => k);
  const [config] = await oracle.findConfigPda({ programAddress: program });
  const [core] = await oracle.findCorePda({ marketId }, { programAddress: program });
  const [resolution] = await oracle.findResolutionPda({ marketId }, { programAddress: program });
  const [text] = await oracle.findTextPda({ marketId }, { programAddress: program });
  const [venueConfig] = await venue.findVenuePda({ programAddress: venueProgram });
  if (core !== market.marketCore || resolution !== market.resolution) throw new PublicError("Oracle accounts do not match the verified deployment.");
  const fixed = [config, core, resolution, text, venueConfig];

  // Discover the dependent accounts, then read everything at one slot and check the dependencies still hold there.
  let keys = { trustSet: undefined as Address | undefined, globals: undefined as Address | undefined, watchdog: undefined as Address | undefined };
  for (let attempt = 0; attempt < 4; attempt++) {
    const extra = [keys.trustSet, keys.globals, keys.watchdog].filter((k): k is Address => !!k);
    const r = await read([...fixed, ...extra]);
    const [cfgA, coreA, resA, textA, venueA] = r.value;
    const res = oracle.getResolutionDecoder().decode(owned(resA, program, "resolution"));
    const trustSet = await pda(["trust_set", u32le(res.trustSetId)]);
    const globals = await pda(["globals", u32le(res.globalsVersion)]);
    const at = (k: Address | undefined) => (k ? r.value[fixed.length + extra.indexOf(k)] : undefined);
    const trustA = keys.trustSet === trustSet ? at(trustSet) : undefined;
    const ts = trustA && res.trustSetId !== 0 ? oracle.getTrustSetDecoder().decode(owned(trustA, program, "trust set")) : undefined;
    const watchdog = ts ? await pda(["watchdog", getAddressEncoder().encode(ts.cfg.watchdog)]) : undefined;
    const consistent = keys.trustSet === trustSet && keys.globals === globals && keys.watchdog === watchdog;
    keys = { trustSet, globals, watchdog };
    if (!consistent) continue; // a dependency was new or changed: read again with the current keys at one slot

    const cfg = oracle.getOracleConfigDecoder().decode(owned(cfgA, program, "oracle config"));
    const c = oracle.getMarketCoreDecoder().decode(owned(coreA, program, "market core"));
    if (c.engine !== market.engine) throw new PublicError("Oracle record does not match the verified engine.");
    const listing = decodeMarketListingText(owned(textA, program, "market text"));
    const vc = venue.getVenueConfigDecoder().decode(owned(venueA, venueProgram, "venue config"));
    const g = res.trustSetId !== 0 ? oracle.getGlobalsAccountDecoder().decode(owned(at(globals), program, "globals")) : undefined;
    const wd = watchdog ? oracle.getWatchdogDecoder().decode(owned(at(watchdog), program, "watchdog")) : undefined;
    const now = r.timestamp;
    const fresh = !!ts && !!wd && !!g && isWatchdogFresh(now, wd.lastHeartbeat, g.globals.heartbeatMaxAgeSecs, ts.watchdogRevoked);
    const bond = bondFor(res, c.uma, vc.minimumBond);
    const liveness = livenessFor(res, c.uma, fresh); // a proposal with no path throws, as EVM livenessFor reverts
    const claim = claimFor(res, listing.raw, c.tau, cfg.creChainSelector, program);
    return {
      id, block: r.slot, now,
      oracle: { marketRegistry: config, resolutionOracle: program, engine: market.engine },
      question: listing.question, rules: listing.rules,
      core: { ...c, engine: c.engine as string, voidSecs: BigInt(c.voidSecs) },
      resolution: { ...res, assertionId: hexOf(res.assertionId), assertionVenue: venueProgram as string },
      evidenceURI: new TextDecoder().decode(Uint8Array.from(res.evidenceUri)),
      bond, liveness, claim: hexOf(claim),
      // The bond's unit: only the verified collateral mint has known decimals here; any other mint shows no amount.
      bondMint: c.uma.bondCurrency === m.mints.collateral.address ? { decimals: m.mints.collateral.decimals } : undefined,
      // The raw accounts the resolution actions are built from (lib/solana/oracle-actions.ts), from this same read.
      solana: { marketId, program, venueProgram, config: cfg, configAddress: config, core: c, coreAddress: core, resolution: res,
        resolutionAddress: resolution, textAddress: text, trustSet: ts, trustSetAddress: trustSet, watchdogAddress: watchdog,
        globalsAddress: globals, venueConfigAddress: venueConfig, market },
    };
  }
  throw new PublicError("The oracle accounts kept changing during the read. Refresh and retry.");
}
