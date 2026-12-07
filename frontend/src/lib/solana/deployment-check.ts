// CP12: the Solana build's `@/lib/deployment-check`. Same exports and fail-closed rules as `lib/deployment-check.ts`:
// - `ensureNetwork`: the RPC's genesis hash must be the manifest's (EVM: chain id).
// - `ensureDeployment(target?)`: the CP09 verifier (`verifySolanaManifest`) re-checks the whole deployment on chain
//   (program bytes against the pinned build hashes, upgrade authorities, PDAs, bindings, lookup tables, verification
//   block); the pins are the reviewed manifest's own, as the EVM app checks contract code hashes against its reviewed
//   manifest. A target outside the deployment is refused. A pass is cached for the same 5 minutes as on EVM.
// - `canonicalRead(slot, read)`: the slot's real blockhash before and after the read must match (a skipped or
//   replaced slot fails with the EVM wording).
import { verifySolanaManifest, type ManifestTrust } from "@eros/solana-clients/manifest";
import { deployment, markets } from "@/config/deployment";
import { solanaManifest } from "@/config/solana";
import { PublicError } from "../public-error";

const TTL_MS = 300_000;
type Anchor = { number: bigint; hash: `0x${string}`; timestamp: bigint };
import { rpc } from "./rpc";
const client = () => rpc;

let network: Promise<void> | undefined;
let verified: { promise: Promise<void>; expiresAt: number } | undefined;

function inDeployment(target: string) {
  const m = solanaManifest();
  return markets.some((x) => x.engine === target) || target === deployment.risk.collateralVault || target === deployment.risk.collateralToken
    || Object.values(m.programs).some((p) => p.address === target);
}

export function deploymentCacheKey(target: string): string {
  if (!inDeployment(target)) throw new PublicError("Contract is not part of a reviewed deployment.");
  const m = solanaManifest();
  return `solana:${m.genesisHash}:${m.verifiedAt?.slot}:${m.verifiedAt?.blockhash}`;
}

export function ensureNetwork(): Promise<void> {
  if (network) return network;
  const check = client().getGenesisHash().send().then((hash) => {
    if (hash !== solanaManifest().genesisHash) throw new PublicError("RPC network does not match this deployment.");
  }).finally(() => { if (network === check) network = undefined; });
  network = check;
  return check;
}

function trustFromManifest(): ManifestTrust {
  const m = solanaManifest() as unknown as { cluster: ManifestTrust["cluster"]; genesisHash: string;
    programs: Record<string, { address: string; buildSha256: string; buildBytes: number; upgradeAuthority: string | null }>;
    addressLookupTables?: readonly (string | { address: string })[] };
  return { cluster: m.cluster, genesisHash: m.genesisHash,
    programs: Object.fromEntries(Object.entries(m.programs).map(([k, p]) => [k, { address: p.address, buildSha256: p.buildSha256,
      buildBytes: p.buildBytes, upgradeAuthority: p.upgradeAuthority }])) as ManifestTrust["programs"],
    altAddresses: (m.addressLookupTables ?? []).map((t) => (typeof t === "string" ? t : t.address)) as unknown as ManifestTrust["altAddresses"] };
}

export async function ensureDeployment(target?: string): Promise<void> {
  if (target !== undefined && !inDeployment(target)) throw new PublicError("Contract is not part of a reviewed deployment.");
  await ensureNetwork();
  if (verified && Date.now() < verified.expiresAt) return verified.promise;
  const entry = { promise: Promise.resolve(), expiresAt: Infinity };
  entry.promise = verifySolanaManifest(solanaManifest(), { rpc: client() as never, trusted: trustFromManifest() })
    .then(() => { entry.expiresAt = Date.now() + TTL_MS; })
    .catch((error) => { if (verified === entry) verified = undefined; throw new PublicError(`Deployment verification failed (${(error as Error).message}).`); });
  verified = entry;
  return entry.promise;
}

async function anchorAt(slot: bigint): Promise<Anchor> {
  const block = await client().getBlock(slot, { commitment: "confirmed", transactionDetails: "none", rewards: false, maxSupportedTransactionVersion: 0 }).send();
  if (!block || block.blockTime === null) throw new PublicError("Read block changed; retry.");
  return { number: slot, hash: block.blockhash as unknown as `0x${string}`, timestamp: BigInt(block.blockTime) };
}

export async function canonicalRead<T>(blockNumber: bigint, read: (anchor: Anchor) => Promise<T>, expectedHash?: string): Promise<T> {
  const anchor = await anchorAt(blockNumber);
  if (expectedHash !== undefined && anchor.hash !== expectedHash) throw new PublicError("Read block changed; retry.");
  const result = await read(anchor);
  if ((await anchorAt(blockNumber)).hash !== anchor.hash) throw new PublicError("Read block changed; retry.");
  return result;
}
