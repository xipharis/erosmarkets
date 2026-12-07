// The Solana-specific sections of the docs pages (used by ../start.tsx, ../trading.tsx, ../risk.tsx, ../lifecycle.tsx and ../reference.tsx).
import Link from "next/link";
import { chainCopy } from "@/config/chain";
import { Note, Table } from "../kit";

const faucet = chainCopy.gasFaucetUrl
  ? <a href={chainCopy.gasFaucetUrl} target="_blank" rel="noreferrer">{chainCopy.gasFaucetName}</a> : <>the wallet menu</>;

// Overview
export const introduction = <>
  <p>Each Eros market is a binary question with a scheduled resolution time, for example &ldquo;Will the Golden State Warriors beat the Miami Heat on 5 November 2026?&rdquo; The YES price trades between 0 and 1 and represents the market&apos;s implied probability of the event.</p>
  <p>Traders take a <strong>long</strong> position to gain from a rising YES price or a <strong>short</strong> position to gain from a falling one. A position can be closed at any time before the market halts, or held to resolution and settled against the actual outcome. Eligible markets support leverage of up to 5×.</p>
  <p>Order matching, margin checks, the reserve that backs leverage, and settlement are all executed on chain by Solana programs. One engine program runs every market; each market keeps its order book, accounts and reserve in its own program accounts.</p>
</>;

export const design = <>
  <p>A YES claim pays 1 if the event occurs and 0 if it does not. At resolution, its price does not converge gradually: it moves to 0 or 1 in a single slot. A leveraged position on the losing side cannot be liquidated in time, so its loss cannot be recovered from the trader. Eros addresses this with two rules:</p>
  <ol>
    <li><strong>Leverage is unwound before resolution.</strong> From T − 12h 30m, every account must return to full backing on a fixed schedule.</li>
    <li><strong>Residual losses are covered by a pre-funded reserve.</strong> The engine program continuously verifies that the reserve can meet all deficits under both a YES and a NO outcome.</li>
  </ol>
  <p>As a result, a trader&apos;s maximum loss in a market is limited to the collateral allocated to it. Losses beyond that amount are absorbed by the reserve.</p>
</>;

export const marketTypes = <>
  <Table rows={[
    ["", "Event perpetual", "Spot (OpenBook)"],
    ["Instrument", "Long or short position on the YES price", "YES and NO outcome tokens (SPL tokens)"],
    ["Leverage", "Up to the market's cap (maximum 5×)", "None"],
    ["Venue", "Eros on-chain order book (engine program)", "OpenBook v2 order books on Solana"],
    ["Price reference", "External index (Polymarket or the OpenBook YES book) and the Eros book", "OpenBook book prices"],
    ["Settlement", "Claim from the engine program", "Redeem winning tokens through the native program"],
  ]} />
  <p>Native events can list both. The terminal provides a venue selector: <strong>Perp on Eros (long / short)</strong> or <strong>YES/NO tokens on OpenBook (spot)</strong>.</p>
</>;

export const architecture = <Table rows={[
  ["Component", "Responsibility"],
  ["Engine program", "Order books, margin, liquidation and settlement for every market, each market in its own accounts; holds trader collateral in its vault"],
  ["Collateral vault", "A token account owned by the engine program (a PDA), holding all trader collateral; each trader's free and allocated balances are tracked per account"],
  ["Market reserve", "Per-market reserve accounts in the engine program that cover leveraged deficits"],
  ["Oracle program", "Determines outcomes; the only program that can halt or settle a market"],
  ["Venue program", "The Eros optimistic venue: bonded assertions, disputes and their settlement"],
  ["Native program", "Issues YES and NO tokens for Eros-native events and registers their OpenBook books"],
  ["Price publisher", "Fetches external reference prices, validates them and publishes signed observations"],
  ["Keepers", "Permissionless upkeep: epoch rollovers, price sampling, liquidations and settlement preparation"],
  ["Trading app", "Market discovery, wallet connection, trading and account management"],
]} />;

export const testnet = <>
  <p>Eros is deployed on {chainCopy.networkDetail}. The current deployment has the following properties:</p>
  <ul>
    <li>Collateral is <strong>tUSDC</strong>, a test SPL token with no monetary value.</li>
    <li>Risk parameters use a synthetic calibration.</li>
    <li>Resolution layer 1 runs on a single simulation node rather than a Chainlink DON. Disputed proposals are decided by the Eros arbiter multisig through the Eros optimistic venue (see <Link href="/docs/resolution">Resolution</Link>).</li>
    <li>Devnet state may be reset, and markets may be archived.</li>
  </ul>
</>;

// Quick start
export const prerequisites = <ul>
  <li>An email address, or a Solana wallet such as Phantom, Solflare or Backpack.</li>
  <li>A small amount of devnet SOL for transaction fees and account rent, from <strong>Get test SOL</strong> in the wallet menu or the {faucet}. See <Link href="/docs/fees-accounts">Fees, accounts and finality</Link>.</li>
</ul>;

export const logIn = <>
  <p>Select <strong>Log in</strong> in the header and choose a method:</p>
  <ul>
    <li><strong>Email.</strong> Privy creates an embedded Solana wallet if the account does not already have one. No installation is required, and trading transactions are signed without confirmation prompts (see <Link href="/docs/wallets#instant-trading">Instant trading</Link>).</li>
    <li><strong>Solana wallet.</strong> Choose your wallet and approve the connection request. Every transaction is confirmed in the wallet.</li>
  </ul>
  <p>Market data is available without logging in. An account is only required to sign transactions.</p>
</>;

export const getSol = <>
  <p>Every transaction pays a small fee in SOL, and some actions also create accounts that hold a rent deposit in SOL. Use <strong>Get test SOL</strong> in the wallet menu (1 SOL per request) or the {faucet}. The wallet menu shows the SOL balance of the selected address.</p>
  <Note>{chainCopy.mainnetGasNote} Send devnet SOL to the address selected in Eros.</Note>
</>;

export const getTusdc = <p>Use <strong>Get 1,000 tUSDC</strong> in the wallet menu, or the tUSDC step on the <Link href="/start">Start</Link> page. The test collateral is sent to the selected wallet.</p>;

export const placeOrder = <>
  <p>Open a market from <Link href="/markets">Markets</Link>. In the order ticket, select <strong>Long YES</strong> or <strong>Short YES</strong>, enter a size in claims and choose a leverage. For a new position, the ticket calculates the collateral the order requires and adds the funding steps (deposit and allocate) ahead of the order. Every step is listed, and the funding amount must be acknowledged, before anything is signed. There is no token approval on Solana: each deposit is signed by the token owner.</p>
  <p>Review the order preview, a simulation of the exact order against the engine program&apos;s current state that reports whether the order is admissible, its cost and its effect on the position, then submit. Filled quantity appears in the <strong>Position</strong> tab; resting quantity appears in <strong>Open orders</strong>.</p>
  <Note>A confirmed transaction does not imply a filled order. Orders can fill partially, rest on the book or be rejected. Confirm the result in the Position and Open orders tabs.</Note>
</>;

// Trading terminal
export const terminalHeader = <>
  <p>The header displays the market question, status, YES <strong>mark</strong> and <strong>index</strong> prices, open interest, currently available leverage and the trading close time.</p>
  <p>Values that the engine cannot yet supply are rendered as an outlined marker with a reason (for example &ldquo;no mark&rdquo; or &ldquo;book empty&rdquo;). Unavailable values are never displayed as zero.</p>
</>;

export const terminalBook = <>
  <p>Bids are shown in green and asks in orange. Sizes are gross resting claims per price level and can include orders that are no longer admissible. Executable size is determined by the engine&apos;s order preview and fill events.</p>
  <p>Selecting a price level copies it into the order ticket without submitting anything.</p>
</>;

export const terminalTabs = <>
  <Table rows={[
    ["Tab", "Contents"],
    ["Position", "Account value, P&L, position details, and Close / Reduce 50% actions"],
    ["Open orders", "Resting orders, with cancel and cancel-all"],
    ["History", "Fills, deposits, releases and claims (requires the indexer)"],
    ["Protection", "Automated protection rules"],
  ]} />
  <p>The <strong>Market details</strong> selector provides additional panels: Market info (rules and the market&apos;s program accounts), Risk, Liquidity (the reserve), Resolution and Operations (permissionless upkeep).</p>
</>;

export const slotConsistency = <p>Solana produces a slot roughly every 400 milliseconds. All values in the terminal are read at a specific slot, and related values on screen are read from the same slot; a read is discarded if its slot was skipped or replaced. The connection indicator in the header reports whether the RPC connection is live, lagging or unreachable. If the terminal reports an interrupted connection, refresh before trading.</p>;

// Placing orders
export const orderPreview = <>
  <p>Before signing, the ticket simulates the exact order against the engine program. The preview reports:</p>
  <ul>
    <li>whether the order opens, increases, reduces, closes or reverses the position;</li>
    <li>the largest admissible size at the current slot;</li>
    <li>the required margin and the account value under YES and NO after the order;</li>
    <li>the fee cap reserved for the order (fees are currently zero).</li>
  </ul>
  <p>The preview is re-evaluated at submission, so an outdated quote cannot be signed.</p>
</>;

export const orderMax = <p><strong>Max</strong> performs a bounded search for the largest admissible order at the entered price, pinned to a single slot. If the search does not complete, it returns the largest size it verified.</p>;

export const orderLeverage = <>
  <p>For a new position, the ticket provides a leverage selector from 1× up to the market&apos;s current cap. Leverage above 1× requires a live mark. The ticket computes the collateral the order needs at the chosen leverage, adding a 1% buffer for leveraged orders, and compares it with the market balance.</p>
  <p>If the market balance is insufficient, the shortfall is funded from the free vault balance and the wallet in the same flow, with deposit and allocate added ahead of the order. All steps are listed and the funding amount must be acknowledged before signing. For an existing position, a shortfall reported by the preview is funded the same way.</p>
  <p>The engine preview remains authoritative; the ticket&apos;s collateral calculation is an estimate of what the preview will accept. A request larger than the margin admits is not rejected outright: the engine halves it, up to eight times within one transaction, until a size passes.</p>
</>;

export const orderExpiry = <p>Resting orders accept an optional expiry slot, after which the order can no longer fill. Without an expiry, the order rests until filled or cancelled.</p>;

export const orderRejections = <>
  <Table rows={[
    ["Reason", "Description"],
    ["Insufficient margin", "Required initial margin exceeds account equity, including open orders"],
    ["Market coverage", "The reserve cannot cover additional leveraged exposure"],
    ["Account deficit cap", "The account's worst-case deficit would exceed the per-account limit"],
    ["Full backing required", "The market is in bootstrap or the final-day window"],
    ["Reduce only", "The market is restricted to reductions, or halted"],
    ["Accounting update", "An hourly epoch update is in progress"],
    ["Post only crosses", "A Post only order would match on entry"],
  ]} />
  <p>The ticket displays the engine program&apos;s rejection reason.</p>
</>;

// Collateral
export const collateralFunding = <>
  <p>A market can be funded in two ways:</p>
  <ul>
    <li><strong>From the order ticket.</strong> When an order needs more collateral than the market balance holds, the ticket adds the funding steps ahead of the order. See <Link href="/docs/orders#leverage">Leverage and funding</Link>.</li>
    <li><strong>Manually.</strong> Use <strong>Manage collateral</strong> in the Balances panel to deposit and allocate a chosen amount.</li>
  </ul>
  <p>In both cases, free vault balance is applied before wallet balance. There is no token approval: the deposit moves tUSDC from the wallet&apos;s token account with the owner&apos;s own signature. The first deposit creates the wallet&apos;s vault account, and the first allocation to a market creates its entry in that market (see <Link href="/docs/fees-accounts#rent">Accounts and rent</Link>).</p>
  <p>If a step fails, the feedback lists each confirmed step with its explorer link. A retry resumes from the free vault balance.</p>
  <Note>Funding is unavailable during accounting maintenance, such as an hourly epoch update, and is re-checked before each step. Withdrawal of free vault balance remains available.</Note>
</>;

export const collateralReleasable = <>
  <p><strong>Releasable</strong> is the amount of market balance the engine permits returning to the free vault at the current slot. For an account with no position and no orders, this is the full balance. For a leveraged account, release must leave the account above initial margin, including open orders, final-day backing and market coverage requirements.</p>
  <p>Release requires a fresh index price, including for flat accounts. Free vault balance can be withdrawn regardless.</p>
</>;

export const protectionMonitoring = <p>Each rule displays its status and, once triggered, its transaction link. <strong>Protection activity</strong> provides a log of each check and transaction. Active rules can be cancelled at any time.</p>;

// Risk
export const liquidationRoutes = <>
  <p>A liquidation call applies the least disruptive eligible route:</p>
  <Table rows={[
    ["Order", "Route", "Description"],
    ["1", "Pair reduction", "An eligible long and an eligible short are reduced against each other at the mark, without using the book"],
    ["2", "Book close", "A reduce-only IOC through the order book, never below the account's bankruptcy price and subject to a per-slot budget"],
    ["3", "Takeover", "The entire account transfers to the reserve. Applies only at non-positive equity, or at the final-day floor"],
  ]} />
  <p>Insufficient liquidity never authorizes the takeover of an account with positive equity. If a book close cannot complete, the call reports that further work is required. To fit Solana&apos;s compute limit, one call examines a bounded number of accounts; keepers repeat the call until no eligible account remains.</p>
  <Note tone="warn">A takeover zeroes the account in that market and invalidates its orders. The account&apos;s remaining claim in the market becomes zero.</Note>
</>;

export const priceTypes = <Table rows={[
  ["Price", "Definition", "Used for"],
  ["Index", "300-second TWAP of an external reference: Polymarket for external events, the OpenBook YES book for native events", "Market anchoring, funding, final-day checks"],
  ["Perp", "Impact mid of the Eros book, sampled by keepers; 60-second TWAP", "Mark construction"],
  ["Basis", "Perp minus index; 900-second TWAP", "Mark construction"],
  ["Mark", "Median of three estimates, clamped to a band around the index", "Margin, health, liquidation and P&L"],
]} />;

// Lifecycle
export const lifecycleRationale = <p>At resolution, the price moves to 0 or 1 in a single slot, leaving no opportunity for liquidation. Leverage must therefore be removed before that point. The full-backing check depends only on the account&apos;s two terminal values, not on a price, so the final-day floor is enforced even if the price feed is unavailable.</p>;

// Reference
export const displayConventions = <ul>
  <li>Values are read at a specific slot; values displayed together share a slot.</li>
  <li>Numbers use tabular figures.</li>
  <li>Unavailable values are shown with a reason, never as zero.</li>
  <li>OpenBook spot prices are displayed in cents (56.3¢ = 0.563).</li>
  <li>Addresses are base58 Solana addresses and link to the Solana Explorer on devnet.</li>
</ul>;

export const faqSol = <p>Every transaction pays a fee in SOL, and the first deposit, first allocation to a market, first OpenBook limit order and any missing token account also need SOL for rent. Use <strong>Get test SOL</strong> in the wallet menu or the {faucet} for the address selected in Eros. See <Link href="/docs/fees-accounts">Fees, accounts and finality</Link>.</p>;

export const faqRejected = <p>The ticket displays the engine program&apos;s reason. Common causes are insufficient margin (including open orders), an epoch rollover in progress and reduce-only mode. See <Link href="/docs/orders#rejections">Rejection reasons</Link>.</p>;
