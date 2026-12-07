import { PublicError, publicErrorMessage } from "@/lib/public-error";
import { PrivyClient } from "@privy-io/node";
import { solanaPolicyMatches, type SignerMode } from "./policy";
import { address as solanaAddress } from "@solana/kit";
import type { SolanaManifest } from "@eros/solana-clients/manifest";
import { isSameOriginRequest } from "@/lib/request-origin";
import { readRpcBody, RpcBodyError } from "@/lib/rpc-proxy";

export async function jsonBody(request: Request, timeoutMs = 5000) {
  if (!isSameOriginRequest(request)) throw new PublicError("Invalid request origin.");
  try {
    const body = await readRpcBody(request, { maxBytes: 12000, timeoutMs });
    if (!body || typeof body !== "object" || Array.isArray(body)) throw new PublicError("Invalid request body.");
    return body as Record<string, unknown>;
  }
  catch (error) {
    if (error instanceof RpcBodyError) throw new PublicError(error.message);
    throw new PublicError("Invalid request body.");
  }
}
export function apiError(error: unknown) {
  // Never send SDK errors, request headers, or server credentials to the browser.
  const safe = publicErrorMessage(error);
  return Response.json({ error: safe }, { status: 400 });
}

function solanaSignerConfig(mode: SignerMode) {
  const role = mode.toUpperCase();
  return { signer: process.env[`PRIVY_SOLANA_${role}_SIGNER_ID`], policy: process.env[`PRIVY_SOLANA_POLICY_${role}_ID`],
    key: process.env[`PRIVY_SOLANA_${role}_AUTHORIZATION_PRIVATE_KEY`] };
}
export function configuredSolana(mode: SignerMode): boolean {
  const selected = solanaSignerConfig(mode);
  if (!process.env.PRIVY_SOLANA_APP_ID || !process.env.PRIVY_SOLANA_APP_SECRET || !selected.key || !selected.signer || !selected.policy) return false;
  const all = [solanaSignerConfig("trade"), solanaSignerConfig("protect")];
  return (["key", "signer", "policy"] as const).every(field => {
    const values = all.flatMap(config => config[field] ? [config[field]] : []);
    return new Set(values).size === values.length;
  });
}
let solanaInstance: PrivyClient | undefined;
export function solanaPrivy() {
  if (!process.env.PRIVY_SOLANA_APP_ID || !process.env.PRIVY_SOLANA_APP_SECRET) throw new PublicError("Solana server signing is not configured.");
  return solanaInstance ??= new PrivyClient({ appId: process.env.PRIVY_SOLANA_APP_ID, appSecret: process.env.PRIVY_SOLANA_APP_SECRET,
    requestExpiry: { defaultMs: 60000 } });
}
export async function ownedSolanaWallet(userId: string, key: string) {
  try { solanaAddress(key); } catch { throw new PublicError("Invalid Solana wallet address."); }
  const user = await solanaPrivy().users()._get(userId);
  const account = user.linked_accounts.find(a => a.type === "wallet" && a.chain_type === "solana" && a.address === key &&
    ["privy", "privy-v2"].includes(a.wallet_client_type ?? "") && "id" in a && a.id);
  if (!account || !("id" in account) || !account.id) throw new PublicError("The selected Solana embedded wallet does not belong to this user.");
  const wallet = await solanaPrivy().wallets().get(account.id);
  if (wallet.address !== key || wallet.chain_type !== "solana" || wallet.archived_at) throw new PublicError("Solana wallet unavailable.");
  return wallet;
}
export async function signingSolanaWallet(userId: string, key: string, mode: SignerMode, manifest: SolanaManifest, maxPriorityFeeMicroLamports: string) {
  if (!configuredSolana(mode)) throw new PublicError("Solana signing credentials are missing or shared across roles.");
  const config = solanaSignerConfig(mode);
  const [wallet, policy] = await Promise.all([ownedSolanaWallet(userId, key), solanaPrivy().policies().get(config.policy!)]);
  if (!solanaPolicyMatches(policy, mode, manifest, maxPriorityFeeMicroLamports)) throw new PublicError("Solana signer policy does not match the required restrictions.");
  if (!wallet.additional_signers.some(s => s.signer_id === config.signer && s.override_policy_ids?.length === 1 && s.override_policy_ids[0] === config.policy)) {
    throw new PublicError("Solana permission was revoked or has not been granted.");
  }
  return { wallet, config };
}
