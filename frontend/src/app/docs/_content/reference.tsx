import Link from "next/link";
import { chainCopy } from "@/config/chain";
import { Table, type DocGroup } from "./kit";
import * as s from "./solana/sections";
import { contractsPage, faqExtra, glossaryTerms } from "./solana/pages";

export const reference: DocGroup = {
  title: "Reference",
  pages: [
    {
      slug: "units",
      title: "Units",
      summary: "Protocol units, integer arithmetic and numeric limits.",
      sections: [
        { id: "units", title: "Units", body: <Table rows={[
          ["Unit", "Size", "Used for"],
          ["Claim", "Pays 1 tUSDC on YES, 0 on NO", "Position sizes"],
          ["Lot", "0.001 claim", "Minimum order and position increment"],
          ["Tick", "0.001 of price, from 1 (0.001) to 999 (0.999)", "Prices"],
          ["Atom", "0.000001 tUSDC (6 decimals)", "Deposits and withdrawals"],
          ["Q", "One atom × 10¹⁸", "Internal cash inside a market"],
        ]} /> },
        { id: "maths", title: "Arithmetic", body: <>
          <p>All amounts are integers; no floating-point arithmetic is used. A fill of L lots at tick t moves exactly L × t atoms of cash between the two sides, and one lot pays exactly 1,000 atoms (0.001 tUSDC) if YES wins.</p>
          <p>Internal cash is tracked in Q, 10¹⁸ times finer than an atom, to preserve precision in funding and premium. Fractional remainders are never rounded up into withdrawable collateral, and all risk calculations round against the trader.</p>
        </> },
        { id: "limits", title: "Limits", body: <ul>
          <li>Prices: 0.001 to 0.999, in steps of 0.001.</li>
          <li>Position size: up to 2⁴⁰ lots.</li>
          <li>Order book: 999 price levels with first-in-first-out priority and a bounded number of fills per order.</li>
          <li>Each market has a maximum number of participating accounts.</li>
        </ul> },
        { id: "formatting", title: "Display conventions", body: s.displayConventions },
      ],
    },
    contractsPage,
    {
      slug: "glossary",
      title: "Glossary",
      summary: "Definitions of terms used throughout the protocol and interface.",
      sections: [
        { id: "terms", title: "Terms", body: glossaryTerms },
      ],
    },
    {
      slug: "faq",
      title: "Troubleshooting",
      summary: "Common questions and issues, and how to resolve them.",
      sections: [
        { id: "max-loss", title: "Maximum loss", body: <p>The maximum loss in a market is the collateral allocated to it. Losses beyond that amount are absorbed by the reserve; an account can never owe a debt.</p> },
        { id: "collateral-value", title: "Collateral value", body: <p>The current deployment runs on {chainCopy.network}. tUSDC is a test token with no monetary value. See <Link href="/terms">Terms of use</Link>.</p> },
        { id: "no-price", title: "Mark or index unavailable", body: <p>The market is most likely resuming after inactivity. Reference prices typically arrive within one to two minutes, and the mark requires a further minute of book samples. See <Link href="/docs/terminal#waking">Market wake-up</Link>.</p> },
        { id: "leverage-low", title: "Leverage below 5×", body: <p>5× is a ceiling. Available leverage decreases with time to resolution, position size and reserve capacity, and is 1× during bootstrap and from T − 12h 30m. See <Link href="/docs/leverage#caps">Leverage caps</Link>.</p> },
        { id: "rejected", title: "Order rejected", body: s.faqRejected },
        { id: "not-filled", title: "Transaction confirmed without a fill", body: <p>A confirmed transaction indicates submission, not execution. Limit orders may be resting in Open orders; IOC orders may have found no liquidity at the limit price.</p> },
        { id: "release", title: "Collateral release unavailable", body: <p>Release requires a fresh index, including for flat accounts, and is paused during epoch rollover. Leveraged accounts may release only collateral in excess of initial margin. Free vault balance can always be withdrawn.</p> },
        { id: "funding-stuck", title: "Incomplete funding sequence", body: <p>Each funding step is a separate transaction, and confirmed steps are listed with explorer links. Collateral that was deposited but not allocated remains in the free vault and is used first on retry.</p> },
        { id: "gas", title: "Insufficient SOL", body: s.faqSol },
        { id: "history", title: "History unavailable", body: <p>History is served by an indexer. When the indexer is unavailable, history and history-based P&L are reported as unavailable; current balances and positions continue to be read from the chain.</p> },
        { id: "wrong-wallet", title: "Balances not shown", body: <p>Confirm the selected wallet in the wallet menu. Balances and positions are scoped per address, and switching wallets does not transfer funds.</p> },
        { id: "claimed-final", title: "Outcome final but claims unavailable", body: <p>Claims open after settlement preparation completes, which follows oracle finality. Preparation can be advanced by any user from the Operations panel.</p> },
        { id: "support", title: "Support", body: <p>Contact the Eros Markets team through the channel through which testnet access was provided. Never share a private key or seed phrase.</p> },
        ...faqExtra,
      ],
    },
  ],
};
