//! CP04 coverage invariant under stress (audit fix): a stateful property test over random action
//! sequences on a funding-enabled, calibrated 5x market that starts with a leveraged long
//! (trader 1, cash below zero). Actions: resting and crossing orders
//! from four traders, cancels, index/book price moves and trends, epoch rollovers (funding and premium
//! accrue and are swept), deep bids from a market maker and keeper liquidations, in any order.
//!
//! After every action, whether it succeeded or was rolled back:
//! - INV-04: R_y >= D̄_y + B for y = 0 and y = 1, with D̄ = S + C (stored deficits plus the
//!   funding cushion) and B the unspent funding budget;
//! - every stored deficit equals the reference formula over the account's ledger and
//!   reservations, and the market sums equal the sum of the stored deficits;
//! - cash and lots are conserved (traders + reserve + funding clearing + fees owed =
//!   allocation; lots net to zero) and the vault's custody identity holds.
//!
//! Before every order, admission's market-coverage gate is compared with the reference on that
//! order and on random larger sizes (up to 2^31 lots, which the reserve cannot cover): the gate
//! refuses exactly when the reference says the trial state breaks coverage, and at the
//! reference's largest admissible size it admits that size and refuses one lot more.
//!
//! The reference is `reference/a/coverage.py` (`deficits`, `slacks`), restated below in exact
//! integer arithmetic; it never calls the crate's ledger math. Seed: `0x4552_4f53` (fixed).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::OrderKind;
use eros_math::liquidation::Mode;
use eros_math::pricing::PricingProfile;
use eros_math::types::RejectCode;
use eros_math::{I256, U256};
use eros_risk::admission::TakerInput;
use eros_risk::pod::U256s;
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};
use std::cell::Cell;
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
/// Far enough away that the whole run stays in normal trading (no wind-down stage).
const T: u64 = T0 + 29 * 86_400;
/// `PAYOFF_Q_PER_LOT`.
const U: u128 = 1000 * Q;
const TRADERS: u64 = 4;

// ------------------------------------------------------------------------- the reference

/// `coverage.deficits(Account(lots, cash), Orders(...))`, exact.
fn ref_deficits(
    cash: I256,
    lots: i128,
    bid_value: U256,
    ask_lots: u128,
    ask_value: U256,
    fee: U256,
) -> (U256, U256) {
    let c = cash - fee.as_i256();
    let d0 = bid_value.as_i256() - c;
    let inner = c + I256::from(lots) * I256::from(U) - I256::from(ask_lots) * I256::from(U)
        + ask_value.as_i256();
    let pos = |x: I256| {
        if x > I256::ZERO {
            x.as_u256()
        } else {
            U256::ZERO
        }
    };
    (pos(d0), pos(-inner))
}

/// `coverage.slacks(reserve, d0, d1, cushion, budget) >= 0` on both outcomes.
fn ref_covered(
    reserve_cash: I256,
    reserve_lots: i128,
    d0: U256,
    d1: U256,
    cushion: U256,
    budget: U256,
) -> bool {
    let need0 = (d0 + cushion + budget).as_i256();
    let need1 = (d1 + cushion + budget).as_i256();
    let r1 = reserve_cash + I256::from(reserve_lots) * I256::from(U);
    reserve_cash >= need0 && r1 >= need1
}

/// `value_q(lots, tick)`: lots * tick/1000 * 1000 Q.
fn value_q(lots: u64, tick: u16) -> U256 {
    U256::from(lots) * U256::from(tick) * U256::from(Q)
}

// ------------------------------------------------------------------------- the market

fn market() -> Sim {
    let mut s = Sim::new(TRADERS as usize + 4, T0);
    s.m.price.profile = PricingProfile::FastTestnet as u8;
    let mut l = listing(T0);
    l.scheduled_t = T;
    l.deployment_cap_x = U256s::of(u(5));
    l.funding_enabled = 1;
    s.run(|e| {
        e.init_storage(&addr(TREASURY), T, false, true)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.m.cfg.market_key = MARKET;
        e.init_market(&l, &profile(5, true))
    })
    .unwrap();
    s.custody();
    s.deposit_and_allocate(&addr(LP), 100_000 * 1_000_000);
    s.run(|e| e.on_reserve_allocate(&addr(LP), u(100_000 * 1_000_000)))
        .unwrap();
    for (k, usdc) in [1_000u128, 1_000_000, 1_000_000, 5_000].iter().enumerate() {
        let who = trader(k as u64 + 1);
        s.deposit_and_allocate(&who, usdc * 1_000_000);
        s.run(|e| e.on_allocate(&who, u(usdc * 1_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.leverage_on(T0, END1, Q / 2);
    assert_eq!(s.m.cfg.taker_fee_wad.get(), u(0), "fee-free profile");
    // As in the liquidation workflows: trader 1 takes the largest long the profile admits from
    // trader 2's deep ask, so every sequence starts with a leveraged, under-backed account.
    s.place(
        &trader(2),
        order(OrderKind::PostOnly, false, 500, 20_000_000),
    )
    .unwrap();
    s.place(&trader(1), order(OrderKind::Ioc, true, 500, 20_000_000))
        .unwrap();
    assert!(s.rows[0].acct.value.cash_q.get() < i(0), "leveraged long");
    s.cancel_all(&trader(2)).unwrap();
    s.take_events();
    s
}

// ------------------------------------------------------------------------- invariants

fn check_invariants(s: &mut Sim, step: &str) {
    let a = &s.m.acct;
    let n = a.participant_count as usize;
    let (mut s0, mut s1) = (U256::ZERO, U256::ZERO);
    // Market Q: trader and reserve cash, the funding clearing balance, and the protocol and
    // keeper fees the market owes (a liquidation pays its keeper out of the trader's cash).
    let mut cash = a.reserve.cash_q.get()
        + a.funding_clearing_q.get()
        + a.protocol_fee_q.get().as_i256()
        + a.keeper_payable_q.get().as_i256();
    let mut lots = a.reserve.lots.get();
    for (k, r) in s.rows[..n].iter().enumerate() {
        let v = r.acct.value;
        let o = r.acct.orders;
        let want = ref_deficits(
            v.cash_q.get(),
            v.lots.get(),
            o.bid_value_q.get(),
            o.ask_lots.get(),
            o.ask_value_q.get(),
            o.fee_cap_q.get(),
        );
        assert_eq!(
            (r.acct.deficit0.get(), r.acct.deficit1.get()),
            want,
            "{step}: stored deficits of row {k}"
        );
        s0 += want.0;
        s1 += want.1;
        cash += v.cash_q.get();
        lots += v.lots.get();
    }
    assert_eq!(
        (a.deficit_sum0.get(), a.deficit_sum1.get()),
        (s0, s1),
        "{step}: market deficit sums"
    );
    assert!(
        ref_covered(
            a.reserve.cash_q.get(),
            a.reserve.lots.get(),
            s0,
            s1,
            a.funding_cushion_q.get(),
            a.funding_budget_q.get(),
        ),
        "{step}: INV-04 R_y >= D̄_y + B"
    );
    assert_eq!(
        cash,
        a.allocation_q.get().as_i256(),
        "{step}: cash conserved"
    );
    assert_eq!(lots, 0, "{step}: lots net to zero");
    s.custody_check();
}

#[derive(Default)]
struct Counts {
    gate_checks: Cell<u64>,
    gate_refusals: Cell<u64>,
    boundaries: Cell<u64>,
    admitted: Cell<u64>,
    rolls: Cell<u64>,
    /// Liquidations that closed, paired or took over lots.
    liquidations: Cell<u64>,
}

fn bump(c: &Cell<u64>) {
    c.set(c.get() + 1);
}

/// The reference's verdict on `trader` adding (is_bid, tick, lots) now, from the touch preview
/// the gate uses: the trader's cash after its pending funding and premium, the reserve after
/// the premium it would receive, and the cushion and budget after the funding step.
fn reference_admits(s: &mut Sim, trader: u32, is_bid: bool, tick: u16, lots: u64) -> bool {
    s.run(|e| {
        let at = e.pricing_context()?.economic_time;
        let p = e.preview_accrual(at)?;
        let (funding, premium) = e.acct_projected_accrual(trader, at)?;
        let row = e.row_of_id(trader)?;
        let mut sums = e.combined(trader)?;
        if is_bid {
            sums.bid_value_q += value_q(lots, tick);
        } else {
            sums.ask_lots += u128::from(lots);
            sums.ask_value_q += value_q(lots, tick);
        }
        let a = e.acct(row);
        let cash = a.value.cash_q.get() - funding - premium.as_i256();
        let (d0, d1) = ref_deficits(
            cash,
            a.value.lots.get(),
            sums.bid_value_q,
            sums.ask_lots,
            sums.ask_value_q,
            sums.fee_cap_q,
        );
        let m = &e.m.acct;
        let cushion = p.cushion_q
            - if funding > I256::ZERO {
                funding.as_u256()
            } else {
                U256::ZERO
            };
        Ok(ref_covered(
            p.reserve_cash_q + premium.as_i256(),
            m.reserve.lots.get(),
            m.deficit_sum0.get() - a.deficit0.get() + d0,
            m.deficit_sum1.get() - a.deficit1.get() + d1,
            cushion,
            p.budget_q,
        ))
    })
    .unwrap()
}

/// Admission's market-coverage verdict on the same trial (true = not refused for coverage).
fn gate_admits(s: &mut Sim, trader: u32, is_bid: bool, tick: u16, lots: u64) -> bool {
    let t = TakerInput {
        trader,
        is_bid,
        limit_tick: tick,
        requested_lots: lots,
        reduce_only: false,
    };
    let (_, why) = s
        .run(|e| {
            let c = e.pricing_context()?;
            e.admit_with(&c, &t, lots)
        })
        .unwrap();
    why != RejectCode::MarketCoverage
}

fn check_gate(s: &mut Sim, c: &Counts, trader: u32, is_bid: bool, tick: u16, sizes: &[u64]) {
    for &lots in sizes {
        let want = reference_admits(s, trader, is_bid, tick, lots);
        assert_eq!(
            gate_admits(s, trader, is_bid, tick, lots),
            want,
            "coverage gate vs reference: trader {trader} bid {is_bid} tick {tick} lots {lots}"
        );
        bump(&c.gate_checks);
        if !want {
            bump(&c.gate_refusals);
        }
    }
    // The boundary: the reference's largest admissible size passes; one lot more is refused.
    let (mut lo, mut hi) = (0u64, 1u64 << 31);
    if reference_admits(s, trader, is_bid, tick, hi) {
        return;
    }
    while hi - lo > 1 {
        let mid = lo + (hi - lo) / 2;
        if reference_admits(s, trader, is_bid, tick, mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if lo > 0 {
        assert!(gate_admits(s, trader, is_bid, tick, lo), "boundary {lo}");
    }
    assert!(!gate_admits(s, trader, is_bid, tick, hi), "boundary {hi}");
    bump(&c.boundaries);
}

// ------------------------------------------------------------------------- actions

#[derive(Clone, Debug)]
enum Action {
    Place {
        k: u64,
        buy: bool,
        ioc: bool,
        dtick: i32,
        lots: u64,
        probe: u64,
    },
    CancelAll {
        k: u64,
    },
    /// Index and book together by `dp` ticks over 120 s (within the movement limit).
    Move {
        dp: i32,
    },
    /// `steps` moves of 30 ticks in one direction, 130 s apart (never more than 0.10 within
    /// 300 s, so the movement restriction stays off): pushes leveraged accounts under water.
    Trend {
        up: bool,
        steps: u32,
    },
    /// Feed through the epoch end and run the rollover (funding and premium are swept).
    Roll,
    Liquidate {
        k: u64,
    },
    /// Trader 3 rests deep bids just below the price (liquidity a liquidation can close into).
    Bids,
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        5 => (1..=TRADERS, any::<bool>(), any::<bool>(), -60i32..=60, 1u64..=20_000_000, 1u64..(1 << 31))
            .prop_map(|(k, buy, ioc, dtick, lots, probe)| Action::Place { k, buy, ioc, dtick, lots, probe }),
        1 => (1..=TRADERS).prop_map(|k| Action::CancelAll { k }),
        2 => (-30i32..=30).prop_map(|dp| Action::Move { dp }),
        1 => (any::<bool>(), 1u32..=10).prop_map(|(up, steps)| Action::Trend { up, steps }),
        1 => Just(Action::Roll),
        2 => (1..=TRADERS).prop_map(|k| Action::Liquidate { k }),
        1 => Just(Action::Bids),
    ]
}

/// Current price in ticks (the last fed index).
struct World {
    s: Sim,
    p: i32,
}

impl World {
    fn apply(&mut self, a: &Action, c: &Counts) {
        let s = &mut self.s;
        match *a {
            Action::Place {
                k,
                buy,
                ioc,
                dtick,
                lots,
                probe,
            } => {
                let tick = (self.p + dtick).clamp(1, 999) as u16;
                let trader = k as u32;
                check_gate(s, c, trader, buy, tick, &[lots, probe]);
                let kind = if ioc {
                    OrderKind::Ioc
                } else {
                    OrderKind::PostOnly
                };
                if s.place(&support::trader(k), order(kind, buy, tick, lots))
                    .is_ok()
                {
                    bump(&c.admitted);
                }
            }
            Action::CancelAll { k } => {
                let _ = s.cancel_all(&support::trader(k));
            }
            Action::Move { dp } => {
                self.p = (self.p + dp).clamp(150, 850);
                let price = self.p as u128 * Q / 1000;
                let t = s.host.now + 10;
                s.feed(t, t + 120, price, price);
            }
            Action::Trend { up, steps } => {
                for _ in 0..steps {
                    self.p = (self.p + if up { 30 } else { -30 }).clamp(150, 850);
                    let price = self.p as u128 * Q / 1000;
                    let t = s.host.now + 10;
                    s.feed(t, t + 120, price, price);
                }
            }
            Action::Roll => {
                let end = s.m.acct.epoch.end;
                let price = self.p as u128 * Q / 1000;
                let t = s.host.now + 10;
                if end > t {
                    s.feed(t, end, price, price);
                }
                s.host.now = s.host.now.max(end);
                s.roll();
                s.feed(s.host.now + 10, s.host.now + 70, price, price);
                bump(&c.rolls);
            }
            Action::Bids => {
                for d in 1..=4 {
                    let tick = (self.p - 10 * d).clamp(1, 999) as u16;
                    let _ = s.place(
                        &support::trader(3),
                        order(OrderKind::PostOnly, true, tick, 5_000_000),
                    );
                }
            }
            Action::Liquidate { k } => {
                if let Ok(r) = s.liquidate(&addr(KEEPER), k as u32, 1_000_000, 8, 0) {
                    if r.book_lots > 0 || r.paired_lots > 0 || r.mode == Mode::Takeover {
                        bump(&c.liquidations);
                    }
                }
            }
        }
        s.take_events();
    }
}

#[test]
fn coverage_invariant_holds_and_admission_refuses_exactly_what_would_break_it() {
    let base = market();
    let counts = Counts::default();
    let mut runner = TestRunner::new(Config {
        cases: 256,
        rng_seed: RngSeed::Fixed(0x4552_4f53),
        failure_persistence: None,
        ..Config::default()
    });
    runner
        .run(&proptest::collection::vec(action(), 1..40), |actions| {
            let mut w = World {
                s: base.clone(),
                p: 500,
            };
            check_invariants(&mut w.s, "start");
            for (n, a) in actions.iter().enumerate() {
                w.apply(a, &counts);
                check_invariants(&mut w.s, &format!("after action {n} {a:?}"));
            }
            Ok(())
        })
        .unwrap();
    // The run must have exercised both sides of the gate and every kind of state change.
    let c = &counts;
    eprintln!(
        "gate checks {}, refused for coverage {}, boundaries {}, orders admitted {}, rolls {}, liquidations {}",
        c.gate_checks.get(),
        c.gate_refusals.get(),
        c.boundaries.get(),
        c.admitted.get(),
        c.rolls.get(),
        c.liquidations.get()
    );
    assert!(c.gate_refusals.get() > 0 && c.gate_refusals.get() < c.gate_checks.get());
    assert!(c.boundaries.get() > 0 && c.admitted.get() > 0 && c.rolls.get() > 0);
    assert!(c.liquidations.get() > 0, "some liquidation must move lots");
}
