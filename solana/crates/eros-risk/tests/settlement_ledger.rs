//! CP04c workflows: halt freeze → snapshot pages → settlement price → payout scan (with the A-I01
//! fee reclassification) → payout allocation into vault claim escrows → reserve preparation →
//! claims, for YES, NO and an INVALID price, with the vault's custody identity checked after every
//! step. Also the backing-floor sweep's takeover of under-backed accounts. Expected payouts are
//! hand arithmetic (atoms; a winning lot pays 1000 atoms).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::funding::Tariff;
use eros_math::types::AccountingState;
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
const T: u64 = T0 + 2 * 86_400;
const FAR: u64 = u64::MAX / 2;
const TREASURY: u64 = 0x777;
const LP: u64 = 0xCAFE;
const A: u64 = 0x1001;
const B: u64 = 0x1002;

/// LP seeds 1000 USDC; A and B allocate 100 USDC each; the market activates; A buys 100,000 lots
/// (100 claims) at 0.400 from B and pays a 1000-atom fee.
fn traded() -> Sim {
    let mut s = Sim::new(4, T0);
    s.run(|e| e.init_storage(&addr(TREASURY), T, false, false))
        .unwrap();
    // `onReserveAllocate` before activation: reserve cash and seed shares.
    s.deposit_and_allocate(&addr(LP), 1_000_000_000);
    s.run(|e| {
        let q = u(1_000_000_000 * Q);
        e.m.acct.allocation_q.set(e.m.acct.allocation_q.get() + q);
        e.m.acct
            .reserve
            .cash_q
            .set(e.m.acct.reserve.cash_q.get() + q.as_i256());
        e.rv_mint_seed(&addr(LP), u(1_000_000_000))
    })
    .unwrap();
    // `onAllocate` before activation.
    for t in [A, B] {
        s.deposit_and_allocate(&addr(t), 100_000_000);
        s.run(|e| {
            let r = e.register(&addr(t))?;
            let q = u(100_000_000 * Q);
            e.acct_mut(r).value.cash_q.set(q.as_i256());
            e.m.acct.allocation_q.set(e.m.acct.allocation_q.get() + q);
            e.replace_deficits(r)
        })
        .unwrap();
    }
    // `_activate`.
    s.run(|e| {
        e.m.acct.active = 1;
        let base = e.m.acct.reserve.cash_q.get().as_u256();
        e.m.acct.reserve_cap_base_q.set(base);
        e.rv_activate()?;
        e.open_epoch(i(0), Tariff::default(), FAR)
    })
    .unwrap();
    s.run(|e| e.post_pair(0, 1, 100_000, 400, u(1000 * Q), u(0)))
        .unwrap();
    s.custody().check();
    s.take_events();
    s
}

/// Freeze at T and run the snapshot in one-account pages.
fn halted() -> Sim {
    let mut s = traded();
    s.host.now = T;
    assert!(s.run(|e| e.freeze(T, FAR)).unwrap());
    assert!(
        !s.run(|e| e.freeze(T, FAR)).unwrap(),
        "the halt is once-only"
    );
    let a = &s.m.acct;
    // The epoch ended before T: accrual stops at the epoch end.
    assert_eq!(
        (
            a.work(),
            a.accrual_cutoff,
            a.economic_halt_at,
            a.halt_recorded_at
        ),
        (AccountingState::HaltSweep, END1, T, T)
    );
    assert_eq!(a.oi_halt_lots.get(), u(100_000));
    assert!(!s.run(|e| e.snapshot_page(1)).unwrap());
    assert!(s.run(|e| e.snapshot_page(1)).unwrap());
    assert!(
        s.run(|e| e.snapshot_page(1)).unwrap(),
        "a completed snapshot is idempotent"
    );
    assert_eq!(s.m.settle.frozen_fee_q.get(), u(1000 * Q));
    s
}

/// Settle at `price` and return (A, B) payouts in atoms after both claims.
fn settle(price: u128) -> (Sim, u128, u128) {
    let mut s = halted();
    s.run(|e| e.accept_settlement_price(u(price), [7; 32]))
        .unwrap();
    assert!(!s
        .run(|e| e.accept_settlement_price(u(price), [7; 32]))
        .unwrap());
    assert_eq!(
        s.run(|e| e.accept_settlement_price(u(price ^ 1), [7; 32])),
        Err(RiskError::BadState)
    );
    assert_eq!(
        s.run(|e| e.allocate_payout_page(1)),
        Err(RiskError::BadState),
        "scan first"
    );
    assert!(!s.run(|e| e.scan_payout_page(1)).unwrap());
    assert!(s.run(|e| e.scan_payout_page(1)).unwrap());
    // A-I01: the 1000-atom protocol fee went to the treasury's vault fee escrow exactly.
    assert_eq!(
        s.host.custody.as_ref().unwrap().users[&addr(TREASURY)]
            .fee_escrow_q
            .get(),
        u(1000 * Q)
    );
    assert_eq!(s.m.settle.recovery_required, 0);
    s.custody().check();
    assert!(!s.run(|e| e.allocate_payout_page(1)).unwrap());
    assert!(s.run(|e| e.allocate_payout_page(1)).unwrap());
    s.custody().check();
    let ev = s.take_events();
    let total = s.m.settle.total_trader_atoms.get();
    assert!(
        matches!(ev.last(), Some(Event::ClaimsPrepared { trader_atoms, .. }) if *trader_atoms == total)
    );
    // The reserve keeps exactly its 1000 USDC (no position, no premium or funding here).
    assert_eq!(s.m.settle.reserve_residual_q.get(), u(1_000_000_000 * Q));

    assert_eq!(
        s.run(|e| e.claim_trader(&addr(A))),
        Err(RiskError::BadState),
        "claims closed"
    );
    assert!(s.run(|e| e.prepare_reserve_page(32)).unwrap());
    assert_eq!(s.m.acct.claims_enabled, 1);
    assert_eq!(s.rv.holders[0].prepared_atoms.get(), u(1_000_000_000));
    assert_eq!(s.m.settle.treasury_q.get(), u(0));

    let mut paid = [0u128; 2];
    for (k, t) in [A, B].into_iter().enumerate() {
        let due = s.rows[k].settle.trader_atoms.get();
        if due == u(0) {
            continue;
        }
        assert_eq!(s.run(|e| e.claim_trader(&addr(t))).unwrap(), due);
        assert_eq!(
            s.run(|e| e.claim_trader(&addr(t))),
            Err(RiskError::BadUnits),
            "claimed once"
        );
        paid[k] = due.as_u128();
    }
    assert!(s.run(|e| Ok(e.all_trader_claims_paid())).unwrap());
    let ev = s.take_events();
    assert_eq!(
        ev.iter()
            .filter(|x| matches!(x, Event::ClaimModeSelected { mode: 1 }))
            .count(),
        1
    );
    s.custody().check();

    // The reserve LP redeems after a 7-day notice, exactly once.
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))),
        Err(RiskError::Locked)
    );
    s.run(|e| e.rv_notice(&addr(LP))).unwrap();
    s.host.now = T + 7 * 86_400 - 1;
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))),
        Err(RiskError::Locked)
    );
    s.host.now = T + 7 * 86_400;
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))).unwrap(),
        u(1_000_000_000)
    );
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))),
        Err(RiskError::Locked)
    );
    assert_eq!(s.run(|e| e.withdraw_treasury()).unwrap(), u(0));
    // Everything left the market: only the fee escrow and the claim entitlements remain.
    assert_eq!(s.m.acct.allocation_q.get(), u(0));
    s.custody().check();
    (s, paid[0], paid[1])
}

#[test]
fn yes_pays_the_long_its_claims_and_the_short_its_remaining_cash() {
    // A: 100 USDC - 40 USDC - 1000 atoms + 100 claims * 1 USDC = 159,999,000 atoms; B: 140 - 100 USDC.
    let (_, a, b) = settle(Q);
    assert_eq!((a, b), (159_999_000, 40_000_000));
}

#[test]
fn no_leaves_the_long_its_cash_and_pays_the_short_in_full() {
    let (_, a, b) = settle(0);
    assert_eq!((a, b), (59_999_000, 140_000_000));
}

#[test]
fn an_invalid_price_pays_each_side_its_marked_value() {
    // At 0.37: A = 59,999,000 + 37,000,000 atoms; B = 140,000,000 - 37,000,000 atoms.
    let (_, a, b) = settle(370_000_000_000_000_000);
    assert_eq!((a, b), (96_999_000, 103_000_000));
}

#[test]
fn the_snapshot_refuses_to_complete_unless_positions_and_cash_reconcile_exactly() {
    let mut s = traded();
    s.host.now = T;
    s.run(|e| e.freeze(T, FAR)).unwrap();
    // One stray atom of Q that no account or fee explains.
    s.m.acct
        .allocation_q
        .set(s.m.acct.allocation_q.get() + u(1));
    assert!(!s.run(|e| e.snapshot_page(1)).unwrap());
    assert_eq!(s.run(|e| e.snapshot_page(1)), Err(RiskError::BadState));
    assert_eq!(s.m.acct.cursor, 1, "the failing page rolled back");
    // A halt cannot be dated before the epoch start, after T or in the future.
    let mut s = traded();
    s.host.now = T;
    assert_eq!(s.run(|e| e.freeze(T0 - 1, FAR)), Err(RiskError::BadState));
    assert_eq!(s.run(|e| e.freeze(T + 1, FAR)), Err(RiskError::BadState));
    s.host.now = T - 10;
    assert_eq!(s.run(|e| e.freeze(T - 5, FAR)), Err(RiskError::BadState));
}

#[test]
fn the_floor_sweep_takes_over_only_under_backed_accounts_then_reconciles() {
    let mut s = traded();
    // Make B under-backed at the YES endpoint: 140 USDC cash against a 100 USDC short is fine;
    // move 50 USDC of its cash to the reserve so the YES endpoint becomes -10 USDC.
    let moved = i(50_000_000 * Q as i128);
    let b_cash = s.rows[1].acct.value.cash_q.get();
    s.rows[1].acct.value.cash_q.set(b_cash - moved);
    s.m.acct
        .reserve
        .cash_q
        .set(s.m.acct.reserve.cash_q.get() + moved);
    s.run(|e| e.replace_deficits(1)).unwrap();
    // State as `_beginFloor` leaves it at T - 12 h.
    let floor = T - 43_200;
    s.host.now = floor;
    s.m.acct.set_work(AccountingState::FloorSweep);
    s.m.acct.epoch.stopped = 1;
    s.m.acct.sweep_cutoff = END1;
    s.m.acct.cursor = 0;
    s.m.acct.sweep_count = 2;
    s.m.acct.generation += 1;
    let b_value = s.rows[1].acct.value.get();
    assert!(!s.run(|e| e.floor_page(1)).unwrap());
    assert_eq!(
        s.rows[0].acct.value.lots.get(),
        100_000,
        "the backed long is untouched"
    );
    s.take_events();
    assert!(s.run(|e| e.floor_page(1)).unwrap());
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(
        x,
        Event::AccountTakenOver {
            lots: -100_000,
            cutoff: END1,
            ..
        }
    )));
    // The reserve now holds B's short and cash; B is flat and empty.
    assert_eq!(s.rows[1].acct.value.get(), Default::default());
    assert_eq!(s.m.acct.reserve.lots.get(), b_value.lots);
    assert_eq!(s.m.acct.oi_all_lots.get(), u(100_000));
    assert_eq!(
        (s.m.acct.work(), s.m.acct.full_backing_reconciled),
        (AccountingState::Ready, 1)
    );
    // At T the sweep must give way to the halt.
    s.m.acct.set_work(AccountingState::FloorSweep);
    s.host.now = T;
    assert_eq!(s.run(|e| e.floor_page(1)), Err(RiskError::BadState));
}
