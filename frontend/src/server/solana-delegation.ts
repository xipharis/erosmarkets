// CP12 task 8: the Solana build's /api/trade, /api/permissions and /api/protection, wired to the CP10 automation
// (`SolanaAutomation`: Privy-signed delegated orders through the durable Solana transaction service). Responses keep
// the EVM routes' shapes: `configured: false` when the service is not set up, `{ error, delivery }` on a failed
// trade, the same permission and rule lists. The route files call these only when NEXT_PUBLIC_CHAIN=solana (the
// branch is removed from the EVM build).
import { PublicError } from "@/lib/public-error";
import { rateLimit } from "./store";
import { apiError, configuredSolana, jsonBody, ownedSolanaWallet, solanaPrivy } from "./privy";
import { solanaPolicyMatches, type SignerMode } from "./policy";
import { SolanaAutomation, solanaRequestState } from "./solana-automation";

let opened: Promise<SolanaAutomation> | undefined;
/** The automation service, or undefined when SOLANA_AUTOMATION_CONFIG is not set. A failed open is retried later. */
export async function solanaAutomation(): Promise<SolanaAutomation | undefined> {
  if (!process.env.SOLANA_AUTOMATION_CONFIG) return undefined;
  opened ??= SolanaAutomation.open().catch((error) => { opened = undefined; throw error; });
  return opened;
}
/** For tests: use this service instance. */
export function setSolanaAutomation(service: SolanaAutomation | undefined) { opened = service ? Promise.resolve(service) : undefined; }

/** The access token of the Solana build's Privy app (NEXT_PUBLIC_PRIVY_APP_ID, the same app as PRIVY_SOLANA_APP_ID). */
export async function authenticateSolana(request: Request) {
  const token = request.headers.get("authorization")?.match(/^Bearer (.+)$/)?.[1];
  if (!token) throw new PublicError("Log in again to continue.");
  if (process.env.NEXT_PUBLIC_PRIVY_APP_ID !== process.env.PRIVY_SOLANA_APP_ID) throw new PublicError("Solana server signing is not configured.");
  const claims = await solanaPrivy().utils().auth().verifyAccessToken(token);
  rateLimit(claims.user_id);
  return claims.user_id;
}

const modes = ["trade", "protect"] as const;
const ready = (service: SolanaAutomation | undefined, mode: SignerMode) => !!service && configuredSolana(mode);
const delivery = (error: unknown) => (error as { delivery?: string })?.delivery;

/** POST /api/trade: `{ chain: "solana", … }` sends a delegated order; `{ reconcile: id }` recovers a request. */
export async function solanaTradePOST(request: Request) {
  try {
    const service = await solanaAutomation();
    if (!ready(service, "trade")) return Response.json({ error: "Background trading is not configured.", delivery: "rejected" }, { status: 503 });
    const user = await authenticateSolana(request), body = await jsonBody(request);
    let record;
    if (typeof body.reconcile === "string") {
      if (service!.requestUser(body.reconcile) !== user) throw new PublicError("Unknown request.");
      record = await service!.reconcile(body.reconcile);
    } else record = await service!.trade(user, body, "trade");
    return Response.json({ ...record, ...solanaRequestState(record) });
  } catch (error) {
    // A request that reached the transaction journal may be on chain: the client must reconcile, not resend.
    const pending = delivery(error) === "pending";
    const requestId = pending ? (error as { requestId?: string }).requestId : undefined;
    return Response.json({ ...(await apiError(error).json()), delivery: pending ? "pending" : "rejected", ...(requestId && { requestId }) }, { status: pending ? 409 : 400 });
  }
}

/** GET /api/permissions?wallet=…: which delegated signers this wallet has granted (Privy additional signers). */
export async function solanaPermissionsGET(request: Request) {
  const service = await solanaAutomation().catch(() => undefined);
  if (!modes.some((m) => ready(service, m))) return Response.json({ configured: false, modes: [] });
  try {
    const user = await authenticateSolana(request), key = new URL(request.url).searchParams.get("wallet") ?? "";
    const wallet = await ownedSolanaWallet(user, key);
    const permissions = await Promise.all(modes.filter((m) => ready(service, m)).map(async (mode) => {
      const role = mode.toUpperCase(), signer = process.env[`PRIVY_SOLANA_${role}_SIGNER_ID`]!, policyId = process.env[`PRIVY_SOLANA_POLICY_${role}_ID`]!;
      const policy = await solanaPrivy().policies().get(policyId);
      if (!solanaPolicyMatches(policy, mode, service!.manifest, service!.maxPriorityFee(mode))) throw new PublicError("Solana signer policy does not match the required restrictions.");
      const granted = wallet.additional_signers.some((s) => s.signer_id === signer && s.override_policy_ids?.length === 1 && s.override_policy_ids[0] === policyId);
      return { mode, signer, policy: policyId, granted, engines: service!.manifest.markets.map((m) => m.engine) };
    }));
    return Response.json({ configured: true, modes: permissions, workerOnline: service!.workerOnline() }, { headers: { "cache-control": "no-store" } });
  } catch (error) { return apiError(error); }
}

/** GET /api/protection?wallet=…: this user's rules for the wallet. */
export async function solanaProtectionGET(request: Request) {
  const service = await solanaAutomation().catch(() => undefined);
  if (!ready(service, "protect")) return Response.json({ configured: false, rules: [], journal: [], workerOnline: false });
  try {
    const user = await authenticateSolana(request), key = new URL(request.url).searchParams.get("wallet") ?? "";
    await ownedSolanaWallet(user, key);
    return Response.json({ configured: true, ...service!.rules(user, key), workerOnline: service!.workerOnline(), claimDelivery: service!.claimDelivery() },
      { headers: { "cache-control": "no-store" } });
  } catch (error) { return apiError(error); }
}

/** POST /api/protection: `{ action: "create", wallet, engine, rule }` or `{ action: "cancel", id }`. */
export async function solanaProtectionPOST(request: Request) {
  const service = await solanaAutomation().catch(() => undefined);
  if (!ready(service, "protect")) return Response.json({ error: "Background protection is not configured." }, { status: 503 });
  try {
    const user = await authenticateSolana(request), body = await jsonBody(request);
    if (body.action === "cancel" && typeof body.id === "string") { service!.cancelRule(user, body.id); return Response.json({ ok: true }); }
    if (body.action !== "create" || typeof body.wallet !== "string" || typeof body.engine !== "string") throw new PublicError("Invalid protection request.");
    return Response.json({ id: await service!.addRule(user, body.wallet, body.engine, body.rule) });
  } catch (error) { return apiError(error); }
}
