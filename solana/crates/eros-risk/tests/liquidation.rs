//! CP04f workflows: a leveraged long pushed below maintenance by an index move is liquidated into
//! real book bids with per-slot lot pacing; thin liquidity alone never authorizes a takeover; a
//! takeover happens only once fresh mark equity is <= 0; a healthy partner is never paired; the
//! backing-floor sweep takes over under-backed accounts and is abandoned by the halt.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::OrderKind;
use eros_math::liquidation::{LiqResult, Mode};
use eros_math::margin::Status;
use eros_math::pricing::PricingProfile;
use eros_math::types::RejectCode;
use eros_risk::liquidation::{FLOOR_ABANDONED_BY_HALT, FLOOR_RECONCILED, FLOOR_SWEEPING};
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;

/// Trader 1 (1000 USDC) takes the largest long the calibrated 5x profile admits at 0.500 from
/// trader 2's deep ask (about 1.25x here: 2,500,000 lots on 1000 USDC).
fn leveraged() -> Sim {
    let mut s = boot(
        T0,
        PricingProfile::FastTestnet,
        5,
        100_000,
        &[1000, 1_000_000, 1_000_000],
    );
    s.leverage_on(T0, END1, Q / 2);
    s.place(
        &trader(2),
        order(OrderKind::PostOnly, false, 500, 20_000_000),
    )
    .unwrap();
    s.place(&trader(1), order(OrderKind::Ioc, true, 500, 20_000_000))
        .unwrap();
    assert!(
        s.rows[0].acct.value.lots.get() > 2_000_000,
        "leveraged long"
    );
    assert!(
        s.rows[0].acct.value.cash_q.get() < i(0),
        "the NO endpoint is short of backing"
    );
    s.take_events();
    s
}

/// Trader 3 makes the market just below `p` (ticks).
fn bids_below(s: &mut Sim, p: u128) {
    for k in 1..=4u128 {
        let tick = u16::try_from(p - 10 * k).unwrap();
        s.place(
            &trader(3),
            order(OrderKind::PostOnly, true, tick, 5_000_000),
        )
        .unwrap();
    }
    s.take_events();
}

/// Lower index and book together by 0.03 every 130 s (never more than 0.10 within 300 s, so the
/// movement restriction stays off) until trader 1 is below maintenance with positive equity
/// (`want_positive`), or until its marked equity is <= 0. Returns the final price in ticks.
fn move_down(s: &mut Sim, want_positive: bool) -> u128 {
    let mut t = s.host.now + 10;
    let mut p = 500u128;
    loop {
        p -= 30;
        assert!(p > 50, "no price reached the target state");
        s.feed(t, t + 120, p * Q / 1000, p * Q / 1000);
        t += 130;
        let a = s.run(|e| e.preview_account(1)).unwrap();
        let hit = if want_positive {
            a.status == Status::BelowMm && a.mark_equity_q > i(0)
        } else {
            a.mark_equity_q <= i(0)
        };
        if hit {
            assert!(!s.run(|e| e.pricing_context()).unwrap().monitor_restricted);
            return p;
        }
    }
}

#[test]
fn a_below_maintenance_long_is_closed_into_the_book_and_pays_the_keeper() {
    let mut s = leveraged();
    let p = move_down(&mut s, true);
    bids_below(&mut s, p);
    let before = s.rows[0].acct.value.lots.get();
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!(r.mode, Mode::Reduce, "price {p}");
    assert!(r.book_lots > 0 && r.paired_lots == 0);
    assert_eq!(
        i128::from(r.book_lots),
        before - s.rows[0].acct.value.lots.get()
    );
    assert!(matches!(
        r.result,
        LiqResult::Done | LiqResult::NeedsMoreWork
    ));
    assert!(
        s.host
            .keeper_q
            .get(&addr(KEEPER))
            .copied()
            .unwrap_or_default()
            > u(0),
        "keeper fee"
    );
    let ev = s.take_events();
    assert!(ev
        .iter()
        .any(|x| matches!(x, Event::BookCloseAttempt { trader: 1, .. })));
    assert!(!ev
        .iter()
        .any(|x| matches!(x, Event::AccountTakenOver { .. })));
    let (s0, s1) = s.run(|e| e.coverage_slacks()).unwrap();
    assert!(s0 >= i(0) && s1 >= i(0));
    s.custody_check();
}

#[test]
fn liquidation_lots_budget_resets_each_slot() {
    let mut s = leveraged();
    let p = move_down(&mut s, true);
    bids_below(&mut s, p);
    s.m.cfg.listing.max_liq_lots_per_slot = 1000;
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!(r.book_lots, 1000, "capped at the slot budget");
    assert_eq!(
        s.run(|e| Ok(e.liquidation_slot_budget())).unwrap(),
        (1000, 0)
    );
    // Same slot: no budget left, no lots, no takeover.
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!((r.book_lots, r.result), (0, LiqResult::NeedsMoreWork));
    // Next slot: the budget is back.
    s.host.slot += 1;
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!(r.book_lots, 1000);
    // A listing with no measured cap disables mark-based book liquidation.
    s.m.cfg.listing.max_liq_lots_per_slot = 0;
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!((r.book_lots, r.result), (0, LiqResult::Disabled));
}

#[test]
fn thin_liquidity_alone_never_authorizes_a_takeover() {
    let mut s = leveraged();
    move_down(&mut s, true);
    let lots = s.rows[0].acct.value.lots.get();
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!(
        (r.mode, r.result, r.book_lots),
        (Mode::Reduce, LiqResult::NeedsMoreWork, 0)
    );
    assert_eq!(
        s.rows[0].acct.value.lots.get(),
        lots,
        "nothing closed, nothing taken over"
    );
    assert_eq!(s.m.acct.reserve.lots.get(), 0);
    // A healthy partner is never paired: it is skipped and the book close still runs.
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 2).unwrap();
    assert_eq!(r.paired_lots, 0);
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::PairSkipped { partner: 2, reason, .. } if *reason == RejectCode::MakerBelowMm as u8)));
    // Bad work budgets are refused outright.
    assert_eq!(
        s.liquidate(&addr(KEEPER), 1, 0, 8, 0).map(|_| ()),
        Err(RiskError::BadWorkBudget)
    );
    assert_eq!(
        s.liquidate(&addr(KEEPER), 1, 1, 65, 0).map(|_| ()),
        Err(RiskError::BadWorkBudget)
    );
}

#[test]
fn nonpositive_fresh_equity_is_taken_over_by_the_reserve() {
    let mut s = leveraged();
    move_down(&mut s, false);
    let lots = s.rows[0].acct.value.lots.get();
    let r = s.liquidate(&addr(KEEPER), 1, u64::MAX / 2, 8, 0).unwrap();
    assert_eq!(
        (r.mode, r.result),
        (Mode::Takeover, LiqResult::TakeoverAuthorized)
    );
    assert_eq!(r.lots_after, i(0));
    assert_eq!(
        s.m.acct.reserve.lots.get(),
        lots,
        "the reserve holds the position"
    );
    assert!(s
        .take_events()
        .iter()
        .any(|x| matches!(x, Event::AccountTakenOver { .. })));
    // A healthy account is not eligible: no cancel, no reward.
    let r = s.liquidate(&addr(KEEPER), 3, 10, 8, 0).unwrap();
    assert_eq!((r.mode, r.result), (Mode::None, LiqResult::NotEligible));
    s.custody_check();
}

#[test]
fn the_floor_sweep_reconciles_once_and_a_halt_abandons_it() {
    let t = T0 + 86_400;
    let mut s = boot_t(T0, PricingProfile::FastTestnet, 1, 0, &[100, 100], t);
    assert_eq!(s.run(|e| e.floor_sweep(32)), Err(RiskError::FloorNotActive));
    // Roll hourly epochs up to the one containing T - 12h.
    while s.m.acct.epoch.end <= t - 43_200 {
        s.host.now = s.m.acct.epoch.end;
        s.roll();
    }
    s.host.now = t - 43_200;
    // Make trader 2 under-backed (a negative NO endpoint) by moving its cash to the reserve.
    let c = s.rows[1].acct.value.cash_q.get();
    s.rows[1].acct.value.cash_q.set(i(-1));
    s.m.acct
        .reserve
        .cash_q
        .set(s.m.acct.reserve.cash_q.get() + c + i(1));
    s.run(|e| e.replace_deficits(1)).unwrap();
    assert_eq!(s.run(|e| e.floor_sweep(0)), Err(RiskError::BadWorkBudget));
    assert_eq!(s.run(|e| e.floor_sweep(1)).unwrap(), FLOOR_SWEEPING);
    let ev = s.take_events();
    assert!(ev
        .iter()
        .any(|x| matches!(x, Event::FloorOrdersInvalidated { .. })));
    assert_eq!(s.run(|e| e.floor_sweep(1)).unwrap(), FLOOR_RECONCILED);
    assert_eq!(
        (s.m.risk.floor_takeovers, s.m.acct.full_backing_reconciled),
        (1, 1)
    );
    assert_eq!(s.rows[1].acct.value.get(), Default::default());
    assert_eq!(
        s.run(|e| e.floor_sweep(1)).unwrap(),
        FLOOR_RECONCILED,
        "idempotent"
    );
    // A sweep still running at the halt is abandoned, never completed by the clock.
    let mut s2 = boot_t(T0, PricingProfile::FastTestnet, 1, 0, &[100, 100, 100], t);
    while s2.m.acct.epoch.end <= t - 43_200 {
        s2.host.now = s2.m.acct.epoch.end;
        s2.roll();
    }
    s2.host.now = t - 43_200;
    assert_eq!(s2.run(|e| e.floor_sweep(1)).unwrap(), FLOOR_SWEEPING);
    s2.host.now = t;
    assert_eq!(
        s2.run(|e| e.floor_sweep(1)).unwrap(),
        FLOOR_ABANDONED_BY_HALT
    );
}

/// `accountRiskView(trader)` for an id that was never registered is the zero view, as on EVM
/// (`_acctAccount` and `_grace[trader]` read as zero), not an error.
#[test]
fn the_risk_view_of_an_unknown_trader_is_the_zero_view() {
    let mut s = boot(
        1_000_000,
        eros_math::pricing::PricingProfile::FastTestnet,
        1,
        10_000,
        &[100],
    );
    s.feed(1_000_000, 1_000_060, Q / 2, Q / 2);
    for id in [0u32, 2, 999] {
        let v = s.run(|e| e.account_risk_view(id)).unwrap();
        assert_eq!(v.trader, id);
        assert_eq!((v.cash_q, v.position_lots), (i(0), i(0)));
        assert_eq!((v.e0_q, v.e1_q), (i(0), i(0)));
        assert!(!v.grace_active);
        assert_eq!(v.grace_ends_at, 0);
        assert_eq!(v.orders, Default::default());
    }
    // The registered trader's view is unaffected.
    assert_eq!(
        s.run(|e| e.account_risk_view(1)).unwrap().cash_q,
        i(100 * 1_000_000 * Q as i128)
    );
}
