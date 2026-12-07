// Whole docs pages for Solana: wallets, fees and accounts, spot, programs and accounts, the resolution layers, glossary and troubleshooting entries.
import Link from "next/link";
import { chainCopy, explorerAddress } from "@/config/chain";
import { markets } from "@/config/deployment";
import { SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS, solanaManifest } from "@/config/solana";
import { Note, Table, type DocPage, type DocSection } from "../kit";

const short = (a: string) => `${a.slice(0, 6)}…${a.slice(-4)}`;
const Addr = ({ a }: { a: string }) => <a href={explorerAddress(a)} target="_blank" rel="noreferrer" title={a} className="tnum">{short(a)} ↗</a>;

export const walletsPage: DocPage = {
  slug: "wallets",
  title: "Wallets and permissions",
  summary: "Supported Solana wallets, multi-wallet accounts, and delegated trading permissions.",
  sections: [
    { id: "wallet-types", title: "Wallet types", body: <>
      <p>Authentication is provided by <a href="https://www.privy.io/" target="_blank" rel="noreferrer">Privy</a>. Two wallet types are supported:</p>
      <Table rows={[
        ["Type", "Created by", "Notes"],
        ["Embedded wallet", "Privy, on email login", "A Solana wallet held by Privy; supports instant trading and background permissions; exportable"],
        ["External wallet", "The user (Phantom, Solflare, Backpack or another detected Solana wallet)", "Every transaction is confirmed in the wallet"],
      ]} />
    </> },
    { id: "multiple", title: "Multiple wallets", body: <>
      <p>A single login can hold several wallets. Use the wallet menu to connect an additional wallet or create a Privy wallet, then select the wallet to trade from.</p>
      <p>Balances, positions and orders are scoped to the <strong>selected address</strong>. Creating or switching wallets does not transfer funds or positions.</p>
      <Note tone="warn">Changing the wallet or login session during a multi-step sequence (for example deposit, allocate and order) cancels the remaining steps. A transaction that was already submitted can still execute; verify balances and the explorer before retrying.</Note>
    </> },
    { id: "network", title: "Network", body: <>
      <p>Eros operates on {chainCopy.networkDetail} only. Before reading or writing, the app checks that its RPC reports the deployment&apos;s genesis hash, so it never builds transactions for another cluster.</p>
      <p>Wallets simulate a transaction on the network they are set to. If a wallet warns that a transaction will fail, check that the wallet is set to devnet.</p>
    </> },
    { id: "export", title: "Wallet export", body: <p>An embedded wallet can be exported with <strong>Export Privy wallet</strong> in the wallet menu. The private key is displayed in Privy&apos;s secure interface for import into another Solana wallet. Do not share the key with any person or website, including the Eros team.</p> },
    { id: "instant-trading", title: "Instant trading", body: <>
      <p>With an embedded wallet, <strong>Instant trading</strong> is enabled by default. Allowlisted transactions are signed in the browser without Privy&apos;s confirmation screen:</p>
      <Table rows={[
        ["Signed instantly", "Always confirmed"],
        ["Placing, cancelling and cancelling all orders on verified markets", "Withdrawals and collateral releases"],
        ["Depositing collateral into the engine's vault", "Reserve deposits and OpenBook spot orders"],
        ["Allocating collateral to a verified market", "Token transfers and instructions for any other program"],
      ]} />
      <p>The setting is stored per address and can be turned off with the <strong>Instant trading</strong> switch in the wallet menu. External wallets always confirm every transaction.</p>
    </> },
    { id: "permissions", title: "Delegated permissions", body: <>
      <p>Embedded wallets can additionally grant server-side signing permissions under <strong>Background permissions</strong> in the wallet menu. Unlike instant trading, these allow transactions to be signed while the browser is closed:</p>
      <Table rows={[
        ["Permission", "Allows", "Never allows"],
        ["Server-signed trading", "Placing and cancelling orders", "Token transfers, withdrawals, collateral release or oracle bonds"],
        ["Background protection", "Reduce-only orders and cancellations when a protection rule triggers", "Token transfers, withdrawals, collateral release or oracle bonds"],
      ]} />
      <p>Each permission is a separate Privy signer constrained by a policy. The policy allows only the engine program&apos;s order instructions for the listed markets, plus the compute-budget instructions that set the transaction's compute limit and price, both capped; any other program or instruction is refused. The signer ID, policy ID and covered markets are displayed before the permission is granted. Permissions are valid on {chainCopy.network} only.</p>
      <p><strong>Revoke all additional signers</strong> removes every delegated permission and prevents new signatures immediately; transactions already broadcast may still confirm. Logging out or disconnecting does not revoke a permission.</p>
      <Note>If the signing service is not configured for the deployment, the panel says so. Instant trading does not depend on it.</Note>
    </> },
    { id: "storage", title: "Browser storage", body: <p>Privy requires browser storage to maintain a session. If storage is blocked, public pages remain available and the wallet button describes how to restore login.</p> },
  ],
};

export const feesPage: DocPage = {
  slug: "fees-accounts",
  title: "Fees, accounts and finality",
  summary: "What a Solana transaction costs, which accounts Eros creates for you, and when a transaction counts as done.",
  sections: [
    { id: "fees", title: "Transaction fees", body: <>
      <p>Every Solana transaction pays a base fee of 5,000 lamports (0.000005 SOL) per signature, from the selected wallet. A transaction may also pay a priority fee, set as a price per compute unit.</p>
      <p>Each transaction the app builds states its compute-unit limit and price. {SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS === 0n
        ? "On this deployment the stated price is zero."
        : `The price follows recent network fees, up to ${SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS.toString()} micro-lamports per compute unit.`}</p>
      <p>Some wallets, such as Solflare, replace the fee instructions with their own price before signing. The app accepts a change to the fee only; if the wallet changes anything else in the transaction, the app refuses to send it and names the change.</p>
    </> },
    { id: "rent", title: "Accounts and rent", body: <>
      <p>Solana stores state in accounts, and a new account holds a rent deposit in SOL. Some first actions create accounts that you pay for:</p>
      <Table rows={[
        ["Account", "Created on"],
        ["Vault account", "Your first deposit of collateral"],
        ["Market entry", "Your first allocation to a market"],
        ["Token accounts (tUSDC, YES, NO)", "The first transaction that needs one, in the same transaction"],
        ["OpenBook open-orders account", "Your first spot limit order on a book"],
      ]} />
      <p>The app does not close these accounts, so their rent deposits stay in them. Keep some SOL beyond fees for these first actions.</p>
    </> },
    { id: "compute", title: "Compute limits", body: <>
      <p>A Solana transaction can use at most 1.4 million compute units, so the engine bounds the work of each instruction:</p>
      <ul>
        <li>a taker order examines at most eight fills;</li>
        <li>a size larger than the margin admits is halved at most eight times within the order;</li>
        <li>liquidation, epoch rollover and settlement process accounts in pages, and keepers repeat the call until the work is complete.</li>
      </ul>
    </> },
    { id: "finality", title: "Confirmation and finality", body: <>
      <p>The app reports a step as done once its transaction is <strong>finalized</strong>, typically within 20 seconds on devnet; positions and balances refresh after that. History and charts come from the indexer, which applies only finalized transactions.</p>
      <p>A transaction carries a recent blockhash and expires if it is not included within about a minute. An expired transaction never executes and costs nothing; retrying builds a new one.</p>
    </> },
    { id: "lookup-tables", title: "Address lookup tables", body: <p>Engine transactions reference the deployment&apos;s address lookup table to fit within Solana&apos;s transaction size limit. Wallets may list addresses resolved from that table. The table and its contents are listed under <Link href="/docs/contracts#lookup-tables">Programs and accounts</Link>.</p> },
  ],
};

export const spotPage: DocPage = {
  slug: "spot",
  title: "Spot markets",
  summary: "Trading native YES and NO outcome tokens on OpenBook.",
  sections: [
    { id: "overview", title: "Overview", body: <>
      <p><strong>Native</strong> markets are events listed by Eros directly rather than referenced from Polymarket. For each native event, the native program issues a YES token and a NO token (SPL tokens), which trade against tUSDC on OpenBook v2 order books on Solana.</p>
      <p>Spot trading involves no leverage, margin, funding or liquidation. Tokens are bought and sold outright, and winning tokens are redeemed for collateral after resolution. Native perpetual markets derive their index from the OpenBook YES book.</p>
    </> },
    { id: "pairs", title: "Minting and redeeming pairs", body: <>
      <p>One YES token and one NO token together are always worth exactly 1 tUSDC. The native program supports two operations:</p>
      <Table rows={[
        ["Operation", "Input", "Output", "Availability"],
        ["Mint pairs", "1 tUSDC", "1 YES + 1 NO", "Until the event halts or the issuance cap is reached"],
        ["Redeem pairs", "1 YES + 1 NO", "1 tUSDC", "Until the outcome is final"],
      ]} />
      <p>Collateral remains in the native program&apos;s vault, so every token is fully backed.</p>
    </> },
    { id: "orders", title: "Order types", body: <>
      <Table rows={[
        ["Type", "Behaviour"],
        ["Market", "An immediate-or-cancel order that takes liquidity from the OpenBook book and settles straight to the wallet's token accounts. The slippage setting (0.5%, 1% or 2%) becomes the order's limit price: it fills only at that price or better, and any remainder is cancelled"],
        ["Limit", "A post-only order resting on the OpenBook book. Your first limit order on a book creates an OpenBook open-orders account. Filled and cancelled amounts stay in that account until moved to the wallet"],
      ]} />
      <p>Spot prices are displayed in cents (56.3¢ corresponds to 0.563). Each action is one wallet transaction; any missing token account is created in the same transaction. <strong>Move OpenBook balance to wallet</strong> settles the funds held in your open-orders accounts to the wallet.</p>
    </> },
    { id: "resolution", title: "After resolution", body: <p>Once the event halts, new orders are disabled; cancellation, settling funds to the wallet and pair redemption remain available. After the outcome is final, the market&apos;s Resolution panel provides <strong>Redeem</strong>, which pays winning tokens out in tUSDC through the native program. On an INVALID outcome, each token redeems for its share of the captured price.</p> },
  ],
};

export const resolutionLayers = <>
  <p>After a market halts, the oracle program determines its outcome through three layers:</p>
  <Table rows={[
    ["Layer", "Mechanism", "Used when"],
    ["1. Data feeds", "A Chainlink CRE workflow reads the listed data source and writes the result to Solana", "The market has a usable data feed"],
    ["2. Model panel and committee", "Three independent model families assess public evidence; a 2-of-3 human committee reviews. Results are signed with ed25519 keys the oracle program verifies", "No feed is available, the feed times out, or the models disagree"],
    ["3. Optimistic verification", "Proposals are posted as bonded assertions to the Eros optimistic venue (the venue program); a disputed assertion is decided by the Eros arbiter multisig", "Every proposal from layers 1 and 2"],
  ]} />
  <p>Every proposal is bonded and can be disputed before it becomes final.</p>
  <Note>On testnet, layer 1 runs on a single simulation node rather than a Chainlink DON. Disputes are decided by the Eros arbiter multisig, a weaker guarantee than a token-holder vote; the venue interface is generic so an independent venue can replace it.</Note>
</>;

const PROGRAMS: [string, string][] = [
  ["engine", "Order books, margin, liquidation and settlement for every market; holds trader collateral"],
  ["oracle", "Runs each market's resolution; the only program that can halt or settle a market"],
  ["venue", "The Eros optimistic venue: bonded assertions and disputes"],
  ["native", "Issues YES and NO tokens for native events and registers their OpenBook books"],
];

export const contractsPage: DocPage = (() => {
  const m = solanaManifest();
  const pda = m.pdas as Record<string, string>, config = m.configuration as Record<string, unknown>;
  const accounts: [string, string | undefined, string][] = [
    ["Collateral mint (tUSDC)", m.mints.collateral.address, `The test collateral, ${m.mints.collateral.decimals} decimals`],
    ["Collateral vault", pda.collateralVault, "Engine-owned account recording every trader's collateral"],
    ["Collateral vault token account", pda.collateralVaultToken, "Holds the deposited tUSDC"],
    ["Market registry", pda.registry, "The list of markets: questions, rules and resolution settings"],
    ["Bond treasury", pda.treasury, "Holds oracle bonds and rewards; never funded from a market reserve"],
    ["Venue escrow", pda.venueEscrow, "Holds bonds posted on assertions"],
    ["Program governance", typeof config.governance === "string" ? config.governance : undefined, "The engine's governance key; on this deployment also the programs' upgrade authority"],
    ["Oracle governance", typeof config.oracleGovernance === "string" ? config.oracleGovernance : undefined, "Governs the oracle (Squads multisig vault)"],
  ];
  return {
    slug: "contracts",
    title: "Programs and accounts",
    summary: `Deployed programs and accounts on ${chainCopy.network}, read from the verified deployment manifest.`,
    sections: [
      { id: "network", title: "Network", body: <Table rows={[
        ["", ""],
        ["Cluster", chainCopy.network],
        ["Genesis hash", <span key="g" className="tnum break-all">{m.genesisHash}</span>],
        ["Verified at slot", m.verifiedAt ? String(m.verifiedAt.slot) : "—"],
        ["Explorer", <a key="x" href={`https://${chainCopy.explorerHost}/${m.cluster === "devnet" ? "?cluster=devnet" : ""}`} target="_blank" rel="noreferrer">{chainCopy.explorerHost} ↗</a>],
      ]} /> },
      { id: "programs", title: "Programs", body: <Table rows={[
        ["Program", "Program ID", "Upgrade authority", "Build SHA-256", "What it does"],
        ...PROGRAMS.map(([key, role]) => {
          const p = (m.programs as Record<string, { address: string; upgradeAuthority: string | null; buildSha256: string }>)[key];
          return [`eros_${key}`, <Addr key={key} a={p.address} />, p.upgradeAuthority ? <Addr key={`${key}-ua`} a={p.upgradeAuthority} /> : "None (immutable)",
            <span key={`${key}-h`} className="tnum" title={p.buildSha256}>{p.buildSha256.slice(0, 12)}…</span>, role];
        }),
      ]} /> },
      { id: "markets", title: "Markets", body: <>
        <p>Every market runs in the engine program. Each has its own market account, which this table links to; the market&apos;s order book, trader table and reserve are further accounts derived from it.</p>
        <Table rows={[
          ["Market", "Market account", "Source", "Status"],
          ...markets.map((mk) => [mk.title, <Addr key={mk.engine} a={mk.engine} />, mk.source ?? "Polymarket", mk.archived ? "Archived" : <Link key="o" href={`/m/${mk.engine}`}>Open ↗</Link>]),
        ]} />
      </> },
      { id: "accounts", title: "Key accounts", body: <Table rows={[
        ["Account", "Address", "What it is"],
        ...accounts.filter(([, a]) => a).map(([name, a, role]) => [name, <Addr key={name} a={a!} />, role]),
      ]} /> },
      { id: "lookup-tables", title: "Address lookup tables", body: <Table rows={[
        ["Table", "Authority", "Addresses"],
        ...(m.addressLookupTables as { address: string; authority: string | null; addresses: string[] }[]).map((t) =>
          [<Addr key={t.address} a={t.address} />, t.authority ? <Addr key={`${t.address}-a`} a={t.authority} /> : "Frozen", String(t.addresses.length)]),
      ]} /> },
      { id: "verify", title: "Verification", body: <Note>
        <p>Before reading or writing, the app checks that the RPC reports this genesis hash, that every program&apos;s deployed bytes match the pinned build hash, and that upgrade authorities, PDAs, bindings and lookup tables match the manifest. It does not build transactions for markets outside the verified manifest.</p>
        <p>Compare the program IDs in your wallet&apos;s transaction details with the programs listed on this page.</p>
      </Note> },
    ],
  };
})();

export const glossaryTerms = <Table rows={[
  ["Term", "Meaning"],
  ["Allocate", "Assignment of free vault collateral to a market"],
  ["Bootstrap", "Initial pricing mode without a mark; only fully backed orders within the index band"],
  ["Claim", "Unit of exposure; pays 1 tUSDC on YES and 0 on NO"],
  ["Claims ready", "Settlement phase in which payouts are claimable"],
  ["Compute units", "Solana's measure of the work a transaction does; at most 1.4 million per transaction"],
  ["Deficit", "Negative account value under an outcome; covered by the reserve"],
  ["Equity", "Cash plus the position valued at the mark"],
  ["Epoch", "One-hour accounting period for funding and premium"],
  ["Finalized", "A transaction confirmed by a supermajority of validators and rooted; it cannot be rolled back"],
  ["Fully backed", "Account value is non-negative under both YES and NO"],
  ["Funding", "Periodic payment between longs and shorts that aligns the mark with the index"],
  ["Grace", "One-hour period to restore an account below initial margin"],
  ["Halt", "End of trading, at T or on an early halt"],
  ["Index", "300-second TWAP of the external reference price"],
  ["Initial margin (IM)", "Equity required to increase exposure or release collateral"],
  ["INVALID", "Outcome for questions that cannot be resolved as YES or NO; settles at a captured price"],
  ["IOC", "Immediate or cancel; unfilled quantity is cancelled"],
  ["Keeper", "Any account performing permissionless upkeep: rollovers, sampling, liquidation and settlement"],
  ["Lot", "0.001 claim; the minimum size increment"],
  ["Maintenance margin (MM)", "Minimum equity to hold a position; below it the account is eligible for liquidation"],
  ["Mark", "Price used for margin, health and P&L"],
  ["Open interest", "Total long claims outstanding, equal to total short claims"],
  ["Open-orders account", "An OpenBook account that holds a trader's resting spot orders and unsettled funds"],
  ["PDA", "Program-derived address: an account owned and controlled by a program, with no private key"],
  ["Post only", "Order that rests without matching; rejected if it would match on entry"],
  ["Premium", "Payment from leveraged accounts to the reserve for deficit coverage"],
  ["Program", "Code deployed on Solana; Eros runs as the engine, oracle, venue and native programs"],
  ["Reduce only", "Order flag or market state permitting only position reductions"],
  ["Release", "Return of market collateral to the free vault"],
  ["Rent", "SOL deposited in a Solana account to keep it open"],
  ["Reserve", "Per-market capital pool that absorbs leveraged losses"],
  ["Slot", "Solana's unit of time for block production, roughly 400 milliseconds"],
  ["T", "Scheduled resolution time of a market"],
  ["Takeover", "Transfer of an entire account to the reserve; the account's claim becomes zero"],
  ["Tick", "Price increment of 0.001"],
  ["tUSDC", "Testnet collateral token (an SPL token)"],
]} />;

export const faqExtra: DocSection[] = [
  { id: "expired", title: "Transaction expired", body: <p>A Solana transaction must be included within about a minute of being built. If the network is busy or the wallet prompt stays open too long, it expires; it never executed and nothing was charged. Submit the action again to build a new transaction.</p> },
  { id: "wallet-warning", title: "Wallet warns the transaction will fail", body: <p>Wallets simulate transactions on the network they are set to. Set the wallet to devnet. If the warning persists on devnet, cancel and check the order preview in the ticket for a rejection reason.</p> },
  { id: "fee-changed", title: "Transaction refused after the wallet changed it", body: <p>The app allows a wallet to change only the transaction&apos;s fee. If a wallet alters anything else, the app does not send the signed transaction and names the change. Try again, or use another wallet. See <Link href="/docs/fees-accounts#fees">Transaction fees</Link>.</p> },
];
