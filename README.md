<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/akronim26/eros-markets/main/docs/assets/eros-mark-on-dark.svg">
    <img src="https://raw.githubusercontent.com/akronim26/eros-markets/main/docs/assets/eros-mark-on-light.svg" alt="Eros Markets logo" width="104" height="104">
  </picture>
</p>

<h1 align="center">Eros Markets</h1>

<p align="center">Long or short real-world event outcomes. Trade on Solana.</p>

<p align="center">
  <a href="https://eros-devnet.koreacentral.cloudapp.azure.com">Live on devnet</a> &middot;
  <a href="#key-features">Features</a> &middot;
  <a href="#architecture--user-flow">Architecture</a> &middot;
  <a href="#-quick-start">Quick start</a>
</p>

## Introduction

Eros Markets lets you trade real-world events with leverage on Solana. You go long or short on an event's YES price through an on-chain order book, and when the event resolves, your position settles against what actually happened.

Here's the problem we kept running into. A YES token pays 1 USDC if the event happens and nothing if it doesn't, so its price is basically the market's probability. Trading that with leverage works fine while the question is still open. But at resolution the price doesn't drift to 0 or 1, it jumps there in a single slot. No liquidator can get in front of that, and a leveraged trader on the wrong side simply can't cover the loss.

So we built around two rules. First, leverage has to come down to `1x` before the jump. Second, whatever losses are still left have to be covered by a reserve that's funded up front. The order book, the margin engine, the reserve and the payouts all live on-chain, in Solana programs.

We use **Polymarket as an outside price reference**. Trades don't go to Polymarket and we don't borrow its liquidity. Orders match on Eros, against Eros makers, backed by Eros collateral and reserves. Polymarket just helps us tell what a fair price looks like. For events we list ourselves, YES and NO tokens trade on OpenBook v2, and the perp uses the OpenBook YES price as its reference.

## Key Features

- **The order book is fully on-chain**: `999` price ticks from `0.001` to `0.999`, a small bitmap to find the best price fast, first-in-first-out queues at each price, and a hard cap on how much work one match can do, so every instruction fits Solana's compute limit.
- **Long or short, up to 5×**: that's the ceiling a market can be listed with. How much you can actually open depends on the price, the calibration, your collateral, the reserve and how close the market is to resolving.
- **The reserve covers both outcomes**: at every step we check that the reserve could pay out whether the event ends YES or NO. If both ends are covered, every INVALID price in between is covered too.
- **Margin that knows about the deadline**: margin grows as resolution gets closer and as the chance of a sudden jump goes up. Everything rounds against the trader. If the risk parameters are missing or out of date, the market falls back to 1x instead of guessing.
- **Leverage winds down on a fixed schedule**: 12.5 hours before the scheduled end, new positions must be fully backed. At 12 hours every account must be. In the last hour you can only reduce. Then trading stops. The full-backing check doesn't need a price, so it still works if the price feed goes quiet.
- **Liquidation tries the gentle options first**: we first try to match two accounts that both need closing, then sell into the book. Only if an account's equity has hit zero do we move the whole thing into the reserve. Thin liquidity on its own is never a reason to take someone's account.
- **Settlement doesn't get stuck**: the oracle's halt and settle instructions do a fixed amount of work. Payouts are prepared in small pages afterwards, and each trader claims exactly once.
- **Resolution with an optimistic dispute window**: a Chainlink CRE workflow, or an AI panel reviewed by a human committee, proposes the outcome. Every proposal is a bonded assertion on the Eros optimistic venue and can be disputed before it becomes final.

## Mathematical Foundation

### The EventPerp Model

#### The core Mathematical Concepts

**1. Event prices get more volatile near the end**

$$p_t=\mathbb E[Y\mid\mathcal F_t],\qquad \mathbb E\Big[\sum_k\Delta_k^2\ \Big|\ \mathcal F_t\Big]=p_t(1-p_t)$$

The price is the market's best guess of the outcome, and the total amount it still has to move doesn't shrink as time runs out. A month out, that movement is spread over a month. An hour out, it all has to happen in an hour. That's why a BTC perp can offer the same leverage forever and an event perp can't.

**2. Every account has two possible endings**

With `n` your position in lots and `c` your cash:

$$E_0=c,\qquad E_1=c+1000Q\,n,\qquad E(p)=c+1000\,n\,p_{Wad}$$

`E0` is what you're worth if the event ends NO, `E1` if it ends YES. If both are zero or above, you're fully backed. Checking this doesn't need a price at all.

**3. The reserve has to cover the worst losses on both sides**

Every long has a matching short, so all the money in the market is the reserve plus the traders' balances. Work it through and traders can only be paid more than the market holds if the reserve is smaller than their combined losses. So we check, separately for NO and for YES:

$$R_y\ \ge\ \bar D_y + B\qquad (y=0,1)$$

`R_y` is the reserve's value in outcome `y`, `D̄_y` is the traders' worst-case shortfall, and `B` is what's left in the funding budget. If both endings pass, any INVALID price between them passes too.

**4. The margin formula**

With the chance of an adverse jump `a_adv`, a 1% tolerance `ε`, a liquidation horizon `h` that grows with position size, and your worst-case loss per claim `w` (the price for a long, one minus the price for a short):

$$\epsilon'=\frac{\epsilon-a_{adv}}{1-a_{adv}},\quad k=\sqrt{\frac{1-\epsilon'}{\epsilon'}},\quad \sigma_h=\max\Big(\sqrt{\tfrac{q(1-q)h}{T-t}},\ \sigma_{realized},\ \sigma_{template}\Big)$$

$$MM=\min\big(|x|w,\ |x|(m_{side}+k\sigma_h+s)+\tfrac12\lambda x^2\big),\qquad IM=\min\big(|x|w,\ \max(\gamma MM,\ |x|w/L_{cap})\big)$$

Anything that makes margin bigger rounds up, and anything that makes it smaller rounds down. If the inputs stop making sense (the jump risk is too high, or a number rounds to zero), the engine just asks for full backing. It never divides by your position or your equity, so a zero position can't blow anything up.

**5. Units**

Internally, one unit of cash (`Q`) is one USDC atom times 10¹⁸, kept in 256-bit integers. One lot is 0.001 of a claim and pays exactly `1000·Q` if YES wins, so a fill at tick `t` moves exactly `lots · t · Q`. Deposits and withdrawals still happen in normal 6-decimal USDC (an SPL token). Leftover fractions are never rounded up into money you can withdraw.

**6. What an order is made of**

- **tick**: 1 to 999, and the price is tick / 1000
- **lots**: size in thousandths of a claim, up to 2⁴⁰ lots per position
- **epochs**: version numbers on the market and the account, so an old order can never free up margin that belongs to a newer one
- **expiry slot**: optional; after it, a resting order can no longer fill

## Program Addresses

Solana devnet (genesis `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`), deployed 6 December 2026. One engine program runs every market; each market keeps its order book, trader table and reserve in its own program accounts, so there's no separate program for the book.

- **Engine (vault, order book and risk engine)**: [`H2GrtAMYgZvZGFdK6N5j12f4eAGGegmzb6Z3cxF5fofZ`](https://explorer.solana.com/address/H2GrtAMYgZvZGFdK6N5j12f4eAGGegmzb6Z3cxF5fofZ?cluster=devnet)
- **Oracle (market registry, resolution, bond treasury)**: [`8F6cBj6Zi3okNKK1bo2hn6AAsVyxegwdbdjj4RTojy6v`](https://explorer.solana.com/address/8F6cBj6Zi3okNKK1bo2hn6AAsVyxegwdbdjj4RTojy6v?cluster=devnet)
- **Venue (Eros optimistic dispute venue)**: [`4Jeoq1iswqxDMBARhpb7EUSbrtATx7XATQ5NRYpLiecz`](https://explorer.solana.com/address/4Jeoq1iswqxDMBARhpb7EUSbrtATx7XATQ5NRYpLiecz?cluster=devnet)
- **Native (YES/NO outcome vaults for OpenBook spot books)**: [`9d4sfzyVrx6DkunS8K5uTFpzPiNdrR5r6xGuxvVGdZQ6`](https://explorer.solana.com/address/9d4sfzyVrx6DkunS8K5uTFpzPiNdrR5r6xGuxvVGdZQ6?cluster=devnet)
- **Governance multisig (Squads v4, 2-of-3, 300 s time lock)**: [`J4f8UYPvZqNCkok9QhPDfQs1DWwTFaL4L9Rg2EtqqAyR`](https://explorer.solana.com/address/J4f8UYPvZqNCkok9QhPDfQs1DWwTFaL4L9Rg2EtqqAyR?cluster=devnet)
- **Collateral vault (engine PDA)**: [`6ZjpwweTVJD5T76kkHLvJm7MzZuwWwwbUaFyYPNufNSC`](https://explorer.solana.com/address/6ZjpwweTVJD5T76kkHLvJm7MzZuwWwwbUaFyYPNufNSC?cluster=devnet)
- **Test USDC mint**: [`D4GrX2fARciWGRpoAKKUEkfaW5ia7y6AwbZssnaHo7Lz`](https://explorer.solana.com/address/D4GrX2fARciWGRpoAKKUEkfaW5ia7y6AwbZssnaHo7Lz?cluster=devnet)

### Native market: Seahawks vs Rams (25 Dec 2026)

An Eros-native prediction market: YES/NO tokens trade on OpenBook v2 books, and a perp on the same event uses the OpenBook YES price as its index. Both resolve through the Eros oracle.

- **Perp market account, up to 5× (order book + risk)**: [`6wp4BTghhn55hGXWLsjLbZNWT7viRqN5P2NcG7XSEAWJ`](https://explorer.solana.com/address/6wp4BTghhn55hGXWLsjLbZNWT7viRqN5P2NcG7XSEAWJ?cluster=devnet)
- **Market reserve**: [`HtioBM53KgV7jgwFYYtgkCuNdFX1XwUpv1Jgiw6sLBGG`](https://explorer.solana.com/address/HtioBM53KgV7jgwFYYtgkCuNdFX1XwUpv1Jgiw6sLBGG?cluster=devnet)
- **Outcome vault**: [`CE9KuJQ6s2jXZYKgC5SR9UnxKfWcQABFeq1Svfa5xjQZ`](https://explorer.solana.com/address/CE9KuJQ6s2jXZYKgC5SR9UnxKfWcQABFeq1Svfa5xjQZ?cluster=devnet)
- **YES token mint**: [`AuZs1ZXP6U3KPZkGbq3UARXJjmGPUNosfjytFHo8HAk8`](https://explorer.solana.com/address/AuZs1ZXP6U3KPZkGbq3UARXJjmGPUNosfjytFHo8HAk8?cluster=devnet)
- **NO token mint**: [`ADKBq4KNSXn6kV4FGZtbD3K9ahfijvn1fe47CNFAGPxG`](https://explorer.solana.com/address/ADKBq4KNSXn6kV4FGZtbD3K9ahfijvn1fe47CNFAGPxG?cluster=devnet)
- **OpenBook YES book**: [`44N2p1Zg8SXUrgy4gR2krKgGSThM13rQ6RRszuVwdp3z`](https://explorer.solana.com/address/44N2p1Zg8SXUrgy4gR2krKgGSThM13rQ6RRszuVwdp3z?cluster=devnet)
- **OpenBook NO book**: [`4kbQmvwvMQj8xHWfrsX4h14tgiVM358kPnCBy74fqaX2`](https://explorer.solana.com/address/4kbQmvwvMQj8xHWfrsX4h14tgiVM358kPnCBy74fqaX2?cluster=devnet)

These run on test USDC with made-up risk calibration. Resolution Layer 1 runs on a single simulation node rather than a Chainlink DON, and disputes are decided by the Eros arbiter multisig. Nothing here is production collateral, and mainnet is not deployed.

## Architecture & User Flow

![Eros Markets architecture: external price publication, on-chain execution and risk, collateral, resolution, and indexing](docs/assets/architecture/01-system.svg)

| Layer | What it does |
| --- | --- |
| Programs | `eros-engine` matches orders, checks margin, holds collateral, liquidates and settles; `eros-oracle` lists markets and decides outcomes; `eros-venue` runs bonded assertions and disputes; `eros-native` issues YES/NO tokens for OpenBook |
| Price publisher | Pulls prices from Polymarket or the OpenBook YES book, sanity-checks them and publishes signed observations |
| Resolution services | Chainlink CRE workflow, AI panel, human committee and watchdog that propose and check outcomes |
| Market operators | Keep prices flowing, sample the book, push accounting forward and quote liquidity |
| SDKs and indexer | Generated program clients, read models and finalized event history over GraphQL |
| Trading app | Browse markets, log in with email or a Solana wallet (Phantom, Solflare, Backpack), trade and check your account |

Here's what happens over one market's life, from depositing to claiming your payout:

```mermaid
sequenceDiagram
    participant T as Trader
    participant K as Keeper
    participant E as eros-engine
    participant O as eros-oracle
    Note over T,O: 1 · fund
    T->>E: deposit(atoms) into the collateral vault
    T->>E: allocate(market, atoms): credit cash
    Note over T,O: 2 · trade
    K->>E: submit_observation(): index sample
    T->>E: place_order() / batch()
    E-->>T: fill at the maker's tick, remainder rests
    Note over T,O: 3 · liquidate
    K->>E: liquidate(trader, max lots, max examinations)
    E-->>E: pair close → forced IOC → takeover to reserve
    E-->>K: half the fee to the keeper
    Note over T,O: 4 · resolve
    O->>E: halt(): immutable snapshot
    O->>E: settle(outcome) / settle_invalid()
    K->>E: prepare_snapshot_chunk(), prepare_payout_chunk()
    Note over T,O: 5 · claim
    T->>E: claim_trader()
    E-->>T: USDC sent back to the trader
```

## 🚀 Quick Start

### Prerequisites

Exact pins are in [`solana/TOOLCHAIN.md`](solana/TOOLCHAIN.md):

- Rust 1.96.0 (host; `solana/rust-toolchain.toml`)
- Agave 4.1.2 (`cargo-build-sbf` with platform-tools v1.57, `solana-test-validator`)
- Anchor CLI 1.2.2
- Node.js 24.21.0, Bun 1.3.13 and Python 3 (`.python-version`)
- Git

### Programs

```bash
# Clone the repository
git clone --recursive https://github.com/akronim26/eros-markets.git
cd eros-markets/solana

# Build every program for SBF and regenerate the IDLs
anchor build

# Rust workspace: math kernel, order book, risk engine and every program journey (LiteSVM)
cargo test --workspace
```

### Longer test runs

```bash
# Compute-unit snapshots for every instruction (fails above snapshot + 5% or below 10% headroom)
bash scripts/cu-check.sh

# The whole product on one private validator: programs, markets, services, indexer and the app on http://localhost:3000
python3 scripts/local_stack.py
```

### Frontend

```bash
# The app's local packages are built first, in this order
for p in solana/clients packages/chain packages/solana-tx; do npm ci --prefix $p && npm run build --prefix $p; done
(cd oracle && bun install --frozen-lockfile)
npm ci --prefix frontend
cp frontend/.env.example frontend/.env.local
npm run dev --prefix frontend
```

Then open the URL Next.js prints, usually `http://localhost:3000`. The app talks to our Solana devnet deployment, which it checks against the committed manifest (`frontend/src/config/public-manifest.solana.json`) before reading or writing. To log in, set `NEXT_PUBLIC_PRIVY_APP_ID` in `frontend/.env.local` and allow your local URL in Privy. Without it you can still browse, you just can't sign anything. Keep RPC URLs that contain keys in the server-only `SOLANA_RPC_URL`; the browser reaches them through the app's `/api/solana-rpc` proxy.

The frontend on its own won't start the price publisher, makers, keepers or indexer, and without them there's no market data. The hosted devnet stack is at [eros-devnet.koreacentral.cloudapp.azure.com](https://eros-devnet.koreacentral.cloudapp.azure.com).

### Development Team

- [@0xr10t](https://github.com/0xr10t)
- [@akronim26](https://github.com/akronim26)
- [@YASH-ai-bit](https://github.com/YASH-ai-bit)
- [@xipharis](https://github.com/xipharis)
- [@Okheer](https://github.com/Okheer)

*Built with ❤️ by Eros Markets*
