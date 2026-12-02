//! Book workflow tests (CP03): priority, bounded work, slot recycling, capacity, expiry, clipping,
//! and a stateful property test. Expected outcomes are derived by hand from the book rules.
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)] // test-side: scripted values are small

mod support;

use eros_book::*;
use proptest::prelude::*;
use support::{check_invariants, BookBuf, MockRisk};

fn limit(is_buy: bool, tick: u16, size: u64, max_fills: u8) -> Place {
    Place {
        kind: OrderKind::Limit,
        is_buy,
        reduce_only: false,
        tick,
        size,
        max_fills,
        expiry_slot: 0,
    }
}

fn fresh(capacity: usize, max_fills: u8) -> (BookBuf, MockRisk) {
    let mut b = BookBuf::new(capacity);
    let mut r = MockRisk::default();
    b.book().init(max_fills, &mut r).unwrap();
    r.events.clear();
    (b, r)
}

fn fills(r: &mut MockRisk) -> Vec<(u32, u16, u64)> {
    r.events
        .drain(..)
        .filter_map(|e| {
            if let BookEvent::Fill {
                maker, tick, size, ..
            } = e
            {
                Some((maker, tick, size))
            } else {
                None
            }
        })
        .collect()
}

/// Makers at three ticks and two queue positions; one large taker sweeps them. Fills come best
/// price first, then oldest first within a tick; the taker's remainder rests at its limit.
#[test]
fn large_taker_sweeps_by_price_then_time_and_rests_the_remainder() {
    let (mut b, mut r) = fresh(64, 8);
    for (maker, tick, size) in [
        (1, 502, 5),
        (2, 500, 3),
        (3, 500, 4),
        (4, 501, 2),
        (5, 503, 9),
    ] {
        b.book()
            .place_order(maker, &limit(false, tick, size, 1), 1, &mut r)
            .unwrap();
    }
    r.events.clear();
    let id = b
        .book()
        .place_order(9, &limit(true, 502, 20, 8), 1, &mut r)
        .unwrap();
    assert_eq!(
        fills(&mut r),
        vec![(2, 500, 3), (3, 500, 4), (4, 501, 2), (1, 502, 5)]
    );
    let resting = b.book().get_order(id).expect("remainder rests");
    assert_eq!(
        (resting.tick, resting.size, resting.is_buy()),
        (502, 6, true)
    );
    assert_eq!(
        (b.book().best_bid(), b.book().best_ask()),
        (502, 503),
        "no crossed book"
    );
    check_invariants(&b);
}

/// Dead weight at the touch — stale-epoch orders, the taker's own orders, failing makers — uses
/// the taker's step budget exactly as on EVM: at most `max_fills` examinations, no panic, the
/// live liquidity behind it untouched, and the remainder dropped rather than rested crossed.
#[test]
fn adversarial_touch_is_bounded_by_max_fills_and_never_rests_crossed() {
    let (mut b, mut r) = fresh(256, 8);
    for i in 0..3 {
        b.book()
            .place_order(1, &limit(false, 500, 1, 1), 1, &mut r)
            .unwrap(); // will go stale
        b.book()
            .place_order(9, &limit(false, 500, 1, 1), 1, &mut r)
            .unwrap(); // the taker's own
        b.book()
            .place_order(2, &limit(false, 500, 1, 1), 1, &mut r)
            .unwrap(); // failing maker
        let _ = i;
    }
    b.book()
        .place_order(3, &limit(false, 501, 50, 1), 1, &mut r)
        .unwrap(); // live liquidity behind
    b.book().cancel_all(1, &mut r).unwrap();
    r.fail_maker.insert(2, true);
    r.events.clear();
    let id = b
        .book()
        .place_order(9, &limit(true, 501, 10, 8), 1, &mut r)
        .unwrap();
    let cancels = r
        .events
        .iter()
        .filter(|e| matches!(e, BookEvent::OrderCancelled { .. }))
        .count();
    let filled: u64 = fills(&mut r).iter().map(|f| f.2).sum();
    assert_eq!(cancels, 8, "exactly max_fills makers examined, all pruned");
    assert_eq!(filled, 0, "budget spent before reaching live liquidity");
    assert_eq!(
        id, 0,
        "remainder dropped: resting at 501 would cross the 500 ask"
    );
    assert_eq!(
        b.book().best_ask(),
        500,
        "one unexamined dead order remains at the touch"
    );
    assert_eq!(
        b.book().get_level::<()>(false, 501).unwrap().size(),
        50,
        "live maker untouched"
    );
    check_invariants(&b);
}

/// SD-05/SD-05a: a slot is recycled with a new generation each time; at generation 255 it is
/// retired and never reissued, no stale id ever cancels a newer order, and a book whose slots are
/// all retired refuses every rest with `BookFull`.
#[test]
fn retired_generation_slot_is_never_reissued() {
    let (mut b, mut r) = fresh(3, 1); // slots 1 and 2
    let mut old_ids = Vec::new();
    for _ in 0..=u32::from(MAX_GEN) {
        let id = b
            .book()
            .place_order(1, &limit(true, 400, 1, 1), 1, &mut r)
            .unwrap();
        assert_eq!(
            id & SLOT_MASK,
            1,
            "slot 1 is recycled while it has generations left"
        );
        for stale in &old_ids {
            assert_eq!(
                b.book().cancel(1, *stale, &mut r),
                Err(BookError::NotLive),
                "stale id hit a newer order"
            );
        }
        b.book().cancel(1, id, &mut r).unwrap();
        old_ids.push(id);
        old_ids.truncate(4);
    }
    let next = b
        .book()
        .place_order(1, &limit(true, 400, 1, 1), 1, &mut r)
        .unwrap();
    assert_eq!(next & SLOT_MASK, 2, "retired slot 1 is not reissued");
    assert_eq!(b.hdr.free_head, 0, "retired slot is not on the free list");
    // SD-05a: once every slot is retired, each further rest is refused for the book's life.
    b.book().cancel(1, next, &mut r).unwrap();
    for _ in 1..=u32::from(MAX_GEN) {
        let id = b
            .book()
            .place_order(1, &limit(true, 400, 1, 1), 1, &mut r)
            .unwrap();
        b.book().cancel(1, id, &mut r).unwrap();
    }
    assert_eq!(
        b.book()
            .place_order(1, &limit(true, 400, 1, 1), 1, &mut r)
            .err(),
        Some(BookError::BookFull),
        "an empty book with every generation spent"
    );
    check_invariants(&b);
}

/// SD-05: a full slab returns the typed error; the failed call leaves no partial order behind
/// (the caller rolls back, as the runtime does), and capacity freed by a cancel is reusable.
#[test]
fn book_full_returns_typed_error_and_keeps_state() {
    let (mut b, mut r) = fresh(4, 1); // slot 0 + 3 orders
    let ids: Vec<u32> = (0..3)
        .map(|k| {
            b.book()
                .place_order(1, &limit(true, 300 + k, 1, 1), 1, &mut r)
                .unwrap()
        })
        .collect();
    let before = b.clone();
    assert_eq!(
        b.book().place_order(1, &limit(true, 310, 1, 1), 1, &mut r),
        Err(BookError::BookFull)
    );
    b = before; // runtime rollback
    check_invariants(&b);
    b.book().cancel(1, ids[1], &mut r).unwrap();
    assert!(
        b.book()
            .place_order(1, &limit(true, 310, 1, 1), 1, &mut r)
            .is_ok(),
        "freed slot is reusable"
    );
    check_invariants(&b);
}

/// SD-01: an order executes while slot <= expiry_slot and is pruned (EXPIRED) after it; an expiry
/// already in the past is rejected at placement.
#[test]
fn order_expiry_is_inclusive_of_expiry_slot() {
    let (mut b, mut r) = fresh(16, 2);
    let mut maker = limit(false, 500, 5, 1);
    maker.expiry_slot = 10;
    b.book().place_order(1, &maker, 5, &mut r).unwrap();
    r.events.clear();
    b.book()
        .place_order(2, &limit(true, 500, 1, 1), 10, &mut r)
        .unwrap();
    assert_eq!(
        fills(&mut r),
        vec![(1, 500, 1)],
        "fills at the expiry slot itself"
    );
    b.book()
        .place_order(
            3,
            &Place {
                kind: OrderKind::Ioc,
                ..limit(true, 500, 1, 1)
            },
            11,
            &mut r,
        )
        .unwrap();
    assert!(
        r.events.iter().any(|e| matches!(
            e,
            BookEvent::OrderCancelled {
                reason: CancelReason::Expired,
                size: 4,
                ..
            }
        )),
        "pruned one slot later"
    );
    assert_eq!(
        b.book().place_order(1, &maker, 11, &mut r),
        Err(BookError::BadExpiry)
    );
    check_invariants(&b);
}

/// A reduce-only maker whose position shrinks below its resting size is filled up to what still
/// reduces, then its remainder is cancelled as CLIPPED with only the unfilled lots released.
#[test]
fn reduce_only_maker_is_clipped_at_its_reducible_size() {
    let (mut b, mut r) = fresh(16, 4);
    r.position.insert(1, 10); // long 10: a reduce-only ask may sell up to 10
    let ro = Place {
        reduce_only: true,
        ..limit(false, 500, 8, 1)
    };
    b.book().place_order(1, &ro, 1, &mut r).unwrap();
    r.position.insert(1, 3); // position shrank elsewhere
    r.events.clear();
    b.book()
        .place_order(2, &limit(true, 500, 8, 2), 1, &mut r)
        .unwrap();
    let events = std::mem::take(&mut r.events);
    assert!(
        events.iter().any(|e| matches!(
            e,
            BookEvent::OrderCancelled {
                reason: CancelReason::Clipped,
                size: 5,
                ..
            }
        )),
        "remainder 5 cancelled as CLIPPED: {events:?}"
    );
    assert_eq!(
        b.book().best_ask(),
        NONE,
        "nothing left resting on the ask side"
    );
    let filled: Vec<u64> = events
        .iter()
        .filter_map(|e| {
            if let BookEvent::Fill { size, .. } = e {
                Some(*size)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(filled, vec![3], "fills only what reduces");
    check_invariants(&b);
}

#[derive(Clone, Debug)]
enum Op {
    Place {
        trader: u32,
        kind: u8,
        buy: bool,
        tick: u16,
        size: u64,
        fills: u8,
        expiry: u64,
    },
    Cancel {
        trader: u32,
        pick: usize,
    },
    CancelAll {
        trader: u32,
    },
    Roll {
        by: u64,
    },
    Fail {
        trader: u32,
        on: bool,
    },
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (1u32..5, 0u8..3, any::<bool>(), 498u16..503, 1u64..30, 1u8..9, prop_oneof![Just(0u64), 1u64..20]).prop_map(|(trader, kind, buy, tick, size, fills, expiry)| Op::Place { trader, kind, buy, tick, size, fills, expiry }),
        2 => (1u32..5, any::<usize>()).prop_map(|(trader, pick)| Op::Cancel { trader, pick }),
        1 => (1u32..5).prop_map(|trader| Op::CancelAll { trader }),
        1 => (1u64..4).prop_map(|by| Op::Roll { by }),
        1 => (1u32..5, any::<bool>()).prop_map(|(trader, on)| Op::Fail { trader, on }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, rng_seed: proptest::test_runner::RngSeed::Fixed(0x4552_4f53), ..ProptestConfig::default() })]

    /// Random place/cancel/cancel-all/expiry/failing-maker sequences: after every step the book's
    /// structural invariants hold and it is never left crossed.
    #[test]
    fn book_invariants_hold_after_every_random_step(ops in proptest::collection::vec(op(), 1..120)) {
        let (mut b, mut r) = fresh(512, 8);
        let mut slot = 1u64;
        let mut ids: Vec<u32> = Vec::new();
        for o in ops {
            let saved = (b.clone(), r.clone());
            let res = match o {
                Op::Place { trader, kind, buy, tick, size, fills, expiry } => {
                    let k = [OrderKind::Limit, OrderKind::Ioc, OrderKind::PostOnly][kind as usize];
                    let exp = if expiry == 0 { 0 } else { slot + expiry };
                    b.book().place_order(trader, &Place { kind: k, is_buy: buy, reduce_only: false, tick, size, max_fills: fills, expiry_slot: exp }, slot, &mut r).map(|_| ())
                }
                Op::Cancel { trader, pick } => {
                    let id = if ids.is_empty() { 0 } else { ids[pick % ids.len()] };
                    b.book().cancel(trader, id, &mut r)
                }
                Op::CancelAll { trader } => b.book().cancel_all(trader, &mut r),
                Op::Roll { by } => { slot += by; Ok(()) }
                Op::Fail { trader, on } => { r.fail_maker.insert(trader, on); Ok(()) }
            };
            if res.is_err() {
                (b, r) = saved;
                continue;
            }
            for e in r.events.drain(..) {
                if let BookEvent::OrderPlaced { id, .. } = e { ids.push(id); }
            }
            check_invariants(&b);
            let (bid, ask) = (b.book().best_bid(), b.book().best_ask());
            prop_assert!(bid == NONE || ask == NONE || bid < ask, "crossed book: bid {bid} >= ask {ask}");
        }
    }
}
