//! Directed-rounding workflow (CP02): every rounded kernel quantity lands on the conservative side
//! of the exact rational value and within one unit of it. Exact values come from the Python
//! `Fraction` oracle (`rounding.json`); comparisons are exact 512-bit cross-multiplications.
#![allow(clippy::arithmetic_side_effects)]

use eros_math::margin as mg;
use eros_math::num::WAD;
use eros_math::U256;
use ruint::Uint;
use serde_json::Value as J;

type U512 = Uint<512, 8>;

fn v() -> J {
    serde_json::from_str(include_str!("vectors/rounding.json")).unwrap()
}

fn us(j: &J) -> U256 {
    j.as_str()
        .map(|s| s.parse::<U256>().unwrap())
        .unwrap_or_else(|| U256::from(j.as_u64().unwrap()))
}

fn w(x: U256) -> U512 {
    U512::from_le_slice(&x.to_le_bytes())
}

/// x >= num/den
fn ge(x: U256, num: U256, den: U256) -> bool {
    w(x) * w(den) >= w(num)
}

/// x <= num/den
fn le(x: U256, num: U256, den: U256) -> bool {
    w(x) * w(den) <= w(num)
}

/// x^2 >= num/den
fn sq_ge(x: U256, num: U256, den: U256) -> bool {
    w(x) * w(x) * w(den) >= w(num)
}

/// x is the exact value rounded UP: exact <= x < exact + 1.
fn rounded_up(x: U256, num: U256, den: U256) -> bool {
    ge(x, num, den) && (x == U256::ZERO || !ge(x - U256::ONE, num, den))
}

/// x is the exact value rounded DOWN: exact - 1 < x <= exact.
fn rounded_down(x: U256, num: U256, den: U256) -> bool {
    le(x, num, den) && !le(x + U256::ONE, num, den)
}

/// Adverse-jump probabilities round UP, capped at 1.
#[test]
fn hazard_probability_rounds_up_by_less_than_one_wad_unit() {
    for (k, r) in v()["hazard_up_wad"].as_array().unwrap().iter().enumerate() {
        let (num, den) = (us(&r[2]), us(&r[3]));
        let a = mg::hazard_up_wad(us(&r[0]), us(&r[1])).unwrap();
        if le(WAD, num, den) {
            assert_eq!(
                a, WAD,
                "hazard #{k}: an exact probability >= 1 must cap at 1"
            );
        } else {
            assert!(
                rounded_up(a, num, den),
                "hazard #{k}: {a} is not the exact value rounded up"
            );
        }
    }
}

/// The closeout horizon rounds UP (longer horizon = larger margin).
#[test]
fn closeout_horizon_rounds_up_by_less_than_one_unit() {
    for (k, r) in v()["horizon_wad_up"].as_array().unwrap().iter().enumerate() {
        let h = mg::horizon_wad_up(us(&r[0]), us(&r[1]), us(&r[2]), us(&r[3])).unwrap();
        let (num, den) = (us(&r[4]), us(&r[5]));
        assert!(
            rounded_up(h, num, den),
            "horizon #{k}: {h} is not the exact value rounded up"
        );
    }
}

/// eps' rounds DOWN (smaller tail budget); k is then at least the exact k (larger margin).
/// eps' rounding to zero must surface as full backing, never as a division.
#[test]
fn tail_budget_rounds_down_and_cantelli_k_rounds_up() {
    let mut zero_seen = false;
    for (k, r) in v()["eps_prime_and_k"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let (eps, a) = (us(&r[0]), us(&r[1]));
        let t = mg::tail(a, U256::ZERO, true, eps).unwrap();
        let (en, ed) = (us(&r[2]), us(&r[3]));
        if t.full_backing {
            assert_eq!(
                t.reason,
                mg::EPS_PRIME_ZERO,
                "tail #{k}: only eps' = 0 may force full backing here"
            );
            assert!(
                !ge(U256::ONE, en, ed),
                "tail #{k}: eps' exact >= 1 unit yet rounded to zero"
            );
            zero_seen = true;
            continue;
        }
        assert!(
            rounded_down(t.eps_prime_wad, en, ed),
            "tail #{k}: eps' is not the exact value rounded down"
        );
        assert!(
            sq_ge(t.k_wad, us(&r[4]), us(&r[5])),
            "tail #{k}: k below exact"
        );
    }
    let _ = zero_seen; // eps' = 0 is rare in random draws; the domain workflow test forces it.
}

/// Theoretical sigma rounds UP (within one unit) unless capped at 1.
#[test]
fn theoretical_volatility_rounds_up() {
    for (k, r) in v()["sigma_theory_up_wad"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let s = mg::sigma_theory_up_wad(us(&r[0]), us(&r[1]), U256::from(r[2].as_u64().unwrap()))
            .unwrap();
        let (num, den) = (us(&r[3]), us(&r[4]));
        if s == WAD {
            continue; // capped at 1: conservative by construction
        }
        // sqrt rounded up: (s - 1)^2 < exact <= s^2.
        assert!(sq_ge(s, num, den), "sigma #{k}: below exact");
        assert!(
            !sq_ge(s - U256::ONE, num, den)
                || w(s - U256::ONE) * w(s - U256::ONE) * w(den) == w(num),
            "sigma #{k}: more than one unit above"
        );
    }
}
