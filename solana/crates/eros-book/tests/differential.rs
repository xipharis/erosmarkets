//! Differential replay (CP03): one 900-action scripted session — six traders on a 5-tick band,
//! LIMIT/IOC/POST_ONLY, reduce-only clipping, self-trades, slot expiry, cancel-all epochs, batches
//! with stale cancels, forced (liquidation) IOCs, failing makers, a stopping taker, stage and
//! minimum-size changes — replayed on the unchanged Solidity book (`BookHarness`) and on
//! `eros-book` with the ported scripted hooks. Every event, return value, revert and the final book
//! must be identical, line for line. After every successful action the Rust book's structural
//! invariants are checked as well.
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)] // test-side: scripted values are small

mod support;

use eros_book::*;
use eros_math::types::Side;
use support::{check_invariants, err_name, line, BookBuf, MockRisk, Stage};

fn sample() -> serde_json::Value {
    serde_json::from_str(include_str!("vectors/book_sample.json")).unwrap()
}

fn kind(k: u64) -> OrderKind {
    match k {
        0 => OrderKind::Limit,
        1 => OrderKind::Ioc,
        _ => OrderKind::PostOnly,
    }
}

#[test]
fn rust_book_replays_the_solidity_session_identically() {
    let d = sample();
    let traders = u32::try_from(d["traders"].as_u64().unwrap()).unwrap();
    let max_fills = u8::try_from(d["max_fills"].as_u64().unwrap()).unwrap();
    let mut buf = BookBuf::new(4096);
    let mut risk = MockRisk::default();
    let mut out: Vec<String> = Vec::new();
    let mut ids: Vec<u32> = Vec::new();
    let mut slot: u64 = 1;

    buf.book().init(max_fills, &mut risk).unwrap();
    for t in 1..=traders {
        buf.book().cancel_all(t, &mut risk).unwrap();
    }
    for e in risk.events.drain(..) {
        out.push(line(&e));
    }

    for (i, a) in d["actions"].as_array().unwrap().iter().enumerate() {
        let r: Vec<u64> = a
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap())
            .collect();
        let id_at = |ids: &Vec<u32>, k: u64| {
            if ids.is_empty() {
                0
            } else {
                ids[(k as usize) % ids.len()]
            }
        };
        let trader = u32::try_from(r[1]).unwrap_or(0);
        // Snapshot: a failed action rolls back state and discards its events, as an EVM revert
        // (and a failed Solana transaction) would.
        let (saved_buf, saved_risk) = (buf.clone(), risk.clone());
        let result: Result<String, BookError<support::MockError>> = match r[0] {
            0 => {
                let p = Place {
                    kind: kind(r[2]),
                    is_buy: r[3] == 1,
                    reduce_only: r[4] == 1,
                    tick: r[5] as u16,
                    size: r[6],
                    max_fills: r[7] as u8,
                    expiry_slot: r[8],
                };
                buf.book()
                    .place_order(trader, &p, slot, &mut risk)
                    .map(|id| id.to_string())
            }
            1 => buf
                .book()
                .cancel(trader, id_at(&ids, r[2]), &mut risk)
                .map(|()| "0".into()),
            2 => buf
                .book()
                .cancel_all(trader, &mut risk)
                .map(|()| "0".into()),
            3 => {
                let ps = [
                    Place {
                        kind: OrderKind::Limit,
                        is_buy: r[3] == 1,
                        reduce_only: false,
                        tick: r[4] as u16,
                        size: r[5],
                        max_fills: r[8] as u8,
                        expiry_slot: 0,
                    },
                    Place {
                        kind: OrderKind::PostOnly,
                        is_buy: r[6] == 1,
                        reduce_only: false,
                        tick: r[7] as u16,
                        size: r[5],
                        max_fills: 1,
                        expiry_slot: 0,
                    },
                ];
                let mut got = [0u32; 2];
                buf.book()
                    .batch(trader, &[id_at(&ids, r[2])], &ps, slot, &mut got, &mut risk)
                    .map(|()| format!("{},{}", got[0], got[1]))
            }
            4 => {
                slot = r[1];
                Ok("0".into())
            }
            5 => {
                risk.fail_maker.insert(trader, r[2] == 1);
                Ok("0".into())
            }
            6 => {
                risk.stop_taker = r[1] == 1;
                Ok("0".into())
            }
            7 => {
                risk.position.insert(trader, i128::from(r[2]) - 1000);
                Ok("0".into())
            }
            8 => {
                risk.stage = [Stage::Open, Stage::ReduceOnly, Stage::Halted][r[1] as usize];
                Ok("0".into())
            }
            9 => {
                risk.min_size = r[1];
                Ok("0".into())
            }
            _ => {
                let req = OrderRequest {
                    trader,
                    side: if r[2] == 1 { Side::Buy } else { Side::Sell },
                    kind: OrderKind::Ioc,
                    limit_tick: r[3] as u16,
                    requested_lots: r[4],
                    expiry_slot: 0,
                    reduce_only: true,
                    max_steps: r[5] as u16,
                };
                buf.book()
                    .place_forced(&req, slot, &mut risk)
                    .map(|(f, x)| format!("{f},{x}"))
            }
        };
        match result {
            Ok(ret) => {
                out.push(format!("R|{i}|ok|{ret}"));
                for e in risk.events.drain(..) {
                    if let BookEvent::OrderPlaced { id, .. } = e {
                        ids.push(id);
                    }
                    out.push(line(&e));
                }
                check_invariants(&buf);
            }
            Err(e) => {
                buf = saved_buf;
                risk = saved_risk;
                out.push(format!("R|{i}|revert|{}", err_name(&e)));
            }
        }
    }

    // Final state: non-empty levels, every slot, free list head, positions.
    for side in [ASK, BID] {
        for tick in 1..=999usize {
            let lv = buf.levels[tick][side];
            if lv.head != 0 {
                out.push(format!(
                    "S|Lvl|{side}|{tick}|{}|{}|{}",
                    lv.head,
                    lv.tail,
                    lv.size()
                ));
            }
        }
    }
    for s in 1..buf.hdr.len as usize {
        let o = buf.orders[s];
        out.push(format!(
            "S|Ord|{s}|{}|{}|{}|{}|{}|{}|{}",
            o.owner, o.size, o.tick, o.flags, o.gen, o.next, o.prev
        ));
    }
    out.push(format!("S|Free|{}", buf.hdr.free_head));
    for t in 1..=traders {
        out.push(format!(
            "S|Pos|{t}|{}",
            risk.position.get(&t).copied().unwrap_or(0)
        ));
    }

    let want: Vec<String> = d["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    for (k, (g, w)) in out.iter().zip(want.iter()).enumerate() {
        assert_eq!(g, w, "first difference at line {k}");
    }
    assert_eq!(out.len(), want.len(), "line count differs");
    assert!(
        want.iter().filter(|l| l.starts_with("L|Fill")).count() > 100,
        "session must be fill-heavy"
    );
}
