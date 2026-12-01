//! CP04e1 workflows across the A/B bridge: allocate → activate → guarded release; paired fills
//! authorized by the bridge; the derived rollover state, the rollover sweep and a staged profile
//! activating at the next opening; reservation epochs; takeover predicates; liquidation pair and
//! close fees. Hand arithmetic in atoms (1 atom = 1e18 Q; a lot at tick k costs k atoms).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::pricing::PricingProfile;
use eros_math::types::AccountingState;
use eros_risk::bridge::FillDelta;
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
const ATOM: u128 = Q;

fn fill(maker: u32, taker: u32, taker_buys: bool, lots: u64, tick: u16) -> FillDelta {
    FillDelta {
        maker,
        taker,
        taker_buys,
        lots,
        tick,
        maker_fee_q: u(0),
        taker_fee_q: u(0),
    }
}

fn cash(s: &Sim, k: usize) -> i128 {
    s.rows[k].acct.value.cash_q.get().as_i128()
}

#[test]
fn allocation_activation_and_release_follow_the_pricing_context() {
    let mut s = boot(T0, PricingProfile::FastTestnet, 5, 100_000, &[1000, 1000]);
    let a = &s.m.acct;
    assert_eq!(
        (a.active, a.participant_count, a.epoch.id, a.epoch.end),
        (1, 2, 1, END1)
    );
    assert_eq!(a.reserve_cap_base_q.get(), u(100_000_000_000 * ATOM));
    assert_eq!(s.rv.holders[0].shares.get(), u(100_000_000_000));
    assert_eq!(
        s.run(|e| e.rv_mint_seed(&addr(LP), u(1))),
        Err(RiskError::Locked),
        "seeds close at activation"
    );
    s.custody().check();
    // No index: nothing may leave.
    assert_eq!(
        s.run(|e| e.release(&trader(1), u(1))),
        Err(RiskError::Rejected)
    );
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    // An exactly backed account may release down to zero cash, not one atom more.
    s.run(|e| e.release(&trader(1), u(1_000_000_000))).unwrap();
    assert_eq!(cash(&s, 0), 0);
    assert_eq!(
        s.run(|e| e.release(&trader(2), u(1_000_000_001))),
        Err(RiskError::Rejected)
    );
    assert_eq!(
        s.run(|e| e.release(&addr(0x42), u(1))),
        Err(RiskError::BadState)
    );
    s.custody().check();
    assert_eq!(
        s.host.custody.as_ref().unwrap().users[&trader(1)]
            .free_atoms
            .get(),
        u(1_000_000_000)
    );
    // A second allocation by the same owner keeps its row.
    s.deposit_and_allocate(&trader(1), 5);
    assert_eq!(s.run(|e| e.on_allocate(&trader(1), u(5))).unwrap(), 0);
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::CashAllocated { atoms, cash_q, .. } if *atoms == u(5) && *cash_q == i(5 * ATOM as i128))));
}

#[test]
fn paired_fills_post_once_and_the_epoch_end_forces_a_rollover() {
    let mut s = boot(T0, PricingProfile::FastTestnet, 5, 100_000, &[1000, 1000]);
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    // Trader 1 buys 1000 lots at 0.500 from trader 2: 500,000 atoms change hands.
    s.run(|e| e.acct_post_fill(&fill(2, 1, true, 1000, 500)))
        .unwrap();
    assert_eq!(cash(&s, 0), (1_000_000_000 - 500_000) * ATOM as i128);
    assert_eq!(cash(&s, 1), (1_000_000_000 + 500_000) * ATOM as i128);
    assert_eq!(s.m.acct.oi_all_lots.get(), u(1000));
    // The bridge authorizes exactly one pair; a direct paired fill without it is rejected.
    let c = s.run(|e| e.checked_context()).unwrap();
    let p = eros_risk::clearing::PairInput {
        buyer: 0,
        seller: 1,
        lots: 1,
        tick: 500,
        buyer_fee: u(0),
        seller_fee: u(0),
        buyer_orders: Default::default(),
        seller_orders: Default::default(),
    };
    assert_eq!(s.run(|e| e.paired_fill(&p, &c)), Err(RiskError::Rejected));

    // Governance stages a calibrated 5x profile; it waits for the next opening.
    s.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
        .unwrap();
    s.feed(T0 + 70, END1, Q / 2, Q / 2);
    assert_eq!(
        s.run(|e| Ok(e.acct_accounting_state())).unwrap(),
        AccountingState::RolloverSweep
    );
    assert_eq!(
        s.run(|e| e.acct_post_fill(&fill(2, 1, true, 1, 500))),
        Err(RiskError::BadState)
    );
    assert_eq!(s.run(|e| e.finish_rollover()), Err(RiskError::BadState));
    s.run(|e| e.begin_rollover()).unwrap();
    assert_eq!(s.run(|e| e.begin_rollover()), Err(RiskError::BadState));
    assert!(s.run(|e| e.roll_page(32)).unwrap());
    s.take_events();
    s.run(|e| e.finish_rollover()).unwrap();
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(
        x,
        Event::RiskProfileActivated {
            risk_version: 2,
            ..
        }
    )));
    // All windows were valid at the completed opening: BOOTSTRAP -> NORMAL_PRICING.
    assert!(ev.iter().any(|x| matches!(
        x,
        Event::PricingModeChanged {
            mode: 1,
            risk_version: 2,
            ..
        }
    )));
    let a = &s.m.acct;
    assert_eq!(
        (a.epoch.id, a.epoch.start, a.epoch.end, a.work()),
        (2, END1, END1 + 3600, AccountingState::Ready)
    );
    assert_eq!(s.m.cfg.params.calibrated, 1);
    assert_eq!(s.m.acct.generation, 1);
    // The rollover bumped the market order epoch; each account's order epoch moved on touch.
    assert_eq!(s.m.acct.market_order_epoch, 2);
    assert_eq!(s.rows[0].acct.order_epoch, 2);
}

#[test]
fn reservations_follow_epochs_and_can_never_release_a_newer_epoch() {
    let mut s = boot(T0, PricingProfile::FastTestnet, 5, 100_000, &[1000, 1000]);
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    // A resting bid of 100 lots at 0.400 reserves 40,000 atoms of value.
    let tag = s.run(|e| e.res_add(1, true, 400, 100, u(0))).unwrap();
    assert_eq!(tag, (1, 1));
    let o = s.rows[0].acct.orders.get();
    assert_eq!((o.bid_lots, o.bid_value_q), (100, u(40_000 * ATOM)));
    // Cancel-all moves the account to order epoch 2: the old tag no longer releases anything.
    assert_eq!(s.run(|e| e.res_cancel_all(1)).unwrap(), (1, 2));
    assert_eq!(s.rows[0].acct.orders.get(), Default::default());
    let new_tag = s.run(|e| e.res_add(1, true, 450, 10, u(0))).unwrap();
    assert_eq!(new_tag, (1, 2));
    assert!(
        !s.run(|e| e.res_remove(1, 1, 1, true, 400, 100, u(0)))
            .unwrap(),
        "stale tag is a no-op"
    );
    assert_eq!(s.rows[0].acct.orders.get().bid_lots, 10);
    // A market-wide bump makes every stored reservation stale at once.
    s.run(|e| e.bump_market_order_epoch().map(|_| ())).unwrap();
    assert_eq!(s.run(|e| Ok(e.res_sums(1))).unwrap(), Default::default());
    assert_eq!(
        s.run(|e| e.res_consume_fill(1, true, 450, 1, u(0))),
        Err(RiskError::StaleEpochMutation)
    );
    // The next touch clears the stale aggregates in accounting and bumps the order epoch.
    s.run(|e| e.acct_touch(1)).unwrap();
    assert_eq!(s.rows[0].acct.orders.get().bid_lots, 0);
    assert_eq!(s.rows[0].acct.order_epoch, 3);
    assert_eq!(s.run(|e| e.acct_touch(9)), Err(RiskError::UnknownTrader(9)));
}

#[test]
fn takeover_needs_an_authorized_predicate() {
    let mut s = boot(T0, PricingProfile::FastTestnet, 5, 100_000, &[1000, 1000]);
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    s.run(|e| e.acct_post_fill(&fill(2, 1, true, 1000, 500)))
        .unwrap();
    // Healthy: neither endpoint nonpositive, no fresh mark (BOOTSTRAP).
    assert_eq!(s.run(|e| e.acct_takeover(1)), Err(RiskError::Rejected));
    // Drain trader 2's cash to the reserve so both endpoints are <= 0: a price-free takeover.
    let c = s.rows[1].acct.value.cash_q.get();
    s.rows[1].acct.value.cash_q.set(i(0));
    s.m.acct
        .reserve
        .cash_q
        .set(s.m.acct.reserve.cash_q.get() + c);
    s.run(|e| e.replace_deficits(1)).unwrap();
    s.run(|e| e.acct_takeover(2)).unwrap();
    assert_eq!(s.m.acct.reserve.lots.get(), -1000);
    assert_eq!(s.rows[1].acct.value.get(), Default::default());
    assert!(s
        .take_events()
        .iter()
        .any(|x| matches!(x, Event::AccountTakenOver { lots: -1000, .. })));
}

#[test]
fn liquidation_fees_are_charged_once_and_split_with_the_keeper() {
    let mut s = boot(T0, PricingProfile::FastTestnet, 5, 100_000, &[1000, 1000]);
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    s.run(|e| e.activate_pricing_core()).unwrap();
    s.run(|e| e.acct_post_fill(&fill(2, 1, true, 1000, 500)))
        .unwrap();
    let (c1, c2, r0) = (
        cash(&s, 0),
        cash(&s, 1),
        s.m.acct.reserve.cash_q.get().as_i128(),
    );
    // Pair 400 lots at the mark tick: the short (2) buys, the long (1) sells; 1 atom per lot each.
    let d = FillDelta {
        maker_fee_q: u(400 * ATOM),
        taker_fee_q: u(400 * ATOM),
        ..fill(1, 2, true, 400, 500)
    };
    let charged = s
        .run(|e| e.acct_post_pair_liquidation(&d, &addr(KEEPER)))
        .unwrap();
    assert_eq!(charged, u(800 * ATOM));
    assert_eq!(cash(&s, 0), c1 + (400 * 500 - 400) * ATOM as i128);
    assert_eq!(cash(&s, 1), c2 - (400 * 500 + 400) * ATOM as i128);
    // One fee to the reserve, one to the keeper; none stays as protocol fee.
    assert_eq!(
        s.m.acct.reserve.cash_q.get().as_i128(),
        r0 + 400 * ATOM as i128
    );
    assert_eq!(s.host.keeper_q[&addr(KEEPER)], u(400 * ATOM));
    assert_eq!(s.m.acct.protocol_fee_q.get(), u(0));
    // A forced close of 100 more lots by the long, charged once: half keeper, half reserve.
    let close = fill(2, 1, false, 100, 500);
    let fee = s
        .run(|e| e.acct_post_liquidation_fill(&close, u(100 * ATOM), &addr(KEEPER)))
        .unwrap();
    assert_eq!(fee, u(100 * ATOM));
    assert_eq!(s.host.keeper_q[&addr(KEEPER)], u(450 * ATOM));
    assert_eq!(s.rows[0].acct.value.lots.get(), 500);
    // A fee above the allowance is refused by the bridge: the close posts but charges nothing.
    let fee = s
        .run(|e| e.acct_post_liquidation_fill(&close, u(99 * ATOM), &addr(KEEPER)))
        .unwrap();
    assert_eq!(fee, u(0));
    s.custody().check();
}
