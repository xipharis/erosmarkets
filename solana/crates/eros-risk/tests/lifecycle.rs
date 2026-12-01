//! CP04 lifecycle workflow, for YES, NO and INVALID: seed the reserve → activate → two traders
//! allocate → a trade through the book → hourly rollovers → wind-down stages at T-12.5h, T-12h
//! (floor sweep) and T-1h (reduce-only) → halt → snapshot chunks → payout chunks → claims, each
//! exactly once, with atoms conserved. Both accounts stay fully backed (no premium), so the
//! payouts are hand arithmetic: one lot pays 1000 atoms at YES.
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
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const T: u64 = T0 + 86_400;
const USDC: u128 = 1_000_000; // atoms

/// Run hourly rollovers until the current epoch contains `at`, then move the clock to `at`.
fn advance(s: &mut Sim, at: u64) {
    while s.m.acct.epoch.end <= at && s.m.acct.epoch.end < T {
        s.host.now = s.m.acct.epoch.end;
        s.roll();
    }
    s.host.now = at;
}

fn stage(s: &mut Sim) -> Stage {
    s.run(|e| e.pricing_context()).unwrap().stage
}

/// Through the trade and the wind-down, to just before T.
fn traded_market() -> Sim {
    let mut s = boot_t(T0, PricingProfile::FastTestnet, 1, 10_000, &[1000, 1000], T);
    let (a, b) = (trader(1), trader(2));
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    // Trader 1 buys 1000 lots at 0.600 from trader 2, both fully backed.
    let ask = s
        .place(&b, order(OrderKind::PostOnly, false, 540, 1000))
        .unwrap();
    assert_ne!(ask, 0);
    s.place(&a, order(OrderKind::Ioc, true, 540, 1000)).unwrap();
    assert_eq!(s.rows[0].acct.value.lots.get(), 1000);

    // T - 12.5 h: new commitments must be exactly backed.
    advance(&mut s, T - 45_000);
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(
        (c.stage, c.full_backing_by_time),
        (Stage::BackingGrace, true)
    );
    // T - 12 h: trading waits for the floor sweep; the first action invalidates resting orders.
    advance(&mut s, T - 43_200);
    assert_eq!(stage(&mut s), Stage::BackingFloor);
    s.feed(T - 43_200, T - 43_140, Q / 2, Q / 2);
    // The risk gate passes (accounting is READY) but the posting itself is closed until the
    // sweep reconciles: `_replaceReservations` -> `_live()` reverts, as on EVM.
    assert_eq!(
        s.place(&b, order(OrderKind::PostOnly, false, 520, 10)),
        Err(RiskError::BadState)
    );
    s.run(|e| e.floor_sweep(32)).unwrap();
    assert!(s.run(|e| Ok(e.floor_reconciled())).unwrap());
    assert_eq!(
        s.m.risk.floor_takeovers, 0,
        "both accounts are fully backed"
    );
    // T - 1 h: reduce-only. A new opening order is refused; a reduction is admitted.
    advance(&mut s, T - 3_600);
    assert_eq!(stage(&mut s), Stage::ReduceOnly);
    s.feed(T - 3_600, T - 3_540, Q / 2, Q / 2);
    s.place(&b, order(OrderKind::PostOnly, false, 520, 10))
        .unwrap();
    s.take_events();
    let mut ro = order(OrderKind::PostOnly, false, 990, 10);
    ro.reduce_only = true;
    assert_ne!(
        s.place(&a, ro).unwrap(),
        0,
        "a long may rest a reduce-only ask"
    );
    s.cancel_all(&a).unwrap();
    s
}

#[test]
fn clock_regression_cannot_reopen_wind_down_stage() {
    let mut s = traded_market();
    assert_eq!(stage(&mut s), Stage::ReduceOnly);
    // The validator clock jumps back two hours; economic time does not (SD-02).
    s.host.now = T - 7_200;
    assert_eq!(stage(&mut s), Stage::ReduceOnly);
    assert_eq!(s.run(|e| Ok(e.clock())).unwrap(), T - 3_540);
}

/// Halt, prepare, finish and claim; returns (trader 1, trader 2) payouts.
fn settle(mut s: Sim, outcome: Option<u8>) -> (u128, u128) {
    let oracle = addr(ORACLE);
    assert_eq!(
        s.run(|e| e.materialize_scheduled_halt()),
        Err(RiskError::ScheduledHaltNotYet)
    );
    s.host.now = T;
    s.run(|e| e.materialize_scheduled_halt()).unwrap();
    assert_eq!(
        s.run(|e| e.phase_and_stage()).unwrap(),
        (ClearingPhase::Halted, Stage::Halted)
    );
    // The snapshot may run before finality.
    assert_eq!(
        s.run(|e| e.prepare_payout_chunk(32)),
        Err(RiskError::OutcomeOrPricePending)
    );
    while !s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done {}
    match outcome {
        Some(y) => {
            assert!(s.run(|e| e.settle(&oracle, y)).unwrap());
            assert!(
                !s.run(|e| e.settle(&oracle, y)).unwrap(),
                "identical repeat"
            );
            assert!(
                s.run(|e| e.settle(&oracle, 1 - y)).is_err(),
                "conflicting outcome"
            );
        }
        None => {
            assert!(s.run(|e| e.settle_invalid(&oracle)).unwrap());
            // The 24 h INDEX window is incomplete: wait for T + 1 h, then the listed 0.5.
            assert_eq!(
                s.run(|e| e.capture_invalid_price()).unwrap(),
                (InvalidReadiness::WaitGrace, false)
            );
            assert_eq!(
                s.run(|e| e.prepare_payout_chunk(32)),
                Err(RiskError::OutcomeOrPricePending)
            );
            s.host.now = T + 3_600;
            assert_eq!(
                s.run(|e| e.capture_invalid_price()).unwrap(),
                (InvalidReadiness::CaptureFallback, true)
            );
            assert_eq!(s.run(|e| e.invalid_price()).unwrap().1, u(Q / 2));
        }
    }
    assert_eq!(
        s.run(|e| e.settle(&addr(0xBAD), 1)),
        Err(RiskError::RiskUnauthorized)
    );
    assert_eq!(
        s.run(|e| Ok(e.claims_status())).unwrap(),
        ClaimsStatus::OracleFinalPreparing
    );
    assert_eq!(
        s.run(|e| e.finish_preparation()),
        Err(RiskError::PreparationIncomplete)
    );
    while !s.run(|e| e.prepare_payout_chunk(1)).unwrap().done {}
    assert!(s.run(|e| e.finish_preparation()).unwrap());
    assert_eq!(
        s.run(|e| Ok(e.claims_status())).unwrap(),
        ClaimsStatus::Claimable
    );
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::ClaimsEnabled { .. })));
    let mut paid = [0u128; 2];
    for (k, out) in paid.iter_mut().enumerate() {
        let who = trader(k as u64 + 1);
        *out = s.run(|e| e.claim_trader(&who)).unwrap().as_u128();
        assert_eq!(s.run(|e| e.claim_trader(&who)), Err(RiskError::BadUnits));
    }
    assert_eq!(s.run(|e| Ok(e.phase())).unwrap(), ClearingPhase::Complete);
    // The LP gets its seed back exactly after the notice period; nothing remains allocated.
    s.run(|e| e.rv_notice(&addr(LP))).unwrap();
    s.host.now += 7 * 86_400;
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))).unwrap(),
        u(10_000 * USDC)
    );
    s.run(|e| e.withdraw_treasury()).unwrap();
    assert_eq!(s.m.acct.allocation_q.get(), u(0));
    s.custody().check();
    (paid[0], paid[1])
}

#[test]
fn yes_pays_the_long_a_thousand_atoms_per_lot() {
    // Trader 1 paid 540,000 atoms for 1000 lots that pay 1,000,000 at YES.
    let (a, b) = settle(traded_market(), Some(1));
    assert_eq!((a, b), (1000 * USDC + 460_000, 1000 * USDC - 460_000));
}

#[test]
fn no_leaves_the_short_its_sale_proceeds() {
    let (a, b) = settle(traded_market(), Some(0));
    assert_eq!((a, b), (1000 * USDC - 540_000, 1000 * USDC + 540_000));
}

#[test]
fn invalid_settles_at_the_disclosed_fallback_price() {
    // At 0.500 each lot is worth 500 atoms: trader 1 is down 40 atoms per lot.
    let (a, b) = settle(traded_market(), None);
    assert_eq!((a, b), (1000 * USDC - 40_000, 1000 * USDC + 40_000));
}
