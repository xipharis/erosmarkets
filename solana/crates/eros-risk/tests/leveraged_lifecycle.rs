//! CP04 leveraged lifecycle workflow (audit fix), for YES, NO and INVALID: seed the reserve →
//! activate → four traders allocate → a leveraged long and a leveraged short trade through the
//! book → hourly epochs in which funding (perp above index, so the long pays) and premium (both
//! accounts are under-backed) accrue and are swept by the rollovers → the traders top up before
//! the backing floor → wind-down stages at T−12.5 h, T−12 h (floor sweep, funding frozen) and
//! T−1 h (reduce-only) → halt → snapshot chunks → payout chunks → each trader claims exactly once.
//! Atoms and Q are conserved at every step.
//!
//! The economic trace (allocations, the fill, every epoch opening with the mark and index the
//! engine priced it from, every account sync with its funding and premium, takeovers, and the
//! final claims), each stamped with the clock of the instruction that emitted it, is committed in `vectors/leveraged_lifecycle.json`. The Python reference
//! replays it with its own funding, premium, ledger and settlement modules
//! (`solana/scripts/check_lifecycle_reference.py`, run in CI) and must arrive at the same
//! numbers: every funding payment and premium charge, each epoch's rate and budget, and each
//! trader's payout for YES, NO and INVALID. This test checks that the engine still produces
//! exactly that committed trace; `EROS_WRITE_VECTORS=1` rewrites it (then rerun the reference).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::OrderKind;
use eros_math::lifecycle::{ClaimsStatus, InvalidReadiness};
use eros_math::pricing::PricingProfile;
use eros_math::types::{ClearingPhase, Stage};
use eros_risk::pod::U256s;
use eros_risk::{Event, RiskError};
use serde_json::{json, Value};
use std::path::PathBuf;
use support::*;

const T0: u64 = 1_000_000;
/// 46:40 past an hour, so the first epoch ends at 1_000_800 and later ones on the hour.
const END1: u64 = 1_000_800;
/// Scheduled resolution 48 hours after the first epoch ends (closer than about a day and a
/// half, the 5x profile's horizon term admits no leverage at all).
const T: u64 = END1 + 48 * 3600;
const USDC: u128 = 1_000_000; // atoms
const SEED_USDC: u128 = 100_000;
const BALANCES: [u128; 4] = [1_000, 1_000, 1_000_000, 1_000_000];
const TOP_UP_USDC: u128 = 3_000;
/// Index 0.500, book around 0.520: the mark sits above the index, so longs pay funding.
const INDEX: u128 = Q / 2;
const PERP: u128 = 520 * Q / 1000;

fn hex(a: &[u8; 32]) -> String {
    a.iter().map(|b| format!("{b:02x}")).collect()
}

fn who(a: &eros_risk::pod::Addr) -> Value {
    for k in 1..=BALANCES.len() as u64 {
        if *a == trader(k) {
            return json!(format!("trader{k}"));
        }
    }
    if *a == addr(LP) {
        return json!("lp");
    }
    json!(hex(a))
}

/// The economic events, in order, as the reference replays them.
fn record(out: &mut Vec<Value>, events: Vec<Event>, at: u64) {
    for e in events {
        let v = match e {
            Event::CashAllocated { owner, atoms, .. } => json!({
                "kind": "allocate", "who": who(&owner), "atoms": atoms.to_string()
            }),
            Event::PairedPosting {
                buyer,
                seller,
                lots,
                tick,
                fees_q,
            } => json!({
                "kind": "fill", "buyer": who(&buyer), "seller": who(&seller),
                "lots": lots, "tick": tick, "fees_q": fees_q.to_string()
            }),
            Event::EpochOpened {
                epoch,
                start,
                end,
                rate_q_per_lot_sec,
                budget_q,
            } => json!({
                "kind": "epoch", "epoch": epoch, "start": start, "end": end,
                "rate": rate_q_per_lot_sec.to_string(), "budget_q": budget_q.to_string()
            }),
            Event::AccountSynced {
                owner,
                funding_payment_q,
                premium_q,
                cutoff,
            } => json!({
                "kind": "sync", "who": who(&owner), "funding_q": funding_payment_q.to_string(),
                "premium_q": premium_q.to_string(), "cutoff": cutoff
            }),
            Event::AccountTakenOver {
                owner,
                lots,
                cash_q,
                cutoff,
            } => json!({
                "kind": "takeover", "who": who(&owner), "lots": lots.to_string(),
                "cash_q": cash_q.to_string(), "cutoff": cutoff
            }),
            _ => continue,
        };
        let mut v = v;
        v["at"] = json!(at);
        out.push(v);
    }
}

struct Run {
    s: Sim,
    trace: Vec<Value>,
}

impl Run {
    fn flush(&mut self) {
        let ev = self.s.take_events();
        record(&mut self.trace, ev, self.s.host.now);
    }

    /// Before an epoch opening: the mark and index the rate is priced from.
    fn note_prices(&mut self) {
        let c = self.s.run(|e| e.pricing_context()).unwrap();
        self.trace.push(json!({
            "kind": "prices", "at": self.s.host.now,
            "mark_wad": c.mark_wad.to_string(), "index_wad": c.index_wad.to_string(),
        }));
    }

    fn roll(&mut self) {
        self.flush();
        self.s.run(|e| e.begin_rollover()).unwrap();
        while !self.s.run(|e| e.roll_page(32)).unwrap() {}
        self.flush();
        self.note_prices();
        self.s.run(|e| e.finish_rollover()).unwrap();
        self.flush();
        self.conserved();
    }

    /// Feed index and book every 10 s and run each rollover that falls due, up to `to`.
    fn advance(&mut self, to: u64) {
        loop {
            let end = self.s.m.acct.epoch.end;
            let from = self.s.host.now + 10;
            if end <= to && end < T {
                if from <= end {
                    self.s.feed(from, end, INDEX, PERP);
                }
                self.s.host.now = end;
                self.roll();
            } else {
                if from <= to {
                    self.s.feed(from, to, INDEX, PERP);
                }
                self.s.host.now = to;
                break;
            }
        }
        self.flush();
    }

    /// Market Q and lots are conserved, and the vault's custody identity holds.
    fn conserved(&mut self) {
        let a = &self.s.m.acct;
        let n = a.participant_count as usize;
        let mut cash = a.reserve.cash_q.get()
            + a.funding_clearing_q.get()
            + a.protocol_fee_q.get().as_i256()
            + a.keeper_payable_q.get().as_i256();
        let mut lots = a.reserve.lots.get();
        for r in &self.s.rows[..n] {
            cash += r.acct.value.cash_q.get();
            lots += r.acct.value.lots.get();
        }
        assert_eq!(cash, a.allocation_q.get().as_i256(), "Q conserved");
        assert_eq!(lots, 0, "lots net to zero");
        let (s0, s1) = self.s.run(|e| e.coverage_slacks()).unwrap();
        assert!(s0 >= i(0) && s1 >= i(0), "coverage");
        self.s.custody_check();
    }

    fn stage(&mut self) -> Stage {
        self.s.run(|e| e.pricing_context()).unwrap().stage
    }
}

fn traded_market() -> Run {
    let mut s = Sim::new(BALANCES.len() + 4, T0);
    s.m.price.profile = PricingProfile::FastTestnet as u8;
    let mut l = listing(T0);
    l.scheduled_t = T;
    l.deployment_cap_x = U256s::of(u(5));
    l.funding_enabled = 1;
    s.run(|e| {
        e.init_storage(&addr(TREASURY), T, false, true)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.m.cfg.market_key = MARKET;
        e.init_market(&l, &profile(5, true))
    })
    .unwrap();
    s.custody();
    let mut r = Run {
        s,
        trace: Vec::new(),
    };
    r.s.deposit_and_allocate(&addr(LP), SEED_USDC * USDC);
    r.s.run(|e| e.on_reserve_allocate(&addr(LP), u(SEED_USDC * USDC)))
        .unwrap();
    r.trace
        .push(json!({"kind": "seed", "atoms": (SEED_USDC * USDC).to_string()}));
    for (k, x) in BALANCES.iter().enumerate() {
        let w = trader(k as u64 + 1);
        r.s.deposit_and_allocate(&w, x * USDC);
        r.s.run(|e| e.on_allocate(&w, u(x * USDC)).map(|_| ()))
            .unwrap();
    }
    r.s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    r.s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    r.flush();
    // Normal pricing and the calibrated 5x profile from the epoch that opens at END1.
    r.s.feed(T0, T0 + 60, INDEX, PERP);
    r.s.run(|e| e.activate_pricing_core()).unwrap();
    r.s.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
        .unwrap();
    r.s.feed(T0 + 70, END1, INDEX, PERP);
    r.s.host.now = END1;
    r.roll();
    r.advance(END1 + 120);
    // Traders 3 and 4 make a deep market, 0.520 bid / 0.521 ask. Trader 1 lifts the ask and
    // trader 2 hits the bid, each for as much as admission allows: a leveraged long and a
    // leveraged short, each with 1000 USDC against a position worth more than that at its
    // losing endpoint.
    r.s.place(
        &trader(3),
        order(OrderKind::PostOnly, false, 521, 20_000_000),
    )
    .unwrap();
    r.s.place(
        &trader(4),
        order(OrderKind::PostOnly, true, 520, 20_000_000),
    )
    .unwrap();
    r.s.place(&trader(1), order(OrderKind::Ioc, true, 521, 20_000_000))
        .unwrap();
    r.s.place(&trader(2), order(OrderKind::Ioc, false, 520, 20_000_000))
        .unwrap();
    r.s.cancel_all(&trader(3)).unwrap();
    r.s.cancel_all(&trader(4)).unwrap();
    r.flush();
    let (long, short) = (
        r.s.rows[0].acct.value.lots.get(),
        r.s.rows[1].acct.value.lots.get(),
    );
    // 1000 USDC buys 1,919,385 lots at 0.521 fully backed (NO endpoint), and backs a short of
    // 2,083,333 lots at 0.520 (YES endpoint).
    assert!(long > 1_919_385, "a leveraged long: {long} lots");
    assert!(-short > 2_083_333, "a leveraged short: {short} lots");
    r.conserved();

    // Three hours of funding and premium, rolled hourly.
    r.advance(END1 + 3 * 3600 + 600);
    // Both traders top up enough to be fully backed before the backing floor.
    for k in 1..=2u64 {
        let w = trader(k);
        r.s.deposit_and_allocate(&w, TOP_UP_USDC * USDC);
        r.s.run(|e| e.on_allocate(&w, u(TOP_UP_USDC * USDC)).map(|_| ()))
            .unwrap();
    }
    r.flush();
    r.conserved();

    // T − 12.5 h: new commitments must be exactly backed.
    r.advance(T - 45_000);
    let c = r.s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(
        (c.stage, c.full_backing_by_time),
        (Stage::BackingGrace, true)
    );
    // T − 12 h: the floor sweep; both accounts are backed, so nobody is taken over.
    r.advance(T - 43_200);
    assert_eq!(r.stage(), Stage::BackingFloor);
    r.s.feed(T - 43_200, T - 43_140, INDEX, PERP);
    r.s.run(|e| e.floor_sweep(32)).unwrap();
    assert!(r.s.run(|e| Ok(e.floor_reconciled())).unwrap());
    assert_eq!(r.s.m.risk.floor_takeovers, 0);
    r.flush();
    r.conserved();
    // T − 1 h: reduce-only. An opening order is refused; a reduction may rest.
    r.advance(T - 3_600);
    assert_eq!(r.stage(), Stage::ReduceOnly);
    r.s.feed(T - 3_600, T - 3_540, INDEX, PERP);
    assert!(r
        .s
        .place(&trader(3), order(OrderKind::PostOnly, true, 400, 10))
        .map_or(true, |id| id == 0));
    let mut ro = order(OrderKind::PostOnly, false, 990, 10);
    ro.reduce_only = true;
    assert_ne!(r.s.place(&trader(1), ro).unwrap(), 0);
    r.s.cancel_all(&trader(1)).unwrap();
    r.flush();
    r.conserved();
    r
}

/// Halt, prepare, finish and claim; returns each trader's payout in atoms.
fn settle(mut r: Run, outcome: Option<u8>) -> (Vec<u128>, Vec<Value>) {
    let oracle = addr(ORACLE);
    r.s.host.now = T;
    r.s.run(|e| e.materialize_scheduled_halt()).unwrap();
    assert_eq!(
        r.s.run(|e| e.phase_and_stage()).unwrap(),
        (ClearingPhase::Halted, Stage::Halted)
    );
    while !r.s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done {}
    r.flush();
    match outcome {
        Some(y) => assert!(r.s.run(|e| e.settle(&oracle, y)).unwrap()),
        None => {
            assert!(r.s.run(|e| e.settle_invalid(&oracle)).unwrap());
            r.s.host.now = T + 3_600;
            assert_eq!(
                r.s.run(|e| e.capture_invalid_price()).unwrap(),
                (InvalidReadiness::CaptureFallback, true)
            );
        }
    }
    assert_eq!(
        r.s.run(|e| e.finish_preparation()),
        Err(RiskError::PreparationIncomplete)
    );
    while !r.s.run(|e| e.prepare_payout_chunk(1)).unwrap().done {}
    assert!(r.s.run(|e| e.finish_preparation()).unwrap());
    assert_eq!(
        r.s.run(|e| Ok(e.claims_status())).unwrap(),
        ClaimsStatus::Claimable
    );
    r.flush();
    let mut paid = Vec::new();
    for k in 1..=BALANCES.len() as u64 {
        let w = trader(k);
        let atoms = r.s.run(|e| e.claim_trader(&w)).unwrap();
        assert_eq!(r.s.run(|e| e.claim_trader(&w)), Err(RiskError::BadUnits));
        paid.push(atoms.as_u128());
    }
    assert_eq!(r.s.run(|e| Ok(e.phase())).unwrap(), ClearingPhase::Complete);
    r.s.run(|e| e.rv_notice(&addr(LP))).unwrap();
    r.s.host.now += 7 * 86_400;
    let lp = r.s.run(|e| e.redeem_reserve(&addr(LP))).unwrap();
    r.s.run(|e| e.withdraw_treasury()).unwrap();
    r.s.custody_check();
    r.flush();
    let settled = json!({
        "outcome": outcome.map_or(json!("invalid"), |y| json!(y)),
        "events": r.trace,
        "trader_atoms": paid.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
        "lp_atoms": lp.to_string(),
        "treasury_claim_atoms": r.s.m.settle.treasury_claim_atoms.get().to_string(),
    });
    (paid, vec![settled])
}

fn vector_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors/leveraged_lifecycle.json")
}

#[test]
fn leveraged_lifecycle_matches_the_committed_reference_trace() {
    let r = traded_market();
    let script = r.trace.clone();
    let mut outcomes = Vec::new();
    let mut payouts = Vec::new();
    for outcome in [Some(1u8), Some(0), None] {
        let (paid, settled) = settle(
            Run {
                s: r.s.clone(),
                trace: Vec::new(),
            },
            outcome,
        );
        payouts.push(paid);
        outcomes.extend(settled);
    }
    let got = json!({
        "constants": {
            "T": T, "seed_atoms": (SEED_USDC * USDC).to_string(),
            "hazard0_wad_per_day": (Q / 10_000).to_string(),
            "hazard1_wad_per_day": (Q / 10_000).to_string(),
            "load_wad": Q.to_string(),
            "fallback_price_wad": (Q / 2).to_string(),
        },
        "script": script,
        "settlements": outcomes,
    });
    if std::env::var("EROS_WRITE_VECTORS").is_ok() {
        std::fs::write(
            vector_path(),
            serde_json::to_string_pretty(&got).unwrap() + "\n",
        )
        .unwrap();
    }
    let want: Value =
        serde_json::from_str(&std::fs::read_to_string(vector_path()).unwrap()).unwrap();
    assert_eq!(got["script"], want["script"], "engine trace changed");
    assert_eq!(got["settlements"], want["settlements"], "payouts changed");
    // The reference's own verdict is recorded next to the trace by the checker.
    assert_eq!(
        want["reference"]["verdict"], "match",
        "run solana/scripts/check_lifecycle_reference.py --write"
    );
    // Independent of the reference: the long is paid more at YES, the short more at NO.
    assert!(payouts[0][0] > payouts[1][0] && payouts[1][1] > payouts[0][1]);
}
