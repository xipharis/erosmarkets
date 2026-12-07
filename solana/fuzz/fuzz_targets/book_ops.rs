//! The order book under random place / cancel / cancel-all / slot advance / failing-maker
//! sequences against the scripted risk double of its tests. After every accepted step the book's
//! structural invariants hold (the tests' `check_invariants`) and it is never crossed.
#![no_main]
#![allow(clippy::arithmetic_side_effects)]

#[path = "../../crates/eros-book/tests/support/mod.rs"]
mod support;

use eros_book::*;
use libfuzzer_sys::fuzz_target;
use support::{check_invariants, BookBuf, MockRisk};

fuzz_target!(|data: &[u8]| {
    let mut b = BookBuf::new(64);
    let mut r = MockRisk::default();
    b.book().init(8, &mut r).unwrap();
    r.events.clear();
    let (mut slot, mut ids) = (1u64, Vec::<u32>::new());
    for op in data.chunks_exact(6) {
        let trader = u32::from(op[1] % 4) + 1;
        let saved = (b.clone(), r.clone());
        let res = match op[0] % 6 {
            0 | 1 => {
                let kind =
                    [OrderKind::Limit, OrderKind::Ioc, OrderKind::PostOnly][usize::from(op[2] % 3)];
                let p = Place {
                    kind,
                    is_buy: op[2] & 0x80 != 0,
                    reduce_only: false,
                    // Ticks near one price so orders meet; sometimes the whole 1..999 range.
                    tick: if op[3] & 0x80 != 0 {
                        u16::from(op[3] & 0x7f) * 7 + 1
                    } else {
                        495 + u16::from(op[3] % 10)
                    },
                    size: u64::from(op[4]) + 1,
                    max_fills: op[5] % 9,
                    expiry_slot: if op[5] & 0x80 != 0 {
                        slot + u64::from(op[5] & 0x0f)
                    } else {
                        0
                    },
                };
                b.book().place_order(trader, &p, slot, &mut r).map(|_| ())
            }
            2 => {
                let id = if ids.is_empty() {
                    u32::from(op[2])
                } else {
                    ids[usize::from(op[2]) % ids.len()]
                };
                b.book().cancel(trader, id, &mut r)
            }
            3 => b.book().cancel_all(trader, &mut r),
            4 => {
                slot += u64::from(op[2] % 4);
                Ok(())
            }
            _ => {
                r.fail_maker.insert(trader, op[2] & 1 == 1);
                Ok(())
            }
        };
        if res.is_err() {
            (b, r) = saved;
            continue;
        }
        for e in r.events.drain(..) {
            if let BookEvent::OrderPlaced { id, .. } = e {
                ids.push(id);
            }
        }
        check_invariants(&b);
        let (bid, ask) = (b.book().best_bid(), b.book().best_ask());
        assert!(
            bid == NONE || ask == NONE || bid < ask,
            "crossed book: bid {bid} >= ask {ask}"
        );
    }
});
