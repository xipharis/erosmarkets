//! CP04a workflows: registry, paired postings, deficit sums and coverage, keeper fees and the
//! A-I01 fee reclassification. Expected values are hand arithmetic in Q (1 atom = 1e18 Q;
//! one winning lot pays 1000 atoms = 1000e18 Q).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::ledger;
use eros_math::types::AccountingState;
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const USDC: u128 = 1_000_000 * Q; // Q per USDC

fn market(traders: &[u128], reserve_usdc: u128) -> Sim {
    let mut s = Sim::new(8, T0);
    s.run(|e| e.init_storage(&addr(0x777), T0 + 10 * 86_400, false, false))
        .unwrap();
    for (k, cash) in traders.iter().enumerate() {
        s.run(|e| {
            let r = e.register(&addr(0x1000 + k as u64 + 1))?;
            e.acct_mut(r).value.cash_q.set(i((cash * USDC) as i128));
            e.replace_deficits(r)
        })
        .unwrap();
    }
    s.m.acct
        .reserve
        .cash_q
        .set(i((reserve_usdc * USDC) as i128));
    let total: u128 = traders.iter().sum::<u128>() + reserve_usdc;
    s.m.acct.allocation_q.set(u(total * USDC));
    s.m.custody.market_atoms.set(u(total * 1_000_000)); // the vault half of those allocations
    s.take_events();
    s
}

/// INV-01/INV-02 and the stored aggregates, recomputed from every row.
fn check_ledger(s: &Sim) {
    let n = s.m.acct.participant_count as usize;
    let (mut lots, mut cash) = (s.m.acct.reserve.lots.get(), s.m.acct.reserve.cash_q.get());
    let (mut d0, mut d1, mut oi) = (u(0), u(0), u(0));
    for r in &s.rows[..n] {
        let a = &r.acct;
        lots += a.value.lots.get();
        cash += a.value.cash_q.get();
        let (x0, x1) = ledger::deficits(&a.value.get(), &a.orders.get()).unwrap();
        assert_eq!(
            (a.deficit0.get(), a.deficit1.get()),
            (x0, x1),
            "stored deficits"
        );
        d0 += x0;
        d1 += x1;
        if a.value.lots.get() > 0 {
            oi += u(a.value.lots.get() as u128);
        }
    }
    assert_eq!(lots, 0, "INV-01 net position");
    let fees = s.m.acct.protocol_fee_q.get() + s.m.acct.keeper_payable_q.get();
    assert_eq!(
        cash + fees.as_i256(),
        s.m.acct.allocation_q.get().as_i256(),
        "INV-02 ledger"
    );
    assert_eq!(s.m.acct.deficit_sum0.get(), d0);
    assert_eq!(s.m.acct.deficit_sum1.get(), d1);
    assert_eq!(s.m.acct.oi_all_lots.get(), oi);
}

#[test]
fn trades_move_cash_and_positions_exactly_and_keep_every_aggregate() {
    // t1, t2, t4: 1000 USDC; t3: 10 USDC (covers 10,000 short lots at most).
    let mut s = market(&[1000, 1000, 10, 1000], 10_000);

    // t1 buys 100 lots at 0.600 from t2 and pays a 1-atom fee.
    s.run(|e| e.post_pair(0, 1, 100, 600, u(Q), u(0))).unwrap();
    assert_eq!(
        s.rows[0].acct.value.cash_q.get(),
        i((1000 * USDC - 100 * 600 * Q - Q) as i128)
    );
    assert_eq!(
        s.rows[1].acct.value.cash_q.get(),
        i((1000 * USDC + 100 * 600 * Q) as i128)
    );
    assert_eq!(s.m.acct.protocol_fee_q.get(), u(Q));
    check_ledger(&s);
    let ev = s.take_events();
    assert!(
        matches!(ev.last(), Some(Event::PairedPosting { lots: 100, tick: 600, fees_q, .. }) if *fees_q == u(Q))
    );
    assert_eq!(
        ev.iter()
            .filter(|x| matches!(x, Event::AccountBalance { .. }))
            .count(),
        2
    );

    // t3 sells 20,000 lots at 0.100 to t4: its YES endpoint is 1.2e25 - 2e25 = -8e24 Q.
    s.run(|e| e.post_pair(3, 2, 20_000, 100, u(0), u(0)))
        .unwrap();
    assert_eq!(s.rows[2].acct.deficit1.get(), u(8_000_000 * Q));
    assert_eq!(s.rows[2].acct.deficit0.get(), u(0));
    s.run(|e| e.assert_coverage()).unwrap();
    assert_eq!(s.m.acct.oi_all_lots.get(), u(20_100));
    check_ledger(&s);

    // t1 closes at 0.650 against t2: flat, +50 atoms per lot of profit, OI falls by 100.
    s.run(|e| e.post_pair(1, 0, 100, 650, u(0), u(0))).unwrap();
    assert_eq!(s.rows[0].acct.value.lots.get(), 0);
    assert_eq!(
        s.rows[0].acct.value.cash_q.get(),
        i((1000 * USDC + 100 * 50 * Q - Q) as i128)
    );
    assert_eq!(s.rows[0].acct.position_version, 2);
    assert_eq!(s.m.acct.oi_all_lots.get(), u(20_000));
    check_ledger(&s);

    // A reserve too small for the 8e24 Q deficit fails coverage; the instruction rolls back.
    s.m.acct.reserve.cash_q.set(i(5_000_000 * Q as i128));
    assert_eq!(s.run(|e| e.assert_coverage()), Err(RiskError::Coverage));
}

#[test]
fn postings_reject_self_trades_unregistered_rows_and_open_interest_past_two_pow_40() {
    let mut s = market(&[1000, 1000, 1000, 1000], 10_000);
    assert_eq!(
        s.run(|e| e.post_pair(0, 0, 1, 500, u(0), u(0))),
        Err(RiskError::BadUnits)
    );
    s.rows[5].acct.owner = addr(9); // never registered
    assert_eq!(
        s.run(|e| e.post_pair(0, 5, 1, 500, u(0), u(0))),
        Err(RiskError::BadUnits)
    );
    // Cash is no limit here. One position may reach 2^40 lots (one more is `Bounds`), and
    // total open interest may reach 2^40 (one more lot held by another long is `BadUnits`).
    for r in 0..4 {
        s.rows[r].acct.value.cash_q.set(i(1 << 100));
    }
    s.run(|e| e.post_pair(0, 1, 1 << 40, 1, u(0), u(0)))
        .unwrap();
    assert_eq!(
        s.run(|e| e.post_pair(0, 2, 1, 1, u(0), u(0))),
        Err(RiskError::Math(eros_math::MathError::Bounds))
    );
    let before = s.m.clone();
    assert_eq!(
        s.run(|e| e.post_pair(2, 3, 1, 1, u(0), u(0))),
        Err(RiskError::BadUnits)
    );
    assert_eq!(*s.m, *before, "rolled back");
}

#[test]
fn registry_is_idempotent_bounded_and_closed_outside_ready() {
    let mut s = Sim::new(1025, T0);
    s.run(|e| e.init_storage(&addr(0x777), T0 + 86_400, false, false))
        .unwrap();
    for k in 0..1024u64 {
        assert_eq!(
            s.run(|e| e.register(&addr(0x1000 + k))).unwrap(),
            k as usize
        );
    }
    let ev = s.take_events();
    assert!(matches!(
        ev[1023],
        Event::AccountRegistered { index: 1023, .. }
    ));
    // Re-registering returns the same row and emits nothing.
    assert_eq!(s.run(|e| e.register(&addr(0x1000 + 7))).unwrap(), 7);
    assert!(s.take_events().is_empty());
    assert_eq!(
        s.run(|e| e.register(&addr(0x9999))),
        Err(RiskError::BadState)
    );
    assert_eq!(s.m.acct.participant_count, 1024);
    // New rows start at the current funding index, order epoch 1 and the market order epoch.
    let mut s = Sim::new(4, T0);
    s.m.acct.funding_f_q.set(i(-42));
    s.m.acct.market_order_epoch = 9;
    let r = s.run(|e| e.register(&addr(1))).unwrap();
    let a = &s.rows[r].acct;
    assert_eq!(
        (
            a.funding_checkpoint.get(),
            a.order_epoch,
            a.reservation_market_epoch,
            a.segment_start
        ),
        (i(-42), 1, 9, T0)
    );
    assert_eq!(s.run(|e| e.register(&[0; 32])), Err(RiskError::BadState));
    s.m.acct.set_work(AccountingState::FloorSweep);
    assert_eq!(s.run(|e| e.register(&addr(2))), Err(RiskError::BadState));
    s.m.acct.set_work(AccountingState::Ready);
    s.m.acct.halted = 1;
    assert_eq!(s.run(|e| e.register(&addr(2))), Err(RiskError::BadState));
}

#[test]
fn keeper_fees_pay_whole_atoms_then_leave_exactly_at_reclassification() {
    let mut s = market(&[1000, 1000], 10_000);
    s.run(|e| e.post_pair(0, 1, 10, 500, u(3 * Q), u(0)))
        .unwrap();
    let k = addr(0xBEEF);
    // 2.5 atoms of keeper fee (allocated Q moves from the reserve's books in real flows).
    s.run(|e| e.credit_keeper(&k, u(5 * Q / 2))).unwrap();
    s.m.acct
        .allocation_q
        .set(s.m.acct.allocation_q.get() + u(5 * Q / 2));
    s.m.custody
        .market_atoms
        .set(s.m.custody.market_atoms.get() + u(3)); // >= 2.5 atoms
    check_ledger(&s);

    assert_eq!(s.run(|e| e.withdraw_keeper(&k)).unwrap(), u(2));
    assert_eq!(s.host.keeper_q[&k], u(Q / 2));
    assert_eq!(s.m.acct.keeper_payable_q.get(), u(Q / 2));
    assert_eq!(s.host.effects.pop(), Some(Effect::CreditFree(k, u(2))));
    check_ledger(&s);

    let alloc = s.m.acct.allocation_q.get();
    s.run(|e| e.reclassify_fees()).unwrap();
    assert_eq!(
        s.host.effects[s.host.effects.len() - 2..].to_vec(),
        vec![
            Effect::FeeEscrow(addr(0x777), u(3 * Q)),
            Effect::TotalFeeEscrow(u(3 * Q + Q / 2))
        ]
    );
    assert_eq!(s.m.custody.keeper_pool_q.get(), u(Q / 2));
    assert_eq!(s.m.acct.allocation_q.get(), alloc - u(3 * Q + Q / 2));
    assert_eq!(
        (
            s.m.acct.protocol_fee_q.get(),
            s.m.acct.keeper_payable_q.get()
        ),
        (u(0), u(0))
    );
    check_ledger(&s);

    assert_eq!(
        s.run(|e| e.credit_keeper(&k, u(1))),
        Err(RiskError::BadUnits)
    );
    assert_eq!(s.run(|e| e.reclassify_fees()), Err(RiskError::BadState));
    // After reclassification the exact 0.5 atom moves to the vault escrow (0 whole atoms paid).
    assert_eq!(s.run(|e| e.withdraw_keeper(&k)).unwrap(), u(0));
    assert_eq!(
        s.host.effects[s.host.effects.len() - 2..].to_vec(),
        vec![Effect::FeeEscrow(k, u(Q / 2)), Effect::PayFees(k, u(0))]
    );
    assert_eq!(s.m.custody.keeper_pool_q.get(), u(0));
    assert_eq!(s.host.keeper_q[&k], u(0));

    // Before reclassification, withdrawal is closed outside READY.
    let mut s = market(&[1], 1);
    s.m.acct.set_work(AccountingState::RolloverSweep);
    assert_eq!(s.run(|e| e.withdraw_keeper(&k)), Err(RiskError::BadState));
}

#[test]
fn deployment_horizon_bounds_and_monotonic_economic_time() {
    let mut s = Sim::new(1, T0);
    assert_eq!(
        s.run(|e| e.init_storage(&addr(1), T0 + 86_399, false, false)),
        Err(RiskError::BadUnits)
    );
    assert_eq!(
        s.run(|e| e.init_storage(&addr(1), T0 + 2_588_401, false, false)),
        Err(RiskError::BadUnits)
    );
    assert_eq!(
        s.run(|e| e.init_storage(&[0; 32], T0 + 86_400, false, false)),
        Err(RiskError::BadUnits)
    );
    s.run(|e| e.init_storage(&addr(1), T0 + 2_588_400, false, false))
        .unwrap();
    assert_eq!(s.m.acct.market_order_epoch, 1);
    // SD-02: a clock that goes backwards does not move economic time backwards.
    s.host.now = T0 + 50;
    s.run(|e| Ok(e.clock())).unwrap();
    s.host.now = T0 + 10;
    assert_eq!(s.run(|e| Ok(e.clock())).unwrap(), T0 + 50);
}

/// The program passes owner -> row hints from its `TraderIndex` accounts. A lookup must give the
/// same answer as the scan whatever the hints say: a correct hint is used, and a hint naming
/// another owner's row, an unregistered row or a row past the table is ignored.
#[test]
fn owner_row_hints_never_change_the_lookup() {
    let mut s = market(&[1, 2, 3], 1);
    let (a, b, c) = (addr(0x1001), addr(0x1002), addr(0x1003));
    let stranger = addr(0x9999);
    let truth = |s: &mut Sim| {
        s.run(|e| Ok([a, b, c, stranger].map(|w| e.row_of(&w))))
            .unwrap()
    };
    let expected = truth(&mut s);
    assert_eq!(expected, [Some(0), Some(1), Some(2), None]);
    let hinted = s
        .run(|e| {
            e.hint_row(&a, 0); // right
            e.hint_row(&b, 2); // c's row
            e.hint_row(&stranger, 1); // b's row, for an owner with no row
            e.hint_row(&c, 7); // past the registered rows
            e.hint_row(&c, 2); // dropped: the hint table holds four
            Ok([a, b, c, stranger].map(|w| e.row_of(&w)))
        })
        .unwrap();
    assert_eq!(hinted, expected);
    // A hint keeps working while the table grows in the same instruction.
    let d = addr(0x1004);
    let rows = s
        .run(|e| {
            e.hint_row(&c, 2);
            let r = e.register(&d)?;
            Ok((r, e.row_of(&d), e.row_of(&c)))
        })
        .unwrap();
    assert_eq!(rows, (3, Some(3), Some(2)));
}
