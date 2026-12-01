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
impl_ck!(U256, I256, u128, i128, u64, i64, u32, u16);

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
    if let Some(p) = x.checked_mul(y) {
        return p.ck_div(d);
    }
    let (q, _) = wide(x, y).div_rem(to_wide(d));
    from_wide(q)
}

/// `QMath.mulDivUp` / Solady `fullMulDivUp`: ceil(x * y / d); errors like [`mul_div`] and when
/// rounding up overflows.
pub fn mul_div_up(x: U256, y: U256, d: U256) -> Res<U256> {
    if d == U256::ZERO {
        return Err(MathError::DivisionByZero);
    }
    if let Some(p) = x.checked_mul(y) {
        let q = p.ck_div(d)?;
        return if p.ck_rem(d)? == U256::ZERO {
            Ok(q)
        } else {
            q.ck_add(U256::ONE)
        };
    }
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
