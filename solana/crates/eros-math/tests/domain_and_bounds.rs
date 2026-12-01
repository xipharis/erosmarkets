//! Domain-failure and boundary workflows (CP02).
//! - Every risk-domain failure yields full backing (MM = IM = worst loss): never a smaller margin,
//!   never a panic.
//! - Every unit or bound violation is a typed error: never a wrap.
//! - IM is monotone in size (the all-prefix admission envelope depends on it).
#![allow(clippy::arithmetic_side_effects)]

use eros_math::margin::{self as mg, Envelope, RiskParams, Template};
use eros_math::num::{self, MathError, WAD};
use eros_math::{ledger, I256, U256};
use proptest::prelude::*;

const H: [u64; 1] = [1_000_000_000_000];
const S: [U256; 1] = [U256::ZERO];

fn env() -> Envelope<'static> {
    Envelope {
        h_secs: &H,
        sigma_wad: &S,
        valid_from: 0,
        valid_until: u64::MAX,
    }
}

fn base() -> RiskParams<'static> {
    RiskParams {
        h0_secs: U256::new(300),
        absorption_claims_per_min: U256::new(1000),
        queue_secs: U256::ZERO,
        hazard0_wad_per_day: U256::new(100_000_000_000_000),
        hazard1_wad_per_day: U256::new(100_000_000_000_000),
        epsilon_wad: U256::new(10_000_000_000_000_000),
        gamma_wad: U256::new(1_500_000_000_000_000_000),
        s_wad: U256::new(5_000_000_000_000_000),
        lambda_wad_per_claim: U256::new(1_000_000_000_000),
        template: Template::Scheduled,
        calibrated: true,
        deployment_cap_x: U256::new(5),
        realized: env(),
        template_env: env(),
    }
}

/// Worst loss |x| * 1000 * w, w = q (long) or 1 - q (short): derived by hand from spec §4.2.
fn worst(lots: u128, is_long: bool, q: U256) -> U256 {
    U256::new(lots) * U256::new(1000) * if is_long { q } else { WAD - q }
}

/// `strict`: the base profile is not already full-backed at this size and price, so the injected
/// failure must be the reported reason. Otherwise an earlier check (e.g. the base hazard at a
/// ~766-day horizon for 2^40 lots) legitimately fires first, as in Solidity's check order.
fn assert_full(
    m: &mg::Margin,
    lots: u128,
    is_long: bool,
    q: U256,
    reason: u8,
    strict: bool,
    what: &str,
) {
    let w = worst(lots, is_long, q);
    assert!(m.full_backing, "{what}: must require full backing");
    if strict {
        assert_eq!(m.reason, reason, "{what}: reason");
    }
    assert_eq!(
        (m.mm_q, m.im_q, m.worst_q),
        (w, w, w),
        "{what}: MM = IM = worst loss"
    );
}

/// Sweep every calibration failure edge for both sides and several sizes and prices.
#[test]
fn calibration_failures_fall_back_to_full_backing() {
    let q_grid = [
        U256::new(1_000_000_000_000_000),
        U256::new(600_000_000_000_000_000),
        U256::new(999_000_000_000_000_000),
    ];
    let nonmono_h = [10u64, 5];
    let nonmono_s = [U256::ONE, U256::ONE];
    let short_h = [1u64];
    let mut strict_cases = 0;
    for &lots in &[1u128, 1000, 1_000_000, 1 << 40] {
        for &is_long in &[true, false] {
            for &q in &q_grid {
                let secs = U256::new(86_400);
                let at = |p: &RiskParams<'_>, now: u64| {
                    mg::side_margin(U256::new(lots), is_long, q, secs, U256::from(now), p).unwrap()
                };
                let strict = !at(&base(), 0).full_backing;
                strict_cases += usize::from(strict);

                // a0 + a1 >= 1: hazards so large that both jump probabilities cap at 1.
                let mut p = base();
                p.hazard0_wad_per_day = U256::new(1u128 << 120);
                p.hazard1_wad_per_day = U256::new(1u128 << 120);
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_HAZARD_DOMAIN,
                    strict,
                    "a0+a1>=1",
                );

                // Adverse probability >= epsilon on the trader's own side only: 100/day over a
                // >= 300 s horizon is >= 34% (> eps = 1%) while a0 + a1 stays below 1.
                let mut p = base();
                let big = WAD * U256::new(100);
                if is_long {
                    p.hazard0_wad_per_day = big
                } else {
                    p.hazard1_wad_per_day = big
                }
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_HAZARD_DOMAIN,
                    strict,
                    "a_adv>=eps",
                );

                // Missing calibration: empty, non-monotone, expired, not-yet-valid, horizon past last bin.
                let mut p = base();
                p.realized = Envelope {
                    h_secs: &[],
                    sigma_wad: &[],
                    valid_from: 0,
                    valid_until: u64::MAX,
                };
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_MISSING_CALIBRATION,
                    strict,
                    "empty envelope",
                );
                let mut p = base();
                p.template_env = Envelope {
                    h_secs: &nonmono_h,
                    sigma_wad: &nonmono_s,
                    valid_from: 0,
                    valid_until: u64::MAX,
                };
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_MISSING_CALIBRATION,
                    strict,
                    "non-monotone envelope",
                );
                let mut p = base();
                p.realized.valid_until = 100;
                assert_full(
                    &at(&p, 100),
                    lots,
                    is_long,
                    q,
                    mg::R_MISSING_CALIBRATION,
                    strict,
                    "expired envelope",
                );
                let mut p = base();
                p.realized.valid_from = 50;
                assert_full(
                    &at(&p, 49),
                    lots,
                    is_long,
                    q,
                    mg::R_MISSING_CALIBRATION,
                    strict,
                    "future envelope",
                );
                let mut p = base();
                p.realized.h_secs = &short_h;
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_MISSING_CALIBRATION,
                    strict,
                    "horizon beyond last bin",
                );

                // Uncalibrated listing or a 1x deployment cap: no leverage at all.
                let mut p = base();
                p.calibrated = false;
                assert_full(
                    &at(&p, 0),
                    lots,
                    is_long,
                    q,
                    mg::R_CAP_1X,
                    strict,
                    "uncalibrated",
                );
                let mut p = base();
                p.deployment_cap_x = U256::ONE;
                assert_full(&at(&p, 0), lots, is_long, q, mg::R_CAP_1X, strict, "cap 1x");
            }
        }
    }
    // q = 0.001 / 0.999 and 2^40 lots are full-backed by the base profile already (IM cap or base
    // hazard), so only the mid price at the three smaller sizes on both sides is guaranteed strict.
    assert!(
        strict_cases >= 6,
        "the mid-price grid points must check the exact reason ({strict_cases})"
    );
}

/// eps' can't round to zero with integer inputs: a_adv < eps gives eps' >= W/(W - a) >= 1.
/// The EVM branch for it is therefore unreachable; this pins the property at the edges.
#[test]
fn tail_budget_never_rounds_to_zero_for_integer_inputs() {
    for &(eps, a) in &[
        (1u128, 0u128),
        (2, 1),
        (10_000_000_000_000_000, 9_999_999_999_999_999),
        (999_999_999_999_999_999, 999_999_999_999_999_998),
    ] {
        let t = mg::tail(U256::new(a), U256::ZERO, true, U256::new(eps)).unwrap();
        assert!(
            !t.full_backing && t.eps_prime_wad >= U256::ONE,
            "eps={eps} a={a}"
        );
    }
}

/// A position at the size bound, cash at the cash bound, ticks at the ends of the grid and T - t
/// at zero all compute; one step past any bound is a typed error.
#[test]
fn bounds_are_inclusive_where_the_spec_says_and_typed_past_them() {
    let max_lots = 1i128 << 40;
    let near_cash = I256::from_words(1 << 52, 0) - I256::ONE; // 2^180 - 1
    let at_bound = ledger::Value {
        lots: max_lots,
        cash_q: near_cash,
    };
    assert!(
        ledger::equity(&at_bound, WAD).is_ok()
            || ledger::equity(&at_bound, WAD) == Err(MathError::Overflow)
    );
    assert_eq!(
        ledger::equity(
            &ledger::Value {
                lots: max_lots + 1,
                cash_q: I256::ZERO
            },
            WAD
        ),
        Err(MathError::Bounds)
    );
    assert_eq!(
        ledger::equity(
            &ledger::Value {
                lots: -max_lots - 1,
                cash_q: I256::ZERO
            },
            WAD
        ),
        Err(MathError::Bounds)
    );

    let p = base();
    let q = U256::new(500_000_000_000_000_000);
    assert!(
        mg::side_margin(
            U256::from(max_lots.unsigned_abs()),
            true,
            q,
            U256::ZERO,
            U256::ZERO,
            &p
        )
        .is_ok(),
        "T - t = 0 at max size"
    );
    assert_eq!(
        mg::side_margin(
            U256::from(max_lots.unsigned_abs()) + U256::ONE,
            true,
            q,
            U256::ONE,
            U256::ZERO,
            &p
        ),
        Err(MathError::BadUnits)
    );
    assert_eq!(
        mg::side_margin(U256::ONE, true, WAD + U256::ONE, U256::ONE, U256::ZERO, &p),
        Err(MathError::BadUnits)
    );
    assert_eq!(
        mg::side_margin(U256::ONE, true, U256::ZERO, U256::ONE, U256::ZERO, &p),
        Err(MathError::PriceNotInterior)
    );

    let a = ledger::Value {
        lots: 0,
        cash_q: I256::from(1_000_000u64) * num::Q.as_i256(),
    };
    assert!(
        ledger::fill(&a, &a, 1, 1, U256::ZERO, U256::ZERO).is_ok(),
        "tick 1"
    );
    assert!(
        ledger::fill(&a, &a, 1, 999, U256::ZERO, U256::ZERO).is_ok(),
        "tick 999"
    );
    assert_eq!(
        ledger::fill(&a, &a, 1, 0, U256::ZERO, U256::ZERO),
        Err(MathError::Domain)
    );
    assert_eq!(
        ledger::fill(&a, &a, 1, 1000, U256::ZERO, U256::ZERO),
        Err(MathError::Domain)
    );
    assert_eq!(
        ledger::fill(&a, &a, 0, 500, U256::ZERO, U256::ZERO),
        Err(MathError::Domain)
    );
}

/// SD-16: cash that would leave |c| < 2^180 Q is a typed error, never a wrap, in every path that
/// produces cash (fill, takeover, margin account checks).
#[test]
fn cash_bound_overflow_is_typed_error() {
    let edge = I256::from_words(1 << 52, 0) - I256::ONE; // 2^180 - 1
    let rich = ledger::Value {
        lots: 0,
        cash_q: edge,
    };
    let seller = ledger::Value {
        lots: 0,
        cash_q: I256::ZERO,
    };
    // The seller receives value: fine. The rich buyer's counterpart receiving value past the bound errors.
    assert_eq!(
        ledger::fill(&seller, &rich, 1, 999, U256::ZERO, U256::ZERO),
        Err(MathError::Bounds)
    );
    assert_eq!(
        ledger::takeover(
            &rich,
            &ledger::Value {
                lots: 0,
                cash_q: I256::ONE
            }
        ),
        Err(MathError::Bounds)
    );
    assert_eq!(
        mg::endpoints(edge + I256::ONE, I256::ZERO),
        Err(MathError::BadUnits)
    );
    assert_eq!(
        mg::endpoints(-(edge + I256::ONE), I256::ZERO),
        Err(MathError::BadUnits)
    );
    assert!(mg::endpoints(edge, I256::ZERO).is_ok());
    assert_eq!(
        num::mul_div(U256::MAX, U256::MAX, U256::ONE),
        Err(MathError::Overflow)
    );
    assert_eq!(
        num::floor_div(I256::MIN, I256::MINUS_ONE),
        Err(MathError::Overflow)
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, rng_seed: proptest::test_runner::RngSeed::Fixed(0x4552_4f53), ..ProptestConfig::default() })]

    /// IM (and MM) never decrease as |x| grows at a fixed price and time: the certified monotone
    /// kernel behind all-prefix admission.
    #[test]
    fn initial_margin_is_monotone_in_size(
        a in 1u64..(1u64 << 40), b in 1u64..(1u64 << 40),
        q in 1u64..999u64, secs in 0u64..(30 * 86_400), is_long: bool,
    ) {
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        let p = base();
        let q_wad = U256::from(q) * U256::new(1_000_000_000_000_000);
        let m_lo = mg::side_margin(U256::from(lo), is_long, q_wad, U256::from(secs), U256::ZERO, &p).unwrap();
        let m_hi = mg::side_margin(U256::from(hi), is_long, q_wad, U256::from(secs), U256::ZERO, &p).unwrap();
        prop_assert!(m_lo.im_q <= m_hi.im_q, "IM not monotone: {lo}->{} vs {hi}->{}", m_lo.im_q, m_hi.im_q);
        prop_assert!(m_lo.mm_q <= m_hi.mm_q, "MM not monotone");
        prop_assert!(m_hi.mm_q <= m_hi.im_q && m_hi.im_q <= m_hi.worst_q, "MM <= IM <= worst");
    }
}
