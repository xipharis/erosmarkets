//! CP04e2 workflows through the real `eros-book` with the engine as its risk hooks: index warm-up
//! quoting and halving (the Solidity `FastStartup` expectations), backed fills, exact reservation
//! release on cancel, stale-epoch pruning that never touches a newer reservation, and the preview
//! agreeing with execution once leverage is active.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::{BookEvent, CancelReason, OrderKind};
use eros_math::pricing::PricingProfile;
use eros_math::types::{RejectCode, Side};
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
const ATOM: u128 = Q;

fn index_once(s: &mut Sim, price: u128) {
    let seq = s.m.price.source_last_sequence + 1;
    let o = index_obs(seq, s.host.now, price);
    s.run(|e| e.submit_observation(&o, &addr(SIGNER), e.observation_digest(&o)))
        .unwrap();
}

fn rejected(s: &mut Sim) -> Option<RejectCode> {
    s.take_events().iter().find_map(|x| match x {
        Event::Book(BookEvent::OrderRejected { reason, .. }) => Some(*reason),
        _ => None,
    })
}

fn size(s: &mut Sim, id: u32) -> u64 {
    s.trade(|b, _| Ok(b.get_order(id).map(|o| o.size).unwrap_or(0)))
        .unwrap()
}

/// Two 100-USDC traders, 1x, no reserve: the `FastStartup` fixture.
fn warm() -> Sim {
    boot(T0, PricingProfile::FastTestnet, 1, 0, &[100, 100])
}

#[test]
fn warm_up_admits_only_funded_in_band_post_only_rests() {
    let mut s = warm();
    let (b, a) = (trader(1), trader(2));
    assert_eq!(
        s.place(&b, order(OrderKind::PostOnly, true, 490, 500))
            .unwrap(),
        0
    );
    assert_eq!(
        rejected(&mut s),
        Some(RejectCode::InvalidPriceOrSize),
        "no index point yet"
    );
    index_once(&mut s, Q / 2);
    let bid = s
        .place(&b, order(OrderKind::PostOnly, true, 490, 500))
        .unwrap();
    let ask = s
        .place(&a, order(OrderKind::PostOnly, false, 510, 500))
        .unwrap();
    assert!(bid != 0 && ask != 0);
    // 500 lots at 0.490 reserve 245,000 atoms of bid value.
    assert_eq!(s.rows[0].acct.orders.get().bid_value_q, u(245_000 * ATOM));
    for kind in [OrderKind::Limit, OrderKind::Ioc] {
        assert_eq!(
            s.place(&b, order(kind, true, 510, 100)).unwrap(),
            0,
            "no warm-up taker"
        );
        assert_eq!(rejected(&mut s), Some(RejectCode::InvalidPriceOrSize));
    }
    assert_eq!(size(&mut s, ask), 500, "no warm-up quote traded");
    assert_eq!(
        s.place(&b, order(OrderKind::PostOnly, true, 510, 100)),
        Err(RiskError::Book(eros_book::BookError::PostOnlyCrosses))
    );
    assert_eq!(
        s.place(&b, order(OrderKind::PostOnly, true, 449, 100))
            .unwrap(),
        0
    );
    assert_eq!(rejected(&mut s), Some(RejectCode::OutsideBand));
    assert_ne!(
        s.place(&b, order(OrderKind::PostOnly, true, 450, 100))
            .unwrap(),
        0,
        "band edge inclusive"
    );
    let mut ro = order(OrderKind::PostOnly, true, 480, 100);
    ro.reduce_only = true;
    assert_eq!(
        s.place(&a, ro).unwrap(),
        0,
        "reduce-only cannot use warm-up"
    );
    // 100 lots at 0.500 need 50,000 atoms. Halving admits only the backed prefix:
    // 100 -> 50 -> 25 -> 12 -> 6 -> 3 -> 1 (500 atoms); 3 lots would need 1,500.
    let thin = trader(9);
    s.deposit_and_allocate(&thin, 1000);
    s.run(|e| e.on_allocate(&thin, u(1000)).map(|_| ()))
        .unwrap();
    let id = s
        .place(&thin, order(OrderKind::PostOnly, true, 500, 100))
        .unwrap();
    assert_eq!(size(&mut s, id), 1);
    let p = s.run(|e| e.preview_account(3)).unwrap();
    assert_eq!(p.orders.bid_lots, 1);
    assert!(p.e0_q >= i(0) && p.e1_q >= i(0));
}

#[test]
fn backed_fills_consume_reservations_and_cancels_release_exactly() {
    let mut s = warm();
    let (b, a) = (trader(1), trader(2));
    index_once(&mut s, Q / 2);
    let bid = s
        .place(&b, order(OrderKind::PostOnly, true, 490, 500))
        .unwrap();
    let ask = s
        .place(&a, order(OrderKind::PostOnly, false, 510, 500))
        .unwrap();
    // A complete 60 s index window: exactly backed trading opens (no mark: BACKED_ONLY).
    s.feed(T0 + 10, T0 + 70, Q / 2, Q / 2);
    s.take_events();
    assert_eq!(
        s.place(&b, order(OrderKind::Ioc, true, 510, 100)).unwrap(),
        0
    );
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::Book(BookEvent::Fill { size: 100, tick: 510, maker_order, .. }) if *maker_order == ask)));
    assert!(ev.iter().any(|x| matches!(
        x,
        Event::PairedPosting {
            lots: 100,
            tick: 510,
            ..
        }
    )));
    // The taker paid 51,000 atoms; the maker's ask reservation fell by exactly the fill.
    assert_eq!(s.rows[0].acct.value.lots.get(), 100);
    assert_eq!(
        s.rows[0].acct.value.cash_q.get(),
        i((100_000_000 - 51_000) as i128 * ATOM as i128)
    );
    assert_eq!(s.rows[1].acct.orders.get().ask_lots, 400);
    assert_eq!(
        s.rows[0].risk.permit,
        bytemuck::Zeroable::zeroed(),
        "permit released"
    );
    assert_eq!(size(&mut s, ask), 400);
    // Cancelling the bid releases its 500 lots at 0.490 and nothing else.
    s.cancel(&b, bid).unwrap();
    assert_eq!(s.rows[0].acct.orders.get().bid_value_q, u(0));
    assert_eq!(
        s.cancel(&b, bid),
        Err(RiskError::Book(eros_book::BookError::NotLive))
    );
    assert_eq!(
        s.cancel(&b, ask),
        Err(RiskError::Book(eros_book::BookError::NotOwner))
    );
    s.custody_check();
}

#[test]
fn a_cancelled_epoch_is_pruned_when_reached_without_releasing_the_new_one() {
    let mut s = warm();
    let (b, a) = (trader(1), trader(2));
    index_once(&mut s, Q / 2);
    let old_ask = s
        .place(&a, order(OrderKind::PostOnly, false, 510, 200))
        .unwrap();
    s.feed(T0 + 10, T0 + 70, Q / 2, Q / 2);
    // Cancel-all moves the seller to a new order epoch; it then quotes again behind the old ask.
    s.cancel_all(&a).unwrap();
    let new_ask = s
        .place(&a, order(OrderKind::PostOnly, false, 510, 50))
        .unwrap();
    assert_eq!(s.rows[1].acct.orders.get().ask_lots, 50);
    s.take_events();
    // The buyer reaches the stale order first: it is pruned, the fresh one fills.
    s.place(&b, order(OrderKind::Ioc, true, 510, 30)).unwrap();
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::MakerPruned { reason, .. } if *reason == RejectCode::StaleOrder as u8)));
    assert!(ev.iter().any(|x| matches!(x, Event::Book(BookEvent::OrderCancelled { id, reason: CancelReason::FailedCheck, .. }) if *id == old_ask)));
    assert!(ev.iter().any(|x| matches!(x, Event::Book(BookEvent::Fill { maker_order, size: 30, .. }) if *maker_order == new_ask)));
    // Pruning the stale 200 lots never released the fresh reservation: 50 - 30 = 20 remain.
    assert_eq!(s.rows[1].acct.orders.get().ask_lots, 20);
    assert_eq!(s.rows[0].acct.value.lots.get(), 30);
}

#[test]
fn with_leverage_active_the_preview_cap_is_exactly_what_executes() {
    let mut s = boot(
        T0,
        PricingProfile::FastTestnet,
        5,
        100_000,
        &[1000, 1_000_000],
    );
    let (taker, maker) = (trader(1), trader(2));
    s.feed(T0, T0 + 60, Q / 2, Q / 2);
    s.run(|e| e.activate_pricing_core()).unwrap();
    s.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
        .unwrap();
    s.feed(T0 + 70, END1, Q / 2, Q / 2);
    s.run(|e| e.begin_rollover()).unwrap();
    assert!(s.run(|e| e.roll_page(32)).unwrap());
    s.run(|e| e.finish_rollover()).unwrap();
    s.feed(END1 + 10, END1 + 70, Q / 2, Q / 2);
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert!(c.mark_ok && c.mark_wad == u(Q / 2));
    // Deep resting liquidity at 0.500 from a well-funded maker.
    s.place(&maker, order(OrderKind::PostOnly, false, 500, 20_000_000))
        .unwrap();
    // 1000 USDC fully backs 2,000,000 lots at 0.500; ask for 20,000,000 (10x), more than 5x allows.
    let p = s
        .run(|e| e.preview_order(1, Side::Buy, 500, 20_000_000, false))
        .unwrap();
    assert_eq!(p.rejection, RejectCode::None);
    assert!(
        p.accepted_cap_lots > 0 && p.accepted_cap_lots < 20_000_000,
        "halved: {}",
        p.accepted_cap_lots
    );
    assert!(!p.full_backing_required);
    s.place(&taker, order(OrderKind::Ioc, true, 500, 20_000_000))
        .unwrap();
    assert_eq!(
        s.rows[0].acct.value.lots.get(),
        i128::from(p.accepted_cap_lots)
    );
    // Leveraged: the NO endpoint is short of full backing, and both reserve inequalities hold.
    let (e0, _) = eros_math::ledger::endpoints(&s.rows[0].acct.value.get()).unwrap();
    assert!(e0 < i(0), "leverage was used");
    let (s0, s1) = s.run(|e| e.coverage_slacks()).unwrap();
    assert!(s0 >= i(0) && s1 >= i(0));
    s.custody_check();
}
