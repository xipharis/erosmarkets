//! CP04b workflows: funding accrual and its budget stop, account sync, premium posting, the
//! rollover sweep and the next epoch opening. Expected values are hand arithmetic from the
//! FundingMath rules (index += r*dt, flow = OI*|r|*dt, budget-limited) in Q.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::funding::{self, Segment, Tariff};
use eros_math::types::AccountingState;
use eros_risk::{Event, RiskError};
use support::*;

/// 46:40 past an hour, so the first epoch ends 800 s later, at 1_000_800.
const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
const USDC: u128 = 1_000_000 * Q;
const FAR: u64 = u64::MAX / 2;

fn zero_tariff() -> Tariff {
    Tariff::default()
}

/// A long 1000 lots at 0.500 against B; funding enabled; reserve `reserve_q`.
fn market(reserve_q: u128) -> Sim {
    let mut s = Sim::new(4, T0);
    s.run(|e| e.init_storage(&addr(0x777), T0 + 10 * 86_400, false, true))
        .unwrap();
    for k in 0..2u64 {
        s.run(|e| {
            let r = e.register(&addr(0x1001 + k))?;
            e.acct_mut(r).value.cash_q.set(i((1000 * USDC) as i128));
            e.replace_deficits(r)
        })
        .unwrap();
    }
    s.m.acct.reserve.cash_q.set(i(reserve_q as i128));
    s.m.acct.allocation_q.set(u(2000 * USDC + reserve_q));
    s.m.acct.active = 1;
    s.run(|e| e.post_pair(0, 1, 1000, 500, u(0), u(0))).unwrap();
    s.take_events();
    s
}

fn conserved(s: &Sim) {
    let n = s.m.acct.participant_count as usize;
    let mut cash = s.m.acct.reserve.cash_q.get() + s.m.acct.funding_clearing_q.get();
    for r in &s.rows[..n] {
        cash += r.acct.value.cash_q.get();
    }
    assert_eq!(
        cash,
        s.m.acct.allocation_q.get().as_i256(),
        "cash + clearing = allocation"
    );
}

#[test]
fn funding_accrues_settles_on_touch_and_the_rollover_sweep_nets_to_zero() {
    let mut s = market(10_000 * USDC);
    let r = i(1_000_000_000_000_000); // 1e15 Q per lot per second
    s.run(|e| e.open_epoch(r, zero_tariff(), FAR)).unwrap();
    let ep = s.m.acct.epoch;
    assert_eq!(
        (ep.id, ep.start, ep.end, ep.stop, ep.stopped),
        (1, T0, END1, END1, 0)
    );
    // Budget: OI 1000 * 1e15 * 800 s = 8e20 Q (the reserve slack is far larger).
    assert_eq!(s.m.acct.funding_budget_q.get(), u(800 * Q));

    // 100 s later: index 1e17, flow 1e20 Q, all of it owed by the long (the trader payer).
    s.host.now = T0 + 100;
    s.run(|e| e.advance_funding(e.clock(), FAR)).unwrap();
    let a = &s.m.acct;
    assert_eq!(a.funding_f_q.get(), i(100_000_000_000_000_000));
    assert_eq!(a.funding_budget_q.get(), u(700 * Q));
    assert_eq!(a.funding_cushion_q.get(), u(100 * Q));
    assert!(
        matches!(s.take_events().last(), Some(Event::FundingAdvanced { cutoff, stopped: false, .. }) if *cutoff == T0 + 100)
    );

    // The long pays 1000 * 1e17 = 1e20 Q, the short receives it; the cushion is released.
    s.run(|e| e.touch_acct(0, T0 + 100)).unwrap();
    assert_eq!(
        s.rows[0].acct.value.cash_q.get(),
        i((1000 * USDC - 500_000 * Q - 100 * Q) as i128)
    );
    assert_eq!(s.m.acct.funding_cushion_q.get(), u(0));
    conserved(&s);
    s.run(|e| e.touch_acct(1, T0 + 100)).unwrap();
    assert_eq!(s.m.acct.funding_clearing_q.get(), i(0));
    conserved(&s);
    assert_eq!(s.run(|e| e.touch_acct(1, T0 + 99)), Err(RiskError::Stale));

    // To the epoch end: the remaining 700 s exhaust the budget exactly and stop the epoch.
    s.host.now = END1;
    s.run(|e| e.advance_funding(END1, FAR)).unwrap();
    assert_eq!(s.m.acct.funding_f_q.get(), i(800_000_000_000_000_000));
    assert_eq!((s.m.acct.epoch.stopped, s.m.acct.epoch.stop), (1, END1));
    assert_eq!(s.m.acct.funding_budget_q.get(), u(0));

    // Rollover sweep (state as `_beginRollover` leaves it), one account per page.
    s.m.acct.set_work(AccountingState::RolloverSweep);
    s.m.acct.generation += 1;
    s.m.acct.market_order_epoch += 1;
    s.m.acct.sweep_cutoff = END1;
    s.m.acct.cursor = 0;
    s.m.acct.sweep_count = 2;
    assert_eq!(
        s.run(|e| e.finish_rollover_acct(i(0), zero_tariff(), FAR)),
        Err(RiskError::BadState)
    );
    assert_eq!(s.run(|e| e.roll_page(0)), Err(RiskError::BadState));
    assert_eq!(s.run(|e| e.roll_page(33)), Err(RiskError::BadState));
    assert!(!s.run(|e| e.roll_page(1)).unwrap());
    assert!(s.run(|e| e.roll_page(1)).unwrap());
    // 7e20 more Q moved from the long to the short; both segments restart from zero.
    assert_eq!(
        s.rows[0].acct.value.cash_q.get(),
        i((1000 * USDC - 500_000 * Q - 800 * Q) as i128)
    );
    assert_eq!(
        s.rows[1].acct.value.cash_q.get(),
        i((1000 * USDC + 500_000 * Q + 800 * Q) as i128)
    );
    for k in 0..2 {
        let a = &s.rows[k].acct;
        assert_eq!(
            (
                a.segment_start,
                a.segment_posted.get(),
                a.premium_paid.get()
            ),
            (0, u(0), u(0))
        );
        assert_eq!(a.order_epoch, 2, "old market order epoch dropped on touch");
    }
    conserved(&s);
    let ev = s.take_events();
    assert!(matches!(
        ev.last(),
        Some(Event::SweepProgress {
            kind: 1,
            generation: 1,
            cursor: 2,
            count: 2
        })
    ));

    // Next epoch: rate 0 disables funding at once.
    s.run(|e| e.finish_rollover_acct(i(0), zero_tariff(), FAR))
        .unwrap();
    let ep = s.m.acct.epoch;
    assert_eq!(
        (ep.id, ep.start, ep.end, ep.stop, ep.stopped),
        (2, END1, END1 + 3600, END1, 1)
    );
    assert_eq!(s.m.acct.work(), AccountingState::Ready);
}

#[test]
fn a_thin_reserve_caps_the_funding_budget_and_the_epoch_stops_when_it_runs_out() {
    // Reserve 3e20 Q: the funding budget is limited to the reserve's slack.
    let mut s = market(300 * Q);
    s.run(|e| e.open_epoch(i(1_000_000_000_000_000), zero_tariff(), FAR))
        .unwrap();
    assert_eq!(s.m.acct.funding_budget_q.get(), u(300 * Q));
    s.host.now = T0 + 500;
    s.run(|e| e.advance_funding(e.clock(), FAR)).unwrap();
    // Only 300 s were affordable: the epoch stops at T0 + 300, not at the call time.
    let ep = s.m.acct.epoch;
    assert_eq!((ep.last, ep.stop, ep.stopped), (T0 + 300, T0 + 300, 1));
    let f = s.m.acct.funding_f_q.get();
    s.host.now = T0 + 700;
    s.run(|e| e.advance_funding(e.clock(), FAR)).unwrap();
    assert_eq!(
        s.m.acct.funding_f_q.get(),
        f,
        "a stopped epoch accrues nothing more"
    );
    // Funding stops at the last fresh second, never past it.
    let mut s = market(10_000 * USDC);
    s.run(|e| e.open_epoch(i(1_000_000_000_000_000), zero_tariff(), FAR))
        .unwrap();
    s.host.now = T0 + 400;
    s.run(|e| e.advance_funding(e.clock(), T0 + 250)).unwrap();
    assert_eq!((s.m.acct.epoch.last, s.m.acct.epoch.stopped), (T0 + 250, 1));
}

#[test]
fn funding_accrual_never_negative_under_clock_regression() {
    let mut s = market(10_000 * USDC);
    s.run(|e| e.open_epoch(i(1_000_000_000_000_000), zero_tariff(), FAR))
        .unwrap();
    s.host.now = T0 + 200;
    s.run(|e| e.advance_funding(e.clock(), FAR)).unwrap();
    let (f, last) = (s.m.acct.funding_f_q.get(), s.m.acct.epoch.last);
    // The validator clock goes back 150 s: economic time stays at T0 + 200 (SD-02).
    s.host.now = T0 + 50;
    let at = s.run(|e| {
        e.advance_funding(e.clock(), FAR)?;
        Ok(e.clock())
    });
    assert_eq!(at.unwrap(), T0 + 200);
    assert_eq!((s.m.acct.funding_f_q.get(), s.m.acct.epoch.last), (f, last));
    // Even an explicit earlier `until` never moves accrual backwards.
    s.run(|e| e.advance_funding(T0 + 10, FAR)).unwrap();
    assert_eq!(s.m.acct.funding_f_q.get(), f);
}

#[test]
fn premium_posts_only_the_increment_and_moves_exactly_to_the_reserve() {
    let mut s = market(10_000 * USDC);
    // Hazards of 1% a day on each side, load 1.
    let tariff = Tariff {
        hazard0_wad_per_day: u(Q / 100),
        hazard1_wad_per_day: u(Q / 100),
        load_wad: u(Q),
    };
    s.run(|e| e.open_epoch(i(0), tariff, FAR)).unwrap();
    // Make the long leveraged: its NO endpoint is short by 2e23 Q (premium is charged on the
    // under-backed endpoint). The moved cash goes to the reserve, so the ledger still balances.
    let old = s.rows[0].acct.value.cash_q.get();
    let lev = i(-200_000 * Q as i128);
    s.rows[0].acct.value.cash_q.set(lev);
    s.m.acct
        .reserve
        .cash_q
        .set(s.m.acct.reserve.cash_q.get() + (old - lev));
    s.run(|e| e.replace_deficits(0)).unwrap();
    // The long's segment starts at the epoch start with its current cash as principal.
    let principal = s.rows[0].acct.value.cash_q.get();
    s.rows[0].acct.segment_cash.set(principal);
    s.rows[0].acct.segment_start = T0;
    let seg = Segment {
        principal_cash_q: principal,
        lots: 1000,
        rate_q_per_lot_sec: i(0),
        start: T0,
        funding_stop: T0,
        surcharge_until: 0,
    };
    let at = |t| funding::cumulative(&seg, &tariff, t).unwrap();
    let reserve0 = s.m.acct.reserve.cash_q.get();
    s.run(|e| e.touch_acct(0, T0 + 300)).unwrap();
    s.run(|e| e.touch_acct(0, T0 + 700)).unwrap();
    let a = &s.rows[0].acct;
    assert!(at(T0 + 700) > u(0));
    assert_eq!(
        a.premium_paid.get(),
        at(T0 + 700),
        "two postings sum to one cumulative charge"
    );
    assert_eq!(a.segment_posted.get(), at(T0 + 700));
    assert_eq!(a.value.cash_q.get(), principal - at(T0 + 700).as_i256());
    assert_eq!(
        s.m.acct.reserve.cash_q.get(),
        reserve0 + at(T0 + 700).as_i256()
    );
    let ev = s.take_events();
    let charged: Vec<_> = ev
        .iter()
        .filter_map(|x| match x {
            Event::AccountSynced { premium_q, .. } => Some(*premium_q),
            _ => None,
        })
        .collect();
    assert_eq!(charged, vec![at(T0 + 300), at(T0 + 700) - at(T0 + 300)]);
    // A touch at the same cutoff charges nothing.
    s.run(|e| e.touch_acct(0, T0 + 700)).unwrap();
    assert_eq!(s.rows[0].acct.premium_paid.get(), at(T0 + 700));
    conserved(&s);
}

#[test]
fn a_segment_restart_that_raises_a_principal_deficit_earns_the_six_hour_surcharge() {
    let mut s = market(10_000 * USDC);
    // Cash that exactly backs the long's NO endpoint, then a smaller cash: a new NO deficit.
    let (b0, b1) = s.run(|e| e.principal_deficits(0)).unwrap();
    assert_eq!((b0, b1), (u(0), u(0)));
    s.run(|e| e.restart_segment(0, T0 + 10, b0, b1)).unwrap();
    assert_eq!(s.rows[0].acct.surcharge_until, 0, "no deficit raised");
    s.rows[0].acct.value.cash_q.set(i(-(Q as i128)));
    s.run(|e| e.restart_segment(0, T0 + 20, b0, b1)).unwrap();
    let a = &s.rows[0].acct;
    assert_eq!(a.surcharge_until, T0 + 20 + 6 * 3600);
    assert_eq!(
        (
            a.segment_cash.get(),
            a.segment_start,
            a.segment_posted.get()
        ),
        (i(-(Q as i128)), T0 + 20, u(0))
    );
}

#[test]
fn epochs_open_only_from_a_clean_ready_state_with_bounded_inputs() {
    let mut s = market(10_000 * USDC);
    s.m.acct.funding_cushion_q.set(u(1));
    assert_eq!(
        s.run(|e| e.open_epoch(i(0), zero_tariff(), FAR)),
        Err(RiskError::BadState)
    );
    s.m.acct.funding_cushion_q.set(u(0));
    s.m.acct.funding_feature_enabled = 0;
    assert_eq!(
        s.run(|e| e.open_epoch(i(1), zero_tariff(), FAR)),
        Err(RiskError::Rejected)
    );
    s.m.acct.funding_feature_enabled = 1;
    assert_eq!(
        s.run(|e| e.open_epoch(i(Q as i128 + 1), zero_tariff(), FAR)),
        Err(RiskError::BadUnits)
    );
    let bad = Tariff {
        load_wad: u(Q + 1),
        ..Tariff::default()
    };
    assert_eq!(
        s.run(|e| e.open_epoch(i(0), bad, FAR)),
        Err(RiskError::BadUnits)
    );
    // A stale index at the opening disables funding for the whole epoch.
    s.run(|e| e.open_epoch(i(1_000_000_000_000_000), zero_tariff(), T0 - 1))
        .unwrap();
    assert_eq!(
        (s.m.acct.epoch.stopped, s.m.acct.funding_budget_q.get()),
        (1, u(0))
    );
    // The last epoch ends at T, not on the hour after it.
    let mut s = market(10_000 * USDC);
    s.m.acct.scheduled_t = T0 + 500;
    s.run(|e| e.open_epoch(i(0), zero_tariff(), FAR)).unwrap();
    assert_eq!(s.m.acct.epoch.end, T0 + 500);
    s.host.now = T0 + 500;
    s.m.acct.epoch.stopped = 1;
    assert_eq!(
        s.run(|e| e.open_epoch(i(0), zero_tariff(), FAR)),
        Err(RiskError::BadState)
    );
}
