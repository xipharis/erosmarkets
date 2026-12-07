import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, openSync, closeSync, readFileSync, realpathSync } from "node:fs";
import { isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { DatabaseSync } from "node:sqlite";
import {
  address, createSolanaRpc,
  getBase64EncodedWireTransaction, getBase64Encoder, getTransactionDecoder, getI256Decoder, getU256Decoder,
  getAddressEncoder, type Instruction, type TransactionPartialSigner,
} from "@solana/kit";
import { assertLocalSolanaWrites, createSolanaChain } from "@eros/chain/solana";
import { SolanaTxJournal, SolanaTxService, readSolanaRoleSigner, parseFeeBudget, assertPrivatePath, exclusiveProcessLock, pda,
  type SolanaFeeBudget, type TxRecord } from "@eros/solana-tx";
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust, type SolanaManifest } from "@eros/solana-clients/manifest";
import * as engine from "@eros/solana-clients/engine";
import { getBookOrderDecoder, getBookMaxFillsDecoder } from "@eros/solana-clients/layouts";
import { SolanaMarketChain } from "../../../oracle/services/market-ops/src/solana-chain";
import { PublicError, publicErrorMessage } from "@/lib/public-error";
import { protectionDecision, validateRule, type ProtectionRule } from "@/lib/protection";
import { ownedSolanaWallet, signingSolanaWallet, solanaPrivy, configuredSolana } from "./privy";
import type { SignerMode } from "./policy";

type Place = { kind: number; isBuy: boolean; reduceOnly: boolean; tick: number; size: string; maxFills: number; expirySlot: string };
type SolanaIntent = { chain: "solana"; wallet: string; engine: string; previewSlot: string; clientNonce: string } &
  ({ action: "placeOrder"; place: Place } | { action: "cancel"; orderId: number } | { action: "cancelAll" });
const u64 = (value: unknown) => typeof value === "string" && /^\d{1,20}$/.test(value) && BigInt(value) < 2n ** 64n;
const integer = (value: unknown, min: number, max: number) => typeof value === "number" && Number.isSafeInteger(value) && value >= min && value <= max;
const digest = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");

export function validateSolanaIntent(input: unknown, manifest: SolanaManifest, mode: SignerMode): SolanaIntent {
  if (mode !== "trade" && mode !== "protect") throw new PublicError("Unknown Solana signing role.");
  const x = input as SolanaIntent;
  if (!x || x.chain !== "solana" || typeof x.wallet !== "string" || !manifest.markets.some(m => m.engine === x.engine)) throw new PublicError("Wallet or market is not allowed.");
  try { address(x.wallet); } catch { throw new PublicError("Invalid Solana wallet."); }
  if (!u64(x.previewSlot) || typeof x.clientNonce !== "string" || !/^[a-zA-Z0-9_-]{16,80}$/.test(x.clientNonce)) throw new PublicError("Invalid preview or request ID.");
  if (x.action === "placeOrder") {
    const p = x.place;
    if (!p || !integer(p.kind, 0, 2) || typeof p.isBuy !== "boolean" || typeof p.reduceOnly !== "boolean" || !integer(p.tick, 1, 999) ||
        !u64(p.size) || BigInt(p.size) === 0n || !integer(p.maxFills, 1, 255) || !u64(p.expirySlot) ||
        Object.keys(p).some(k => !["kind", "isBuy", "reduceOnly", "tick", "size", "maxFills", "expirySlot"].includes(k))) throw new PublicError("Invalid Solana order fields.");
    if (mode === "protect" && (!p.reduceOnly || p.kind !== 1)) throw new PublicError("Protection permits only reduce-only IOC orders.");
  } else if (x.action === "cancel") {
    if (!integer(x.orderId, 1, 0xffffffff)) throw new PublicError("Invalid order ID.");
  } else if (x.action !== "cancelAll") throw new PublicError("This action cannot be delegated.");
  if (Object.keys(x).some(k => !["chain", "wallet", "engine", "previewSlot", "clientNonce", "action", ...(x.action === "placeOrder" ? ["place"] : x.action === "cancel" ? ["orderId"] : [])].includes(k))) throw new PublicError("Unexpected request field.");
  return x;
}
export function solanaRequestState(record: Pick<TxRecord, "status" | "outcome">) {
  return { complete: record.status === "finalized" || record.status === "expired",
    failed: record.status === "expired" || record.status === "finalized" && record.outcome !== "succeeded" };
}
type BudgetJson = { [K in keyof SolanaFeeBudget]: string };
type Config = { chain: "solana"; rpcUrl: string; manifestFile: string; trustFile: string; stateDirectory: string;
  budgets: { trade: BudgetJson; protect: BudgetJson }; claim?: { keypairPath: string; budget: BudgetJson } };
type RequestRow = { id: string; user: string; wallet: string; owner: string; mode: SignerMode; engine: string; intent: string; digest: string; status: string; signature: string | null };
type RuleRow = { id: string; user: string; wallet: string; engine: string; body: string; status: string; request: string | null };

export class SolanaAutomation {
  private constructor(readonly config: Config, readonly manifest: SolanaManifest, readonly store: DatabaseSync,
    private readonly connectMarket = SolanaMarketChain.connect) {}
  static async open(configPath = process.env.SOLANA_AUTOMATION_CONFIG) {
    if (!configPath) throw new Error("SOLANA_AUTOMATION_CONFIG is required.");
    const config = JSON.parse(readFileSync(configPath, "utf8")) as Config;
    if (config.chain !== "solana") throw new Error("An explicit Solana automation configuration is required.");
    parseFeeBudget(config.budgets.trade); parseFeeBudget(config.budgets.protect);
    const manifest = parseSolanaManifest(JSON.parse(readFileSync(config.manifestFile, "utf8")));
    const trusted = JSON.parse(readFileSync(config.trustFile, "utf8")) as ManifestTrust;
    assertLocalSolanaWrites(config.rpcUrl, manifest.genesisHash);
    await verifySolanaManifest(manifest, { rpc: createSolanaRpc(config.rpcUrl), trusted });
    config.stateDirectory = resolve(config.stateDirectory);
    mkdirSync(config.stateDirectory, { recursive: true, mode: 0o700 });
    assertPrivatePath(config.stateDirectory, { dir: true });
    const path = join(config.stateDirectory, "automation.sqlite");
    if (!existsSync(path)) closeSync(openSync(path, "wx", 0o600));
    assertPrivatePath(path, { dir: false });
    const store = new DatabaseSync(path);
    store.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;
      CREATE TABLE IF NOT EXISTS binding(id INTEGER PRIMARY KEY CHECK(id=1),genesis TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS requests(id TEXT PRIMARY KEY,user TEXT NOT NULL,wallet TEXT NOT NULL,owner TEXT NOT NULL,mode TEXT NOT NULL,engine TEXT NOT NULL,intent TEXT NOT NULL,digest TEXT NOT NULL,status TEXT NOT NULL,signature TEXT,created INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS rules(id TEXT PRIMARY KEY,user TEXT NOT NULL,wallet TEXT NOT NULL,engine TEXT NOT NULL,body TEXT NOT NULL,status TEXT NOT NULL,request TEXT,message TEXT,checked INTEGER NOT NULL DEFAULT 0);
      CREATE TABLE IF NOT EXISTS journal(id INTEGER PRIMARY KEY,rule_id TEXT NOT NULL,slot TEXT NOT NULL,message TEXT NOT NULL,signature TEXT);
      CREATE TABLE IF NOT EXISTS service(id TEXT PRIMARY KEY,value INTEGER NOT NULL);`);
    store.prepare("INSERT OR IGNORE INTO binding VALUES(1,?)").run(manifest.genesisHash);
    if ((store.prepare("SELECT genesis FROM binding WHERE id=1").get() as { genesis: string }).genesis !== manifest.genesisHash) { store.close(); throw new Error("Automation database belongs to another chain."); }
    return new SolanaAutomation(config, manifest, store);
  }
  close() { this.store.close(); }
  // CP12 task 8: what the /api routes need besides trade/reconcile/addRule.
  /** The Privy user who made a request, so only its owner can reconcile it. */
  requestUser(id: string): string | undefined {
    return (this.store.prepare("SELECT user FROM requests WHERE id=?").get(id) as { user: string } | undefined)?.user;
  }
  rules(user: string, wallet: string) {
    const rules = this.store.prepare("SELECT id,engine,body,status,message,request,checked FROM rules WHERE user=? AND wallet=? ORDER BY rowid DESC LIMIT 100").all(user, wallet);
    const journal = this.store.prepare("SELECT j.* FROM journal j JOIN rules r ON r.id=j.rule_id WHERE r.user=? AND r.wallet=? ORDER BY j.id DESC LIMIT 100").all(user, wallet);
    return { rules, journal };
  }
  cancelRule(user: string, id: string) {
    this.store.prepare("UPDATE rules SET status='cancelled',message='Cancelled by owner' WHERE id=? AND user=? AND status='active'").run(id, user);
  }
  workerOnline(now = Date.now()) {
    const beat = this.store.prepare("SELECT value FROM service WHERE id='heartbeat'").get() as { value: number } | undefined;
    return !!beat && beat.value > now - 30_000;
  }
  maxPriorityFee(mode: SignerMode) { return this.config.budgets[mode].maxPriorityFeeMicroLamports; }
  claimDelivery() { return !!this.config.claim; }
  private market(key: string) {
    const selected = this.manifest.markets.find(m => m.engine === key);
    if (!selected) throw new PublicError("Market is not in the verified Solana deployment.");
    return selected;
  }
  private async signer(user: string, owner: string, mode: SignerMode): Promise<TransactionPartialSigner> {
    const key = address(owner), expected = await ownedSolanaWallet(user, owner);
    return { address: key, signTransactions: async transactions => {
      const { wallet, config } = await signingSolanaWallet(user, owner, mode, this.manifest, this.config.budgets[mode].maxPriorityFeeMicroLamports);
      if (wallet.id !== expected.id) throw new Error("Solana wallet identity changed.");
      const signed = [];
      for (const transaction of transactions) {
        const reply = await solanaPrivy().wallets().solana().signTransaction(wallet.id, {
          transaction: getBase64EncodedWireTransaction(transaction), authorization_context: { authorization_private_keys: [config.key!] },
        });
        const decoded = getTransactionDecoder().decode(getBase64Encoder().encode(reply.signed_transaction));
        if (!Buffer.from(decoded.messageBytes).equals(Buffer.from(transaction.messageBytes)) || !decoded.signatures[key]) throw new Error("Privy signed a different Solana transaction.");
        signed.push({ [key]: decoded.signatures[key]! });
      }
      return signed;
    } };
  }
  private async session(user: string, owner: string, key: string, mode: SignerMode) {
    const wallet = await ownedSolanaWallet(user, owner), signer = await this.signer(user, owner, mode);
    const path = join(this.config.stateDirectory, `${digest([wallet.id, mode])}.sqlite`);
    if (!existsSync(path) && this.store.prepare("SELECT id FROM requests WHERE wallet=? AND mode=? LIMIT 1").get(wallet.id, mode)) throw new Error("Solana request transaction journal is missing; restore the complete state directory.");
    const journal = new SolanaTxJournal({ path, identity: { genesisHash: this.manifest.genesisHash, role: `automation-${mode}:${wallet.id}`, payer: signer.address }, budget: parseFeeBudget(this.config.budgets[mode]) });
    const rpc = createSolanaRpc(this.config.rpcUrl), chain = createSolanaChain({ rpcUrl: this.config.rpcUrl, signer });
    const tx = new SolanaTxService({ journal, rpc, chain, signer });
    try {
      const market = this.market(key);
      const io = await this.connectMarket({ rpcUrl: this.config.rpcUrl, genesisHash: this.manifest.genesisHash,
        marketId: Uint8Array.from(Buffer.from(market.marketId, "hex")), signer, tx });
      return { wallet, signer, journal, tx, io };
    } catch (error) { journal.close(); throw error; }
  }
  private async head(io: SolanaMarketChain) {
    const slot = await io.rpc.getSlot({ commitment: "finalized" }).send(), time = await io.rpc.getBlockTime(slot).send();
    if (time === null || Math.abs(Date.now() - Number(time) * 1000) > 30000) throw new PublicError("Solana chain head is stale.");
    return { slot, time };
  }
  private saveRequest(record: TxRecord) {
    const state = solanaRequestState(record);
    this.store.exec("BEGIN IMMEDIATE");
    try {
      this.store.prepare("UPDATE requests SET status=?,signature=? WHERE id=?").run(state.complete ? state.failed ? "failed" : "finalized" : record.status, record.signature, record.id);
      const rule = this.store.prepare("SELECT id,engine FROM rules WHERE request=? AND status IN ('sending','uncertain')").get(record.id) as { id: string; engine: string } | undefined;
      if (rule && state.complete) {
        const filled = record.receipt?.events.filter(event => event.programAddress === this.manifest.programs.engine.address && event.name === "Fill" &&
          (event.data as { market: string }).market === rule.engine)
          .reduce((sum, event) => sum + BigInt((event.data as { size: bigint }).size), 0n) ?? 0n;
        const message = state.failed ? `Transaction ${record.outcome}; rule stopped` : `Finalized: ${filled} lots filled; any IOC remainder was cancelled. Rule completed.`;
        this.store.prepare("UPDATE rules SET status=?,message=? WHERE id=?").run(state.failed ? "failed" : "completed", message, rule.id);
        this.store.prepare("INSERT INTO journal(rule_id,slot,message,signature) VALUES(?,?,?,?)").run(rule.id, record.receipt?.block.toString() ?? "", message, record.signature);
      }
      this.store.exec("COMMIT");
    } catch (error) { this.store.exec("ROLLBACK"); throw error; }
    return { id: record.id, signature: record.signature, status: record.status, outcome: record.outcome };
  }
  async trade(user: string, input: unknown, mode: SignerMode = "trade") {
    const intent = validateSolanaIntent(input, this.manifest, mode), session = await this.session(user, intent.wallet, intent.engine, mode);
    const { wallet, signer, journal, tx, io } = session;
    const id = digest(["solana", this.manifest.genesisHash, mode, user, wallet.id, intent.clientNonce]), body = JSON.stringify(intent), hash = digest(intent);
    try {
      const prior = this.store.prepare("SELECT * FROM requests WHERE id=?").get(id) as RequestRow | undefined;
      if (prior && prior.digest !== hash) throw new PublicError("Request ID already used for another order.");
      if (journal.get(id)) return this.saveRequest(await tx.resume(id, { rebuild: false }));
      if (this.store.prepare("SELECT id FROM requests WHERE wallet=? AND status NOT IN ('finalized','failed','rejected') AND id<>?").get(wallet.id, id)) throw new PublicError("A previous Solana wallet request needs reconciliation.");
      await signingSolanaWallet(user, intent.wallet, mode, this.manifest, this.config.budgets[mode].maxPriorityFeeMicroLamports);
      const snapshot = await io.snapshot(), head = await this.head(io), trader = await io.trader(signer.address);
      if (BigInt(intent.previewSlot) > head.slot || head.slot - BigInt(intent.previewSlot) > 150n) throw new PublicError("Market preview is stale. Refresh and try again.");
      const book = snapshot.data.book, common = { ...snapshot.write, owner: signer, book, traderIndex: trader.traderIndex };
      let instruction: Instruction;
      if (intent.action === "placeOrder") {
        const p = intent.place, size = BigInt(p.size), expirySlot = BigInt(p.expirySlot);
        const [{ data: preview }, { data: account }, maximum] = await Promise.all([
          io.chain.reads({ instruction: engine.getViewPreviewOrderInstruction({ ...snapshot.core, trader: trader.id, side: p.isBuy ? 0 : 1, limitTick: p.tick, lots: size, reduceOnly: p.reduceOnly }), decoder: engine.getOrderPreviewDecoder() }),
          io.chain.reads({ instruction: engine.getViewPreviewAccountInstruction({ ...snapshot.core, trader: trader.id }), decoder: engine.getAccountPreviewDecoder() }),
          io.chain.reads({ address: book, decoder: getBookMaxFillsDecoder(), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS }),
        ]);
        const position = getI256Decoder().decode(account.positionLots);
        if (p.maxFills > maximum.data || expirySlot !== 0n && expirySlot <= head.slot) throw new PublicError("Order bounds changed. Refresh and try again.");
        if (mode === "protect" && (p.isBuy !== (position < 0n) || size > (position < 0n ? -position : position))) throw new PublicError("Protection cannot add exposure or reverse a position.");
        if (preview.rejection || preview.acceptedCapLots < size) throw new PublicError("The latest preview does not admit this exact size.");
        instruction = engine.getPlaceOrderInstruction({ ...common, args: { ...p, size, expirySlot } });
      } else if (intent.action === "cancel") {
        const order = await io.chain.reads({ address: book, decoder: getBookOrderDecoder(intent.orderId), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS });
        if (order.data?.owner !== trader.id) throw new PublicError("This order belongs to another trader.");
        instruction = engine.getCancelInstruction({ ...common, orderId: intent.orderId });
      } else instruction = engine.getCancelAllInstruction(common);
      if ((await io.snapshot()).version !== snapshot.version) throw new PublicError("Solana preview state changed. Refresh before trading.");
      this.store.exec("BEGIN IMMEDIATE");
      try {
        if (this.store.prepare("SELECT id FROM requests WHERE wallet=? AND status NOT IN ('finalized','failed','rejected') AND id<>?").get(wallet.id, id)) throw new PublicError("A previous Solana wallet request needs reconciliation.");
        this.store.prepare("INSERT OR IGNORE INTO requests VALUES(?,?,?,?,?,?,?,?,'pending',NULL,?)").run(id, user, wallet.id, intent.wallet, mode, intent.engine, body, hash, Date.now());
        this.store.exec("COMMIT");
      } catch (error) { this.store.exec("ROLLBACK"); throw error; }
      return this.saveRequest(await tx.submit({ id, instructions: [instruction] }));
    } catch (error) {
      // W1 saves the signed wire before broadcasting. Without an operation the
      // signing-only Privy request cannot have submitted anything to the chain.
      const pending = !!journal.get(id);
      if (!pending) this.store.prepare("UPDATE requests SET status='rejected' WHERE id=?").run(id);
      // CP12: the route answers "pending" (reconcile this id, don't resend) or "rejected" (nothing reached the chain).
      if (error instanceof Error) Object.assign(error, { delivery: pending ? "pending" : "rejected", requestId: id });
      throw error;
    } finally { journal.close(); }
  }
  async reconcile(id: string) {
    const row = this.store.prepare("SELECT * FROM requests WHERE id=?").get(id) as RequestRow | undefined;
    if (!row) throw new Error("Unknown Solana request.");
    const session = await this.session(row.user, row.owner, row.engine, row.mode);
    try {
      const record = session.journal.get(id);
      if (!record) return this.trade(row.user, JSON.parse(row.intent), row.mode);
      return this.saveRequest(await session.tx.resume(id, { rebuild: false }));
    } finally { session.journal.close(); }
  }
  async addRule(user: string, wallet: string, key: string, input: unknown) {
    const rule = validateRule(input, Math.floor(Date.now() / 1000));
    const session = await this.session(user, wallet, key, "protect");
    try {
      if (rule.kind === "claim_delivery" && !this.config.claim) throw new Error("Solana claim delivery role is not configured.");
      if (rule.kind !== "claim_delivery") await signingSolanaWallet(user, wallet, "protect", this.manifest, this.config.budgets.protect.maxPriorityFeeMicroLamports);
      const snapshot = await session.io.snapshot(); await this.head(session.io);
      const trader = await session.io.trader(address(wallet));
      const { data: account } = await session.io.chain.reads({ instruction: engine.getViewPreviewAccountInstruction({ ...snapshot.core, trader: trader.id }), decoder: engine.getAccountPreviewDecoder() });
      const lots = getI256Decoder().decode(account.positionLots);
      if (!["auto_cancel", "claim_delivery"].includes(rule.kind) && (lots === 0n || lots > 0n !== rule.long || BigInt(rule.maxLots) > (lots < 0n ? -lots : lots))) throw new PublicError("Rule direction or size does not match the current position.");
      const id = randomUUID();
      this.store.exec("BEGIN IMMEDIATE");
      try {
        const count = this.store.prepare("SELECT count(*) n FROM rules WHERE user=? AND status IN ('active','sending','uncertain')").get(user) as { n: number };
        if (count.n >= 20) throw new PublicError("At most 20 active or unresolved protection rules are allowed per user.");
        this.store.prepare("INSERT INTO rules(id,user,wallet,engine,body,status) VALUES(?,?,?,?,?,'active')").run(id, user, wallet, key, JSON.stringify(rule));
        this.store.exec("COMMIT"); return id;
      } catch (error) { this.store.exec("ROLLBACK"); throw error; }
    } finally { session.journal.close(); }
  }
  async run() {
    const release = exclusiveProcessLock(join(this.config.stateDirectory, "worker-lock.sqlite"));
    let stopped = false;
    const stop = () => { stopped = true; };
    process.on("SIGINT", stop); process.on("SIGTERM", stop);
    try {
      while (!stopped) {
        try { await this.process(); }
        catch { console.error("Solana protection unavailable: check private credentials, policies, journals and RPC."); }
        await new Promise(resolve => setTimeout(resolve, 1500));
      }
    } finally {
      process.off("SIGINT", stop); process.off("SIGTERM", stop);
      release();
    }
  }
  async process() {
    if (!configuredSolana("protect")) throw new Error("Solana protection credentials are unavailable.");
    for (const row of this.store.prepare("SELECT id FROM requests WHERE status IN ('pending','confirmed')").all() as { id: string }[]) {
      try { await this.reconcile(row.id); } catch { /* Preserve unresolved signatures; independent wallets can progress. */ }
    }
    this.store.prepare("INSERT INTO service VALUES('heartbeat',?) ON CONFLICT(id) DO UPDATE SET value=excluded.value").run(Date.now());
    const rows = this.store.prepare("SELECT * FROM rules WHERE status IN ('active','sending','uncertain') ORDER BY checked,id LIMIT 100").all() as RuleRow[];
    for (const row of rows) {
      let session: Awaited<ReturnType<SolanaAutomation["session"]>> | undefined;
      try {
        this.store.prepare("UPDATE rules SET checked=? WHERE id=?").run(Date.now(), row.id);
        if (row.request) {
          const record = this.store.prepare("SELECT status,signature FROM requests WHERE id=?").get(row.request) as { status: string; signature: string } | undefined;
          if (record && ["finalized", "failed", "rejected"].includes(record.status)) this.store.prepare("UPDATE rules SET status=?,message=? WHERE id=?").run(record.status === "finalized" ? "completed" : "failed", `Solana transaction ${record.status}: ${record.signature ?? "no signed transaction"}`, row.id);
          continue;
        }
        session = await this.session(row.user, row.wallet, row.engine, "protect");
        const { io, signer } = session, snapshot = await io.snapshot(), head = await this.head(io), trader = await io.trader(address(row.wallet));
        const [{ data: risk }, { data: account }, { data: settlement }] = await Promise.all([
          io.chain.reads({ instruction: engine.getViewMarketRiskInstruction(snapshot.core), decoder: engine.getMarketRiskViewDecoder() }),
          io.chain.reads({ instruction: engine.getViewPreviewAccountInstruction({ ...snapshot.core, trader: trader.id }), decoder: engine.getAccountPreviewDecoder() }),
          io.chain.reads({ instruction: engine.getViewSettlementStatusInstruction(snapshot.core), decoder: engine.getSettlementViewDecoder() }),
        ]);
        const rule = JSON.parse(row.body) as ProtectionRule, lots = getI256Decoder().decode(account.positionLots);
        if (rule.kind === "claim_delivery" && row.status !== "active") { await this.claim(row, snapshot, head.slot); continue; }
        const claimable = settlement.claimsEnabled && !settlement.recoveryRequired ? (await io.chain.reads({
          instruction: engine.getViewClaimableAtomsInstruction({ ...snapshot.core, owner: signer.address }), decoder: getU256Decoder() })).data : 0n;
        const decision = protectionDecision(rule, { now: head.time, markAvailable: risk.markAvailable, markWad: getU256Decoder().decode(risk.markWad), lots,
          status: account.status, e0: getI256Decoder().decode(account.e0Q), e1: getI256Decoder().decode(account.e1Q), secsToT: risk.secsToT,
          monitorRestricted: risk.monitorRestricted, stage: risk.stage, halted: settlement.halted, leveraged: snapshot.listing.deploymentCapX > 1n, claimable });
        if (decision === "wait") continue;
        if (decision === "done" || decision === "expired") { this.store.prepare("UPDATE rules SET status='completed',message=? WHERE id=? AND status='active'").run(decision, row.id); continue; }
        if (decision === "claim") { await this.claim(row, snapshot, head.slot); continue; }
        let size = BigInt(rule.maxLots), position = lots < 0n ? -lots : lots;
        if (size > position) size = position;
        if (decision === "reduce") {
          const { data: preview } = await io.chain.reads({ instruction: engine.getViewPreviewOrderInstruction({ ...snapshot.core, trader: trader.id,
            side: lots < 0n ? 0 : 1, limitTick: rule.limitTick, lots: size, reduceOnly: true }), decoder: engine.getOrderPreviewDecoder() });
          if (preview.rejection || preview.acceptedCapLots === 0n) continue;
          if (size > preview.acceptedCapLots) size = preview.acceptedCapLots;
        }
        const maximum = await io.chain.reads({ address: snapshot.data.book, decoder: getBookMaxFillsDecoder(), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS });
        const intent: SolanaIntent = { chain: "solana", wallet: row.wallet, engine: row.engine, clientNonce: row.id, previewSlot: head.slot.toString(),
          ...(decision === "cancel" ? { action: "cancelAll" } : { action: "placeOrder", place: { kind: 1, isBuy: lots < 0n, reduceOnly: true,
            tick: rule.limitTick, size: size.toString(), maxFills: maximum.data, expirySlot: (head.slot + 150n).toString() } }) };
        // Persist the immutable triggering intent before signing. Retries reuse it.
        const request = digest(["solana", this.manifest.genesisHash, "protect", row.user, session.wallet.id, row.id]);
        this.store.exec("BEGIN IMMEDIATE");
        try {
          const claimed = this.store.prepare("UPDATE rules SET status='sending',request=? WHERE id=? AND status='active'").run(request, row.id);
          if (!claimed.changes) { this.store.exec("COMMIT"); continue; }
          this.store.prepare("INSERT INTO requests VALUES(?,?,?,?,?,?,?,?,'pending',NULL,?)").run(request, row.user, session.wallet.id, row.wallet, "protect", row.engine, JSON.stringify(intent), digest(intent), Date.now());
          this.store.prepare("INSERT INTO journal(rule_id,slot,message) VALUES(?,?,?)").run(row.id, head.slot.toString(), `Trigger: ${decision}`);
          this.store.exec("COMMIT");
        } catch (error) { this.store.exec("ROLLBACK"); throw error; }
        session.journal.close(); session = undefined;
        await this.trade(row.user, intent, "protect");
      } catch (error) {
        this.store.prepare("UPDATE rules SET status=CASE WHEN status='sending' THEN 'uncertain' ELSE status END,message=COALESCE(message,?) WHERE id=?")
          .run(publicErrorMessage(error, "Read, policy, signing or receipt verification failed; reconcile the original signature before replacing this rule."), row.id);
      } finally { session?.journal.close(); }
    }
  }
  private async claim(row: RuleRow, snapshot: Awaited<ReturnType<SolanaMarketChain["snapshot"]>>, slot: bigint) {
    if (!this.config.claim) throw new Error("Solana claim-delivery configuration missing.");
    await ownedSolanaWallet(row.user, row.wallet);
    const keyPath = relative(resolve(fileURLToPath(import.meta.url), "../../../.."), realpathSync(this.config.claim.keypairPath));
    if (!keyPath.startsWith("..") && !isAbsolute(keyPath)) throw new Error("Claim delivery keypair must be outside the repository.");
    const signer = await readSolanaRoleSigner({ path: this.config.claim.keypairPath, role: "automation-claim" });
    if (signer.address === row.wallet) throw new Error("Claim delivery fee payer must be separate from the embedded wallet.");
    const key = address(row.wallet), mint = address(this.manifest.mints.collateral.address), rpc = createSolanaRpc(this.config.rpcUrl);
    const token = await import("@solana-program/token");
    const ownerToken = await pda(token.ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
      getAddressEncoder().encode(key), getAddressEncoder().encode(token.TOKEN_PROGRAM_ADDRESS), getAddressEncoder().encode(mint));
    const chain = createSolanaChain({ rpcUrl: this.config.rpcUrl, signer }), path = join(this.config.stateDirectory, "claim-delivery.sqlite");
    if (!existsSync(path) && (row.status !== "active" || this.store.prepare("SELECT value FROM service WHERE id='claim-journal-created'").get())) {
      throw new Error("Claim transaction journal is missing; restore the complete state directory.");
    }
    const journal = new SolanaTxJournal({ path, identity:
      { genesisHash: this.manifest.genesisHash, role: "automation-claim", payer: signer.address }, budget: parseFeeBudget(this.config.claim.budget) });
    try {
      this.store.prepare("INSERT OR IGNORE INTO service VALUES('claim-journal-created',?)").run(Date.now());
      const tx = new SolanaTxService({ journal, rpc, chain, signer }), id = `claim:${row.id}`;
      const record = journal.get(id) ? await tx.resume(id, { rebuild: false }) : await tx.submit({ id, instructions: [await engine.getClaimTraderInstructionAsync({
        ...snapshot.write, owner: key, mint, ownerToken })] });
      const state = solanaRequestState(record);
      this.store.prepare("UPDATE rules SET status=?,message=? WHERE id=?").run(state.complete ? state.failed ? "failed" : "completed" : "uncertain", `Claim ${record.status}: ${record.signature}`, row.id);
      this.store.prepare("INSERT INTO journal(rule_id,slot,message,signature) VALUES(?,?,?,?)").run(row.id, slot.toString(), `Claim ${record.status}`, record.signature);
    } finally { journal.close(); }
  }
}
