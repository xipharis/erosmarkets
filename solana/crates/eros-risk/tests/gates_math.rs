//! CP04g gate equivalence, math gates G0–G2 (contracts/test/gates/G0..G2.t.sol), with the same
//! fixtures (`RiskFixture.profile(5, true)`) and expected values. On Solana the "A" and "B"
//! libraries are one kernel (`eros-math`), so the "both lanes agree" checks become checks that
//! the engine's two call sites (`ledger` vs `margin`, `funding::rate` vs `pricing::funding_rate`)
//! agree.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::admission::{self as oa, Account, CoverageInput, OrderSums, Pricing};
use eros_math::funding::{self, Segment, Tariff};
use eros_math::ledger::{self, Orders, Value};
use eros_math::lifecycle;
use eros_math::margin;
use eros_math::num::{ceil_div, floor_div, mul_div, mul_div_up, sqrt_up};
use eros_math::pricing;
use eros_math::types::{
    self as mt, AccountingState, FinalOutcome, OracleOutcome, RejectCode, Side,
};
use eros_math::{I256, U256};
use eros_risk::config::ParamsView;
use support::*;

const USDC: u128 = 1_000_000 * Q; // Q per USDC
const T29: u64 = 29 * 86_400;

/// The view borrows its profile; a fixture leaks one per call (tests only).
fn p5() -> ParamsView<'static> {
    ParamsView::of(Box::leak(Box::new(profile(5, true))))
}

/// A deterministic stream for the ported fuzz properties (fixed seed, as every CP property).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }
}

// ------------------------------------------------------------------------------ G0

#[test]
fn g0_units_and_enum_ordinals_identical() {
    assert_eq!(eros_math::num::Q, u(Q));
    assert_eq!(mt::PAYOFF_Q_PER_LOT, u(1000 * Q));
    assert_eq!(mt::LOTS_PER_CLAIM, u(1000));
    assert_eq!((mt::MIN_TICK, mt::MAX_TICK), (1, 999));
    assert_eq!(eros_math::num::MAX_POSITION_LOTS, u(1 << 40));
    assert_eq!(mt::Q_PER_USDC, u(USDC));
    assert_eq!(
        [
            AccountingState::Ready as u8,
            AccountingState::RolloverSweep as u8,
            AccountingState::FloorSweep as u8,
            AccountingState::HaltSweep as u8
        ],
        [0, 1, 2, 3]
    );
    assert_eq!(
        [
            FinalOutcome::Unset as u8,
            FinalOutcome::No as u8,
            FinalOutcome::Yes as u8,
            FinalOutcome::Invalid as u8
        ],
        [0, 1, 2, 3]
    );
    assert_eq!((Side::Buy as u8, Side::Sell as u8), (0, 1));
}

#[test]
fn g0_oracle_mapping_agrees() {
    // Oracle {NONE, YES, NO, INVALID} maps explicitly, never by ordinal cast.
    assert_eq!(
        mt::from_binary_y(1).unwrap(),
        mt::from_oracle_outcome(OracleOutcome::Yes).unwrap()
    );
    assert_eq!(
        mt::from_binary_y(0).unwrap(),
        mt::from_oracle_outcome(OracleOutcome::No).unwrap()
    );
    assert_eq!(
        mt::from_oracle_outcome(OracleOutcome::Invalid).unwrap(),
        FinalOutcome::Invalid
    );
    assert!(mt::from_oracle_outcome(OracleOutcome::None).is_err());
    assert!(mt::from_binary_y(2).is_err());
}

#[test]
fn g0_rounding_conventions() {
    assert_eq!(floor_div(i(-7), i(2)).unwrap(), i(-4));
    assert_eq!(ceil_div(i(-7), i(2)).unwrap(), i(-3));
    assert_eq!(floor_div(i(7), i(2)).unwrap(), i(3));
    assert_eq!(ceil_div(i(7), i(2)).unwrap(), i(4));
    assert_eq!(mul_div(u(7), u(1), u(2)).unwrap(), u(3));
    assert_eq!(mul_div_up(u(7), u(1), u(2)).unwrap(), u(4));
    assert_eq!(sqrt_up(u(2)).unwrap(), u(2));
    // The funding rate is the only truncation toward zero (DEC-02).
    assert_eq!(
        funding::rate(u(62 * Q / 100), u(6 * Q / 10)).unwrap(),
        i(231_481_481_481_481)
    );
    assert_eq!(
        funding::rate(u(55 * Q / 100), u(6 * Q / 10)).unwrap(),
        i(-231_481_481_481_481)
    );
}

#[test]
fn g0_shared_smoke_fixture() {
    // G01: 17 lots @ 613.
    let (b, _) = ledger::fill(&Value::default(), &Value::default(), 17, 613, u(0), u(0)).unwrap();
    assert_eq!(b.cash_q, i(-10_421 * Q as i128));
    // G02 / G03: ledger endpoints and equity agree with the margin layer's.
    for (cash, lots) in [
        (-480_000_000 * Q as i128, 1_000_000i128),
        (700_000_000 * Q as i128, -1_000_000),
    ] {
        let v = Value {
            lots,
            cash_q: i(cash),
        };
        assert_eq!(
            ledger::endpoints(&v).unwrap(),
            margin::endpoints(i(cash), i(lots)).unwrap()
        );
        assert_eq!(
            ledger::equity(&v, u(6 * Q / 10)).unwrap(),
            margin::mark_equity_q(i(cash), i(lots), u(6 * Q / 10)).unwrap()
        );
    }
    let (d0, _) = ledger::deficits(
        &Value {
            lots: 1_000_000,
            cash_q: i(-480_000_000 * Q as i128),
        },
        &Orders::default(),
    )
    .unwrap();
    assert_eq!(d0, u(480_000_000 * Q));
    // G10: an oversized ask leaves a YES deficit of 35,000 atoms.
    let o = Orders {
        ask_lots: 2300,
        ask_value_q: u(2300 * 550 * Q),
        ..Orders::default()
    };
    let (_, d1) = ledger::deficits(
        &Value {
            lots: 1000,
            cash_q: i(0),
        },
        &o,
    )
    .unwrap();
    assert_eq!(d1, u(35_000 * Q));
}

#[test]
fn g0_funding_rate_and_endpoint_functions_agree() {
    let mut r = Lcg(0x4552_4f53);
    for _ in 0..2_000 {
        let iw = 1 + u128::from(r.next()) % (Q - 1);
        let qw = u128::from(r.next()) % (Q + 1);
        assert_eq!(
            funding::rate(u(qw), u(iw)).unwrap(),
            pricing::funding_rate(u(qw), u(iw)).unwrap()
        );
        let lots = (r.next() as i64 as i128) % (1 << 40);
        let cash = ((u128::from(r.next()) << 64 | u128::from(r.next())) as i128) >> 1;
        let v = Value {
            lots,
            cash_q: i(cash),
        };
        assert_eq!(
            ledger::endpoints(&v).unwrap(),
            margin::endpoints(i(cash), i(lots)).unwrap()
        );
    }
}

// ------------------------------------------------------------------------------ G1

#[test]
fn g1_directed_primitives() {
    let mut r = Lcg(0x4552_4f53_0001);
    for _ in 0..2_000 {
        let (x, y) = (u128::from(r.next()), u128::from(r.next()));
        let d = 1 + u128::from(r.next());
        let p = u(x) * u(y);
        assert_eq!(mul_div(u(x), u(y), u(d)).unwrap(), p / u(d));
        assert_eq!(
            mul_div_up(u(x), u(y), u(d)).unwrap(),
            p / u(d) + u(u128::from(p % u(d) != u(0)))
        );
        let s = sqrt_up(u(x)).unwrap();
        assert!(s * s >= u(x) && (s == u(0) || (s - u(1)) * (s - u(1)) < u(x)));
        let (a, b) = (i(r.next() as i64 as i128), i((r.next() as i64 as i128) | 1));
        let (f, c) = (floor_div(a, b).unwrap(), ceil_div(a, b).unwrap());
        if b > i(0) {
            assert!(f * b <= a && (f + i(1)) * b > a && c * b >= a && (c - i(1)) * b < a);
        } else {
            assert!(f * b >= a && (f + i(1)) * b < a && c * b <= a && (c - i(1)) * b > a);
        }
        assert!(c - f <= i(1));
    }
}

#[test]
fn g1_combined_trace_replay() {
    // reference/integration/combined_trace.py steps 2-4.
    let (alice, bob) = ledger::fill(
        &Value {
            lots: 0,
            cash_q: i(120 * USDC as i128),
        },
        &Value {
            lots: 0,
            cash_q: i(400 * USDC as i128),
        },
        1_000_000,
        600,
        u(0),
        u(0),
    )
    .unwrap();
    assert_eq!(alice.cash_q, i(-(480 * USDC as i128)));
    assert_eq!(bob.cash_q, i(1000 * USDC as i128));
    let (d0, _) = ledger::deficits(&alice, &Orders::default()).unwrap();
    assert_eq!(d0, u(480 * USDC));
    let (s0, s1) = ledger::slacks(
        &Value {
            lots: 0,
            cash_q: i(100_000 * USDC as i128),
        },
        d0,
        u(0),
        u(0),
        u(0),
    )
    .unwrap();
    assert_eq!(
        (s0, s1),
        (i(99_520 * USDC as i128), i(100_000 * USDC as i128))
    );
    let m = margin::side_margin(
        u(1_000_000),
        true,
        u(6 * Q / 10),
        u(u128::from(T29)),
        u(0),
        &p5().get(),
    )
    .unwrap();
    assert_eq!(m.im_q, u(120 * USDC));
    let r = funding::rate(u(62 * Q / 100), u(6 * Q / 10)).unwrap();
    assert_eq!(r, i(231_481_481_481_481));
    assert_eq!(
        pricing::funding_rate(u(62 * Q / 100), u(6 * Q / 10)).unwrap(),
        r
    );
    let fd = funding::advance(600, r, u(1_000_000), 0, u(u128::MAX)).unwrap();
    assert_eq!(fd.index_q, i(138_888_888_888_888_600));
    assert_eq!(fd.trader_payer_q, u(1_000_000) * fd.index_q.as_u256());
}

// ------------------------------------------------------------------------------ G2

fn cov(cash: I256, lots: I256, s: &OrderSums, reserve_q: U256) -> CoverageInput {
    let o = Orders {
        bid_lots: s.bid_lots,
        bid_value_q: s.bid_value_q,
        ask_lots: s.ask_lots,
        ask_value_q: s.ask_value_q,
        fee_cap_q: s.fee_cap_q,
    };
    let (d0, d1) = ledger::deficits(
        &Value {
            lots: lots.as_i128(),
            cash_q: cash,
        },
        &o,
    )
    .unwrap();
    let (s0, s1) = ledger::slacks(
        &Value {
            lots: 0,
            cash_q: reserve_q.as_i256(),
        },
        d0,
        d1,
        u(0),
        u(0),
    )
    .unwrap();
    CoverageInput {
        d0_q: d0,
        d1_q: d1,
        deficit_cap_q: reserve_q / u(50),
        market_ok: s0 >= i(0) && s1 >= i(0),
    }
}

fn admit(cash_usdc: u128, s: &OrderSums, reserve_usdc: u128) -> (bool, RejectCode) {
    let cash = i((cash_usdc * USDC) as i128);
    let pr = Pricing {
        q_wad: u(6 * Q / 10),
        secs_to_t: u(u128::from(T29)),
        now_ts: u(0),
    };
    oa::admit(
        &Account {
            cash_q: cash,
            lots: i(0),
        },
        s,
        &pr,
        &p5().get(),
        &cov(cash, i(0), s, u(reserve_usdc * USDC)),
    )
    .unwrap()
}

#[test]
fn g2_direct_5x_entry_and_short_100_vs_80() {
    let bid = oa::add_order(OrderSums::default(), true, u(1_000_000), 600, u(0)).unwrap();
    assert!(admit(120, &bid, 100_000).0, "5x bid admitted with coverage");
    assert!(!admit(119, &bid, 100_000).0, "119 USDC is below IM 120");
    assert_eq!(admit(120, &bid, 479), (false, RejectCode::MarketCoverage));
    let ask = oa::add_order(OrderSums::default(), false, u(1_000_000), 600, u(0)).unwrap();
    assert!(admit(100, &ask, 100_000).0, "100 USDC short admitted");
    assert!(
        !admit(80, &ask, 100_000).0,
        "80 USDC short rejected at 29 days"
    );
}

#[test]
fn g2_all_prefix_envelope_monotone() {
    let pr = Pricing {
        q_wad: u(6 * Q / 10),
        secs_to_t: u(u128::from(T29)),
        now_ts: u(0),
    };
    let mut prev = u(0);
    for k in 1..=64u128 {
        let bid = oa::add_order(OrderSums::default(), true, u(k * 15_625), 600, u(0)).unwrap();
        let (im, _) = oa::im_upper_q(i(0), &bid, &pr, &p5().get()).unwrap();
        assert!(im >= prev);
        prev = im;
    }
    assert_eq!(prev, u(120 * USDC), "1,000,000 lots: the fixture's IM");
}

#[test]
fn g2_reserve_funding_payer_receiver_and_neutral_premium() {
    let payer =
        funding::advance(1, i(10 * Q as i128), u(100_000), 40_000, u(10u128.pow(30))).unwrap();
    let receiver =
        funding::advance(1, i(10 * Q as i128), u(100_000), -40_000, u(10u128.pow(30))).unwrap();
    assert_eq!(
        payer.flow_q.as_i256() - payer.reserve_payment_q - payer.trader_payer_q.as_i256(),
        i(0)
    );
    assert_eq!(
        receiver.flow_q.as_i256() - receiver.reserve_payment_q - receiver.trader_payer_q.as_i256(),
        i(4 * 10i128.pow(23))
    );
    let s = Segment {
        principal_cash_q: i(-(480 * USDC as i128)),
        lots: 1_000_000,
        rate_q_per_lot_sec: i(231_481_481_481_481),
        start: 0,
        funding_stop: 3600,
        surcharge_until: 6 * 3600,
    };
    let t = Tariff {
        hazard0_wad_per_day: u(Q / 10_000),
        hazard1_wad_per_day: u(Q / 10_000),
        load_wad: u(Q),
    };
    let half = funding::cumulative(&s, &t, 300).unwrap();
    let full = funding::cumulative(&s, &t, 600).unwrap();
    assert!(full >= half);
    // The combined reference trace charges ceil(exact) = 2,667,052,469,135,802,468,334 Q.
    assert_eq!(
        full,
        U256::from_str_radix("2667052469135802468334", 10).unwrap()
    );
}

#[test]
fn g2_halt_cutoffs_and_payoff_modes() {
    assert_eq!(lifecycle::accrual_cutoff(1000, 3600, 0), 1000);
    assert_eq!(lifecycle::accrual_cutoff(5000, 3600, 0), 3600);
    assert_eq!(lifecycle::accrual_cutoff(5000, 3600, 3600), 3600);
    assert_eq!(lifecycle::economic_halt_at(10_000, 4000), 4000);
    assert_eq!(lifecycle::economic_halt_at(10_000, 0), 10_000);
    let alice = Value {
        lots: 1_000_000,
        cash_q: i(-(480 * USDC as i128)),
    };
    let bob = Value {
        lots: -1_000_000,
        cash_q: i(700 * USDC as i128),
    };
    let pay = |p: u128| {
        ledger::payout_atoms(ledger::raw_claim_q(&alice, u(p)).unwrap()).unwrap()
            + ledger::payout_atoms(ledger::raw_claim_q(&bob, u(p)).unwrap()).unwrap()
    };
    assert_eq!(
        (pay(0), pay(Q), pay(Q / 2)),
        (u(700_000_000), u(520_000_000), u(220_000_000))
    );
}
