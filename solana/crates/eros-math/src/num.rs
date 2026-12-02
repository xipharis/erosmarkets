//! Integer foundation: checked 256-bit arithmetic, explicit directed rounding and typed errors.
//!
//! Port of `contracts/src/math/QMath.sol` plus the Solady `FixedPointMathLib` functions it uses
//! (`fullMulDiv`, `fullMulDivUp`, `sqrt`) and Solidity's `mulmod`. Solidity reverts on checked
//! overflow, division by zero and failed bounds; every such case is a [`MathError`] here, never a
//! wrap or a panic.
//!
//! Plain Solidity casts such as `int256(x)` or `uint64(x)` truncate silently. This port converts
//! with checks instead and returns [`MathError::Overflow`] where the EVM would have produced a
//! wrapped value. Every such cast in the Solidity kernel sits inside a domain that excludes the
//! wrap, so results are identical on every input the EVM code accepts (tested in CP02).

use ethnum::{I256, U256};
use ruint::Uint;

/// Errors keep the Solidity names. `Overflow` and `DivisionByZero` stand for Solidity panics
/// (0x11 / 0x12) and Solady's `FullMulDivFailed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathError {
    Overflow,
    DivisionByZero,
    Domain,
    Bounds,
    BadUnits,
    PriceNotInterior,
    Unsorted,
    ReservationUnderflow,
    ZeroWorkBudget,
    BadOutcome,
    ConflictingFinalOutcome,
    InvalidBinaryOutcome,
    OutcomeNotFinal,
}

pub type Res<T> = Result<T, MathError>;

/// `QMath.Q`: one USDC atom = 1e18 Q.
pub const Q: U256 = U256::new(1_000_000_000_000_000_000);
/// 1e18 fixed point.
pub const WAD: U256 = U256::new(1_000_000_000_000_000_000);
/// 2^40 lots: inclusive position bound (`QMath.position`).
pub const MAX_POSITION_LOTS: U256 = U256::new(1 << 40);
/// 2^180 Q: exclusive cash bound (`QMath.cash`).
pub const CASH_Q_BOUND: U256 = U256::from_words(1 << 52, 0);

type U512 = Uint<512, 8>;
type R256 = Uint<256, 4>;

/// Checked arithmetic that maps overflow and division by zero to typed errors.
pub trait Ck: Sized {
    fn ck_add(self, rhs: Self) -> Res<Self>;
    fn ck_sub(self, rhs: Self) -> Res<Self>;
    fn ck_mul(self, rhs: Self) -> Res<Self>;
    /// Truncating division (Solidity `/`), erroring on zero and on `MIN / -1`.
    fn ck_div(self, rhs: Self) -> Res<Self>;
    fn ck_rem(self, rhs: Self) -> Res<Self>;
}

macro_rules! impl_ck {
    ($($t:ty),*) => {$(
        impl Ck for $t {
            #[inline]
            fn ck_add(self, rhs: Self) -> Res<Self> { self.checked_add(rhs).ok_or(MathError::Overflow) }
            #[inline]
            fn ck_sub(self, rhs: Self) -> Res<Self> { self.checked_sub(rhs).ok_or(MathError::Overflow) }
            #[inline]
            fn ck_mul(self, rhs: Self) -> Res<Self> { self.checked_mul(rhs).ok_or(MathError::Overflow) }
            #[inline]
            fn ck_div(self, rhs: Self) -> Res<Self> {
                if rhs == <$t>::from(0u8) { return Err(MathError::DivisionByZero); }
                self.checked_div(rhs).ok_or(MathError::Overflow)
            }
            #[inline]
            fn ck_rem(self, rhs: Self) -> Res<Self> {
                if rhs == <$t>::from(0u8) { return Err(MathError::DivisionByZero); }
                self.checked_rem(rhs).ok_or(MathError::Overflow)
            }
        }
    )*};
}
impl_ck!(u128, i128, u64, i64, u32, u16);

// CU optimisation (technique 2): 256-bit division and remainder run in software on SBF. When
// both operands fit a native width the quotient and remainder are computed there and widened.
// Unsigned division and Rust's truncating signed division are the same operation at every
// width, so the results are bit-identical; `i128::MIN / -1` (whose quotient does not fit i128)
// takes the 256-bit path. A product that fits 128 bits is computed there; any other product,
// and every add and subtract, keeps ethnum's checked 256-bit operation.

/// `x` as a `u64` when it fits.
#[inline(always)]
fn small_u(x: U256) -> Option<u64> {
    let (hi, lo) = x.into_words();
    if hi == 0 {
        u64::try_from(lo).ok()
    } else {
        None
    }
}

/// `x` as a `u128` when it fits.
#[inline(always)]
fn mid_u(x: U256) -> Option<u128> {
    let (hi, lo) = x.into_words();
    (hi == 0).then_some(lo)
}

/// `x` as an `i128` when it fits.
#[inline(always)]
fn mid_i(x: I256) -> Option<i128> {
    i128::try_from(x).ok()
}

/// Quotient and remainder of `x / d` for `d != 0`, exact. Native when both fit 64 or 128 bits;
/// schoolbook long division by 64-bit limbs when only `d` fits 64 bits (each step divides a
/// value below `d * 2^64` by `d`, so the step quotient fits 64 bits); otherwise ethnum's
/// division, with the remainder recovered as `x - q * d` instead of a second division.
#[inline]
fn div_rem_u(x: U256, d: U256) -> Res<(U256, U256)> {
    if d == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    if let (Some(a), Some(b)) = (small_u(x), small_u(d)) {
        let q = a.checked_div(b).ok_or(MathError::Overflow)?;
        let r = a.checked_rem(b).ok_or(MathError::Overflow)?;
        return Ok((U256::from(q), U256::from(r)));
    }
    if let (Some(a), Some(b)) = (mid_u(x), mid_u(d)) {
        let q = a.checked_div(b).ok_or(MathError::Overflow)?;
        let r = a.checked_rem(b).ok_or(MathError::Overflow)?;
        return Ok((U256::new(q), U256::new(r)));
    }
    if let Some(b) = small_u(d) {
        let b = u128::from(b);
        let (hi, lo) = x.into_words();
        #[allow(clippy::cast_possible_truncation)] // splitting u128 words into u64 limbs
        let limbs = [(hi >> 64) as u64, hi as u64, (lo >> 64) as u64, lo as u64];
        let mut q = [0u64; 4];
        let mut r: u128 = 0;
        for (k, l) in limbs.iter().enumerate() {
            // r < b <= 2^64 - 1, so (r << 64) | l fits 128 bits and cur / b fits 64.
            let cur = (r << 64) | u128::from(*l);
            q[k] = u64::try_from(cur.checked_div(b).ok_or(MathError::Overflow)?)
                .map_err(|_| MathError::Overflow)?;
            r = cur.checked_rem(b).ok_or(MathError::Overflow)?;
        }
        let qh = (u128::from(q[0]) << 64) | u128::from(q[1]);
        let ql = (u128::from(q[2]) << 64) | u128::from(q[3]);
        return Ok((U256::from_words(qh, ql), U256::new(r)));
    }
    crate::prof!(b"udiv256");
    let q = x.checked_div(d).ok_or(MathError::Overflow)?;
    let r = x.ck_sub(q.ck_mul(d)?)?;
    Ok((q, r))
}

impl Ck for U256 {
    #[inline]
    fn ck_add(self, rhs: Self) -> Res<Self> {
        self.checked_add(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_sub(self, rhs: Self) -> Res<Self> {
        self.checked_sub(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_mul(self, rhs: Self) -> Res<Self> {
        // A product that fits 128 bits is the same product at 256.
        if let (Some(a), Some(b)) = (mid_u(self), mid_u(rhs)) {
            if let Some(p) = a.checked_mul(b) {
                return Ok(U256::new(p));
            }
        }
        self.checked_mul(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_div(self, rhs: Self) -> Res<Self> {
        Ok(div_rem_u(self, rhs)?.0)
    }
    #[inline]
    fn ck_rem(self, rhs: Self) -> Res<Self> {
        Ok(div_rem_u(self, rhs)?.1)
    }
}

impl Ck for I256 {
    #[inline]
    fn ck_add(self, rhs: Self) -> Res<Self> {
        self.checked_add(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_sub(self, rhs: Self) -> Res<Self> {
        self.checked_sub(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_mul(self, rhs: Self) -> Res<Self> {
        if let (Some(a), Some(b)) = (mid_i(self), mid_i(rhs)) {
            if let Some(p) = a.checked_mul(b) {
                return Ok(I256::new(p));
            }
        }
        self.checked_mul(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_div(self, rhs: Self) -> Res<Self> {
        if rhs == I256::ZERO {
            return Err(MathError::DivisionByZero);
        }
        if let (Some(a), Some(b)) = (mid_i(self), mid_i(rhs)) {
            if let Some(q) = a.checked_div(b) {
                return Ok(I256::new(q));
            }
        }
        crate::prof!(b"idiv256");
        self.checked_div(rhs).ok_or(MathError::Overflow)
    }
    #[inline]
    fn ck_rem(self, rhs: Self) -> Res<Self> {
        if rhs == I256::ZERO {
            return Err(MathError::DivisionByZero);
        }
        if let (Some(a), Some(b)) = (mid_i(self), mid_i(rhs)) {
            if let Some(r) = a.checked_rem(b) {
                return Ok(I256::new(r));
            }
        }
        crate::prof!(b"irem256");
        self.checked_rem(rhs).ok_or(MathError::Overflow)
    }
}

/// `U256` from any unsigned primitive.
#[inline]
pub fn u(v: u128) -> U256 {
    U256::new(v)
}

/// `I256` from any signed primitive.
#[inline]
pub fn i(v: i128) -> I256 {
    I256::new(v)
}

/// `QMath.signed`: reverts `Bounds` above `int256.max`.
pub fn signed(x: U256) -> Res<I256> {
    if x > I256::MAX.as_u256() {
        return Err(MathError::Bounds);
    }
    Ok(x.as_i256())
}

/// Checked `int256 -> uint256` for values known non-negative (plain Solidity cast guarded).
pub fn unsigned(x: I256) -> Res<U256> {
    if x < I256::ZERO {
        return Err(MathError::Overflow);
    }
    Ok(x.as_u256())
}

/// `QMath.abs`: |x| without overflow, including `int256.min`.
#[inline]
pub fn abs(x: I256) -> U256 {
    x.unsigned_abs()
}

/// `QMath.position`: |x| <= 2^40 lots, returned as the storage width `int128`.
pub fn position(x: I256) -> Res<i128> {
    if abs(x) > MAX_POSITION_LOTS {
        return Err(MathError::Bounds);
    }
    i128::try_from(x).map_err(|_| MathError::Bounds)
}

/// `QMath.cash`: |x| < 2^180 Q.
pub fn cash(x: I256) -> Res<I256> {
    if abs(x) >= CASH_Q_BOUND {
        return Err(MathError::Bounds);
    }
    Ok(x)
}

/// `QMath.positive`: max(x, 0) as unsigned.
#[inline]
pub fn positive(x: I256) -> U256 {
    if x > I256::ZERO {
        x.as_u256()
    } else {
        U256::ZERO
    }
}

/// `QMath.floorDiv`: quotient rounded toward negative infinity.
pub fn floor_div(a: I256, b: I256) -> Res<I256> {
    let q = a.ck_div(b)?;
    let r = a.ck_rem(b)?;
    if r != I256::ZERO && ((a < I256::ZERO) != (b < I256::ZERO)) {
        return q.ck_sub(I256::ONE);
    }
    Ok(q)
}

/// `QMath.ceilDiv`: quotient rounded toward positive infinity.
pub fn ceil_div(a: I256, b: I256) -> Res<I256> {
    let q = a.ck_div(b)?;
    let r = a.ck_rem(b)?;
    if r != I256::ZERO && ((a < I256::ZERO) == (b < I256::ZERO)) {
        return q.ck_add(I256::ONE);
    }
    Ok(q)
}

#[inline]
fn to_r(x: U256) -> R256 {
    let (hi, lo) = x.into_words();
    #[allow(clippy::cast_possible_truncation)] // splitting u128 words into u64 limbs is intended
    R256::from_limbs([lo as u64, (lo >> 64) as u64, hi as u64, (hi >> 64) as u64])
}

#[inline]
fn wide(x: U256, y: U256) -> U512 {
    to_r(x).widening_mul::<256, 4, 512, 8>(to_r(y))
}

#[inline]
fn from_wide(v: U512) -> Res<U256> {
    let l = v.into_limbs();
    if l[4] != 0 || l[5] != 0 || l[6] != 0 || l[7] != 0 {
        return Err(MathError::Overflow);
    }
    let lo = u128::from(l[0]) | (u128::from(l[1]) << 64);
    let hi = u128::from(l[2]) | (u128::from(l[3]) << 64);
    Ok(U256::from_words(hi, lo))
}

#[inline]
fn to_wide(x: U256) -> U512 {
    let l = to_r(x).into_limbs();
    U512::from_limbs([l[0], l[1], l[2], l[3], 0, 0, 0, 0])
}

/// `QMath.mulDiv` / Solady `fullMulDiv`: floor(x * y / d) with a 512-bit intermediate.
/// Errors on `d == 0` and on a result above `uint256.max`.
pub fn mul_div(x: U256, y: U256, d: U256) -> Res<U256> {
    if d == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    // Technique 2: a native product when both factors fit 64 bits (it then fits 128).
    if let (Some(a), Some(b)) = (small_u(x), small_u(y)) {
        return U256::new(u128::from(a).ck_mul(u128::from(b))?).ck_div(d);
    }
    if let Some(p) = x.checked_mul(y) {
        return p.ck_div(d);
    }
    crate::prof!(b"md_wide");
    let (q, _) = wide(x, y).div_rem(to_wide(d));
    from_wide(q)
}

/// `QMath.mulDivUp` / Solady `fullMulDivUp`: ceil(x * y / d); errors like [`mul_div`] and when
/// rounding up overflows.
pub fn mul_div_up(x: U256, y: U256, d: U256) -> Res<U256> {
    if d == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    let p = match (small_u(x), small_u(y)) {
        (Some(a), Some(b)) => Some(U256::new(u128::from(a).ck_mul(u128::from(b))?)),
        _ => x.checked_mul(y),
    };
    if let Some(p) = p {
        let (q, r) = div_rem_u(p, d)?;
        return if r == U256::ZERO {
            Ok(q)
        } else {
            q.ck_add(U256::ONE)
        };
    }
    crate::prof!(b"mdu_wide");
    let (q, r) = wide(x, y).div_rem(to_wide(d));
    let q = from_wide(q)?;
    if r.is_zero() {
        Ok(q)
    } else {
        q.ck_add(U256::ONE)
    }
}

/// Solidity `mulmod(x, y, m)`: (x * y) mod m at full precision; panics (here: errors) on m == 0.
pub fn mul_mod(x: U256, y: U256, m: U256) -> Res<U256> {
    if m == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    if let Some(p) = x.checked_mul(y) {
        return p.ck_rem(m);
    }
    let r = to_r(x).mul_mod(to_r(y), to_r(m));
    let l = r.into_limbs();
    let lo = u128::from(l[0]) | (u128::from(l[1]) << 64);
    let hi = u128::from(l[2]) | (u128::from(l[3]) << 64);
    Ok(U256::from_words(hi, lo))
}

/// Solady `FixedPointMathLib.sqrt`: floor(sqrt(x)). Never errors in practice: the start value
/// is 2^ceil(bits/2) <= 2^128, so `x / r + r` stays below 2^129.
pub fn sqrt(x: U256) -> Res<U256> {
    if x < U256::new(2) {
        return Ok(x);
    }
    // Technique 2: the same iteration in native 128-bit words when x fits (floor(sqrt(x)) is
    // unique, and the iterates stay below 2^65 + 2^64, so nothing overflows).
    if let Some(v) = mid_u(x) {
        let bits = 128u32.saturating_sub(v.leading_zeros());
        let mut r: u128 = 1u128
            .checked_shl(bits.div_ceil(2))
            .ok_or(MathError::Overflow)?;
        loop {
            let next = v.ck_div(r)?.ck_add(r)? >> 1;
            if next >= r {
                return Ok(U256::new(r));
            }
            r = next;
        }
    }
    // Start above the root: 2^ceil(bits/2) >= sqrt(x). Newton's iteration decreases monotonically
    // to floor(sqrt(x)) from any start at or above it.
    let bits = 256u32.saturating_sub(x.leading_zeros());
    let mut r = U256::ONE
        .checked_shl(bits.div_ceil(2))
        .ok_or(MathError::Overflow)?;
    loop {
        let next = x
            .ck_div(r)?
            .ck_add(r)?
            .checked_shr(1)
            .ok_or(MathError::Overflow)?;
        if next >= r {
            return Ok(r);
        }
        r = next;
    }
}

/// `QMath.sqrtUp`: ceil(sqrt(x)).
pub fn sqrt_up(x: U256) -> Res<U256> {
    let r = sqrt(x)?;
    if r.ck_mul(r)? < x {
        r.ck_add(U256::ONE)
    } else {
        Ok(r)
    }
}

#[inline]
pub fn min_u(a: U256, b: U256) -> U256 {
    if a < b {
        a
    } else {
        b
    }
}

#[inline]
pub fn max_u(a: U256, b: U256) -> U256 {
    if a > b {
        a
    } else {
        b
    }
}
