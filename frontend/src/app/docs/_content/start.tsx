import Link from "next/link";
import { Cards, Table, type DocGroup } from "./kit";
import * as s from "./solana/sections";
import { feesPage, walletsPage } from "./solana/pages";

export const introduction: DocGroup = {
  title: "Introduction",
  pages: [
    {
      slug: "",
      title: "Overview",
      summary: "Eros Markets is a protocol for leveraged long and short exposure to real-world event outcomes, built on Solana with a fully on-chain order book.",
      sections: [
        { id: "introduction", title: "Introduction", body: s.introduction },
        { id: "design", title: "Design principles", body: s.design },
        { id: "market-types", title: "Market types", body: s.marketTypes },
        { id: "architecture", title: "Architecture", body: s.architecture },
        { id: "testnet", title: "Network status", body: s.testnet },
        { id: "next-steps", title: "Next steps", body: <Cards items={[
          { href: "/docs/quick-start", title: "Quick start", text: "Connect a wallet, obtain test collateral and place a first order." },
          { href: "/docs/event-perps", title: "Event perpetuals", text: "Claims, pricing, and long and short exposure." },
          { href: "/docs/leverage", title: "Leverage and margin", text: "Leverage limits, margin requirements and admission checks." },
          { href: "/docs/lifecycle", title: "Market lifecycle", text: "The schedule each market follows through to settlement." },
          { href: "/docs/resolution", title: "Resolution", text: "How outcomes are proposed, disputed and finalized." },
          { href: "/docs/glossary", title: "Glossary", text: "Definitions of the terms used across the protocol." },
        ]} /> },
      ],
    },
    {
      slug: "event-perps",
      title: "Event perpetuals",
      summary: "The instrument traded on Eros: claims, prices, position direction and settlement.",
      sections: [
        { id: "claims", title: "Claims", body: <>
          <p>All exposure on Eros is denominated in <strong>claims</strong>. A claim pays <strong>1 tUSDC on YES</strong> and <strong>0 on NO</strong>. If a market resolves INVALID, a claim pays a captured price between 0 and 1 (see <Link href="/docs/settlement">Settlement and claims</Link>).</p>
          <p>Because a claim pays at most 1, its price is bounded between 0 and 1 and can be read as an implied probability. Prices are quoted in increments of 0.001, from 0.001 to 0.999.</p>
        </> },
        { id: "direction", title: "Position direction", body: <>
          <p>A <strong>long</strong> position gains when the YES price rises and pays out if the event occurs. A <strong>short</strong> position gains when the YES price falls and pays out if it does not. Because the NO price is always 1 minus the YES price, NO exposure maps directly to YES exposure:</p>
          <Table rows={[
            ["Position", "Equivalent to", "Profits when"],
            ["Long YES", "Short NO", "The YES price rises, or the event occurs"],
            ["Short YES", "Long NO", "The YES price falls, or the event does not occur"],
          ]} />
          <p>Each account holds a single net position per market. A sell order against a long position reduces that position; it does not open a separate short.</p>
        </> },
        { id: "example", title: "Example", body: <>
          <p>The YES price is 0.40. A trader opens a fully backed long of 100 claims at a cost of 100 × 0.40 = <strong>40 tUSDC</strong>.</p>
          <Table rows={[
            ["Scenario", "Result"],
            ["Price rises to 0.55; position closed", "55 tUSDC returned, a profit of 15 tUSDC"],
            ["Held to resolution; outcome YES", "100 tUSDC paid (1 per claim)"],
            ["Held to resolution; outcome NO", "0 paid; the 40 tUSDC cost is lost"],
          ]} />
          <p>A fully backed short of 100 claims at 0.40 requires 100 × (1 − 0.40) = 60 tUSDC, which is its maximum loss if the event occurs.</p>
        </> },
        { id: "perpetual", title: "Perpetual mechanics", body: <>
          <p>A conventional perpetual future tracks an underlying price indefinitely, with periodic funding keeping it aligned with spot. Eros applies the same structure to events: the Eros book trades against an external reference price, the <strong>index</strong>, and on leveraged markets an hourly <Link href="/docs/funding">funding</Link> payment keeps the two aligned.</p>
          <p>Unlike a conventional perpetual, an event perpetual has a scheduled end. It trades as a perpetual while the question is open, then unwinds leverage and settles on the observed outcome.</p>
        </> },
        { id: "time-decay", title: "Time to resolution", body: <>
          <p>The expected total movement of an event price is independent of the time remaining. With one month remaining, that movement is distributed across a month; with one hour remaining, it is concentrated into an hour, and at resolution it occurs as a single jump.</p>
          <p>For this reason, margin requirements increase as resolution approaches, available leverage can decrease without any change in price, and all leveraged accounts must be fully backed before the final twelve hours. See <Link href="/docs/leverage">Leverage and margin</Link> and <Link href="/docs/lifecycle">Market lifecycle</Link>.</p>
        </> },
      ],
    },
  ],
};

export const gettingStarted: DocGroup = {
  title: "Getting started",
  pages: [
    {
      slug: "quick-start",
      title: "Quick start",
      summary: "Connect a wallet, fund a market and place a first order.",
      sections: [
        { id: "guided", title: "Guided setup", body: <p>The <Link href="/start">Start</Link> page walks through the steps below and marks each one complete as it detects the result on chain. The steps can also be performed manually, as described here.</p> },
        { id: "prerequisites", title: "Prerequisites", body: s.prerequisites },
        { id: "log-in", title: "1. Log in", body: s.logIn },
        { id: "get-gas", title: "2. Obtain devnet SOL", body: s.getSol },
        { id: "get-tusdc", title: "3. Obtain test collateral", body: s.getTusdc },
        { id: "trade", title: "4. Place an order", body: s.placeOrder },
        { id: "monitor", title: "5. Monitor the position", body: <p>The Position tab shows the account&apos;s current value, profit or loss since funding, leverage and remaining margin before liquidation. <Link href="/portfolio">Portfolio</Link> aggregates these figures across markets. See <Link href="/docs/positions">Positions and P&L</Link>.</p> },
        { id: "next-steps", title: "Next steps", body: <Cards items={[
          { href: "/docs/orders", title: "Placing orders", text: "Order types, reduce-only, Max and leverage sizing." },
          { href: "/docs/positions", title: "Positions and P&L", text: "Position fields, closing and P&L calculation." },
          { href: "/docs/protection", title: "Protection rules", text: "Automated stop loss, take profit and margin rules." },
          { href: "/docs/faq", title: "Troubleshooting", text: "Common issues and their resolution." },
        ]} /> },
      ],
    },
    walletsPage,
    feesPage,
  ],
};
