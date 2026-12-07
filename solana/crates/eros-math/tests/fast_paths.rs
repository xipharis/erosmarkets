//! CU optimisation (technique 2): the native 64/128-bit fast paths and the 64-bit-limb long
//! division in `eros_math::num` give exactly what the 256/512-bit paths give, for every width
//! mix. The expected values come from ethnum's 256-bit operations and ruint's 512-bit product
//! (the pre-optimisation implementation), never from the fast paths. Each value is drawn by bit
//! width so that every branch (both small, one small, divisor small with a 256-bit dividend,
//! both wide, products that overflow 128 and 256 bits) is exercised.
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]

use eros_math::num::{mul_div, mul_div_up, sqrt, sqrt_up, Ck, MathError};
use eros_math::{I256, U256};
use proptest::prelude::*;
use ruint::Uint;

type U512 = Uint<512, 8>;

fn to512(x: U256) -> U512 {
    let (hi, lo) = x.into_words();
    U512::from_limbs([
        lo as u64,
        (lo >> 64) as u64,
        hi as u64,
        (hi >> 64) as u64,
        0,
        0,
        0,
        0,
    ])
}

fn from512(v: U512) -> Option<U256> {
    let l = v.into_limbs();
    if l[4..].iter().any(|w| *w != 0) {
        return None;
    }
    let lo = u128::from(l[0]) | (u128::from(l[1]) << 64);
    let hi = u128::from(l[2]) | (u128::from(l[3]) << 64);
    Some(U256::from_words(hi, lo))
}

/// A U256 with exactly `bits` significant bits at most (0..=256).
fn u_bits() -> impl Strategy<Value = U256> {
    (0u32..=256, any::<[u128; 2]>()).prop_map(|(bits, [hi, lo])| {
        let x = U256::from_words(hi, lo);
        if bits == 0 {
            U256::ZERO
        } else if bits >= 256 {
            x
        } else {
            x & ((U256::ONE << bits) - U256::ONE)
        }
    })
}

fn i_bits() -> impl Strategy<Value = I256> {
    (u_bits(), any::<bool>()).prop_map(|(u, neg): (U256, bool)| {
        let v = (u >> 1u32).as_i256();
        if neg {
            -v
        } else {
            v
        }
    })
}

fn ref_mul_div(x: U256, y: U256, d: U256, up: bool) -> Result<U256, MathError> {
    if d == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    let (q, r) = (to512(x) * to512(y)).div_rem(to512(d));
    let q = from512(q).ok_or(MathError::Overflow)?;
    if up && !r.is_zero() {
        q.checked_add(U256::ONE).ok_or(MathError::Overflow)
    } else {
        Ok(q)
    }
}

fn ref_sqrt(x: U256) -> U256 {
    // Bisection on the exact square (independent of the Newton iteration).
    let (mut lo, mut hi) = (U256::ZERO, U256::ONE << 128);
    while hi - lo > U256::ONE {
        let mid = lo + (hi - lo) / 2;
        if to512(mid) * to512(mid) <= to512(x) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 4096, rng_seed: proptest::test_runner::RngSeed::Fixed(0x4552_4f53), ..ProptestConfig::default() })]

    #[test]
    fn unsigned_div_rem_mul_match_256_bit(x in u_bits(), y in u_bits()) {
        let want_div = if y == U256::ZERO { Err(MathError::DivisionByZero) } else { Ok(x / y) };
        let want_rem = if y == U256::ZERO { Err(MathError::DivisionByZero) } else { Ok(x % y) };
        prop_assert_eq!(x.ck_div(y), want_div);
        prop_assert_eq!(x.ck_rem(y), want_rem);
        prop_assert_eq!(x.ck_mul(y), x.checked_mul(y).ok_or(MathError::Overflow));
    }

    #[test]
    fn signed_div_rem_mul_match_256_bit(a in i_bits(), b in i_bits()) {
        let want_div = if b == I256::ZERO { Err(MathError::DivisionByZero) } else { a.checked_div(b).ok_or(MathError::Overflow) };
        let want_rem = if b == I256::ZERO { Err(MathError::DivisionByZero) } else { a.checked_rem(b).ok_or(MathError::Overflow) };
        prop_assert_eq!(a.ck_div(b), want_div);
        prop_assert_eq!(a.ck_rem(b), want_rem);
        prop_assert_eq!(a.ck_mul(b), a.checked_mul(b).ok_or(MathError::Overflow));
    }

    #[test]
    fn mul_div_both_directions_match_512_bit(x in u_bits(), y in u_bits(), d in u_bits()) {
        prop_assert_eq!(mul_div(x, y, d), ref_mul_div(x, y, d, false));
        prop_assert_eq!(mul_div_up(x, y, d), ref_mul_div(x, y, d, true));
    }

    #[test]
    fn sqrt_matches_exact_floor_and_ceiling(x in u_bits()) {
        let r = ref_sqrt(x);
        prop_assert_eq!(sqrt(x), Ok(r));
        let up = if to512(r) * to512(r) == to512(x) { r } else { r + U256::ONE };
        prop_assert_eq!(sqrt_up(x), Ok(up));
    }
}

/// The edges of each fast path: the width boundaries, `i128::MIN / -1` (whose quotient only fits
/// 256 bits) and divisors at 2^64 - 1 and 2^64 with a full 256-bit dividend.
#[test]
fn fast_path_boundaries() {
    let m64 = U256::from(u64::MAX);
    let p64 = U256::ONE << 64;
    let m128 = U256::from(u128::MAX);
    let full = U256::MAX;
    for x in [
        U256::ZERO,
        U256::ONE,
        m64,
        p64,
        m128,
        m128 + U256::ONE,
        full,
    ] {
        for d in [U256::ONE, U256::new(3), m64, p64, m128, full] {
            assert_eq!(x.ck_div(d), Ok(x / d), "{x} / {d}");
            assert_eq!(x.ck_rem(d), Ok(x % d), "{x} % {d}");
            assert_eq!(mul_div(x, d, d), ref_mul_div(x, d, d, false));
            assert_eq!(
                mul_div_up(x, U256::ONE, d),
                ref_mul_div(x, U256::ONE, d, true)
            );
        }
    }
    let min = I256::from(i128::MIN);
    let neg1 = I256::from(-1i128);
    assert_eq!(min.ck_div(neg1), Ok(I256::ONE << 127));
    assert_eq!(min.ck_rem(neg1), Ok(I256::ZERO));
    assert_eq!(I256::MIN.ck_div(neg1), Err(MathError::Overflow));
    assert_eq!(
        I256::from(i128::MAX).ck_mul(I256::from(2)),
        Ok(I256::from(i128::MAX) * 2)
    );
    assert_eq!(full.ck_mul(U256::new(2)), Err(MathError::Overflow));
    assert_eq!(sqrt(m128), Ok(m64));
    assert_eq!(sqrt(full), Ok(U256::from(u128::MAX)));
}
