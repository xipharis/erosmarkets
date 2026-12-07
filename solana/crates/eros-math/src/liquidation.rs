//! `LiquidationMath.sol` (spec §4.3, §5.2, DEC-13). Takeover authorization takes no work-budget
//! or liquidity input, so a small budget can never authorize confiscating positive equity.

use crate::num::{
    abs, ceil_div, floor_div, min_u, mul_div_up, signed, sqrt, Ck, MathError, Res, Q, WAD,
};
use ethnum::{I256, U256};

/// 0.001 USDC per claim = one atom per lot.
pub const FEE_Q_PER_LOT: U256 = Q;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    None = 0,
    Reduce = 1,
    Takeover = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LiqResult {
    NotEligible = 0,
    Done = 1,
    NeedsMoreWork = 2,
    TakeoverAuthorized = 3,
    Disabled = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Snap {
    pub x_lots: I256,
    pub e0_q: I256,
    pub e1_q: I256,
    /// Mark equity after fees.
    pub em_q: I256,
    /// Size-dependent MM at `x_lots`.
    pub mm_q: U256,
}

fn deficit(e: I256) -> U256 {
    if e < I256::ZERO {
        e.unsigned_abs()
    } else {
        U256::ZERO
    }
}

/// `allowedReduction`: |xA| < |xB|, no sign flip, both deficits nonincreasing, EA >= 0 and
/// EA - MMA >= min(EB - MMB, 0); only for an initially positive-equity account.
pub fn allowed_reduction(b: &Snap, a: &Snap) -> Res<bool> {
    if b.x_lots == I256::ZERO || b.em_q <= I256::ZERO {
        return Ok(false);
    }
    if abs(a.x_lots) >= abs(b.x_lots) {
        return Ok(false);
    }
    if a.x_lots != I256::ZERO && (a.x_lots > I256::ZERO) != (b.x_lots > I256::ZERO) {
        return Ok(false);
    }
    if deficit(a.e0_q) > deficit(b.e0_q) || deficit(a.e1_q) > deficit(b.e1_q) {
        return Ok(false);
    }
    if a.em_q < I256::ZERO {
        return Ok(false);
    }
    let slack_b = b.em_q.ck_sub(signed(b.mm_q)?)?;
    Ok(a.em_q.ck_sub(signed(a.mm_q)?)? >= slack_b.min(I256::ZERO))
}

/// `eligibility`: price-free routes first; a stale mark alone never authorizes a mark liquidation.
#[allow(clippy::too_many_arguments)] // mirrors the Solidity signature
pub fn eligibility(
    price_fresh: bool,
    floor_active: bool,
    grace_expired: bool,
    e0_q: I256,
    e1_q: I256,
    em_q: I256,
    mm_q: U256,
    im_q: U256,
) -> Mode {
    let zero = I256::ZERO;
    if floor_active && (e0_q < zero || e1_q < zero) {
        return Mode::Takeover;
    }
    if e0_q <= zero && e1_q <= zero && (e0_q != zero || e1_q != zero) {
        return Mode::Takeover;
    }
    if !price_fresh {
        return Mode::None;
    }
    if em_q <= zero {
        return Mode::Takeover;
    }
    if em_q.as_u256() < mm_q {
        return Mode::Reduce;
    }
    if grace_expired && em_q.as_u256() < im_q {
        return Mode::Reduce;
    }
    Mode::None
}

/// `authorizeTakeover`: only fresh E <= 0, a floor endpoint deficit, or both endpoints nonpositive.
pub fn authorize_takeover(
    price_fresh: bool,
    floor_active: bool,
    e0_q: I256,
    e1_q: I256,
    em_q: I256,
) -> bool {
    let zero = I256::ZERO;
    if floor_active && (e0_q < zero || e1_q < zero) {
        return true;
    }
    if e0_q <= zero && e1_q <= zero && (e0_q != zero || e1_q != zero) {
        return true;
    }
    price_fresh && em_q <= zero
}

/// `sizeEstimateLots`: lots = ceil(2 g n / (D + sqrt(D^2 - 2 lambda g n^2))) without dividing by x.
/// Invalid roots return a full-close attempt. Estimate only.
pub fn size_estimate_lots(
    im_q: U256,
    em_q: I256,
    x_lots: I256,
    s_wad: U256,
    lambda_wad_per_claim: U256,
) -> Res<(U256, bool)> {
    let n = abs(x_lots);
    if n == U256::ZERO {
        return Ok((U256::ZERO, false));
    }
    if em_q >= signed(im_q)? {
        return Ok((n, true));
    }
    let g = if em_q < I256::ZERO {
        im_q.ck_add(em_q.unsigned_abs())?
    } else {
        im_q.ck_sub(em_q.as_u256())?
    };
    let sx = n.ck_mul(U256::new(1000))?.ck_mul(s_wad)?;
    if im_q <= sx {
        return Ok((n, true));
    }
    let d = im_q.ck_sub(sx)?;
    let d2 = d.ck_mul(d)?;
    let sub = U256::new(2)
        .ck_mul(lambda_wad_per_claim)?
        .ck_mul(g)?
        .ck_mul(n)?
        .ck_mul(n)?;
    if sub > d2 {
        return Ok((n, true));
    }
    let denom = d.ck_add(sqrt(d2.ck_sub(sub)?)?)?;
    let lots = mul_div_up(U256::new(2).ck_mul(g)?, n, denom)?;
    Ok((min_u(lots, n), false))
}

/// `bankruptcyTick`: worst tick closing `close_lots` with mark equity after fees >= threshold.
/// Long sells: t >= ceil(...); short buys: t <= floor(...).
pub fn bankruptcy_tick(
    x_lots: I256,
    close_lots: U256,
    cash_q: I256,
    q_wad: U256,
    fee_q: U256,
    threshold: I256,
) -> Res<Option<u16>> {
    if close_lots == U256::ZERO || close_lots > abs(x_lots) || q_wad > WAD {
        return Err(MathError::BadUnits);
    }
    let m_q = signed(U256::new(1000).ck_mul(q_wad)?)?;
    let n = signed(close_lots)?;
    let nq = n.ck_mul(Q.as_i256())?;
    let fee = signed(fee_q)?;
    if x_lots > I256::ZERO {
        let need = threshold
            .ck_sub(cash_q)?
            .ck_add(fee)?
            .ck_sub(x_lots.ck_sub(n)?.ck_mul(m_q)?)?;
        let t = ceil_div(need, nq)?;
        if t > I256::new(999) {
            return Ok(None);
        }
        return Ok(Some(tick_u16(t.max(I256::ONE))?));
    }
    let have = cash_q
        .ck_sub(fee)?
        .ck_add(x_lots.ck_add(n)?.ck_mul(m_q)?)?
        .ck_sub(threshold)?;
    let tt = floor_div(have, nq)?;
    if tt < I256::ONE {
        return Ok(None);
    }
    Ok(Some(tick_u16(tt.min(I256::new(999)))?))
}

fn tick_u16(t: I256) -> Res<u16> {
    u16::try_from(t).map_err(|_| MathError::Overflow)
}

/// `thresholdQ`: max(0, MM_after + min(E_before - MM_before, 0)).
pub fn threshold_q(mm_after_q: U256, em_before_q: I256, mm_before_q: U256) -> Res<I256> {
    let slack = em_before_q.ck_sub(signed(mm_before_q)?)?;
    let t = signed(mm_after_q)?.ck_add(slack.min(I256::ZERO))?;
    Ok(t.max(I256::ZERO))
}

/// `feeAllowedQ`: largest fee <= one atom per lot keeping E >= threshold and both deficits
/// nonincreasing; the rest is waived.
pub fn fee_allowed_q(lots: U256, b: &Snap, after_no_fee: &Snap, threshold: I256) -> Res<U256> {
    let mut f = signed(lots.ck_mul(FEE_Q_PER_LOT)?)?;
    let by_equity = after_no_fee.em_q.ck_sub(threshold)?;
    let by_no = after_no_fee.e0_q.ck_add(signed(deficit(b.e0_q))?)?;
    let by_yes = after_no_fee.e1_q.ck_add(signed(deficit(b.e1_q))?)?;
    f = f.min(by_equity).min(by_no).min(by_yes);
    Ok(if f > I256::ZERO {
        f.as_u256()
    } else {
        U256::ZERO
    })
}

/// `pairTick`: clamp(floor(q / 1e15), 1, 999).
pub fn pair_tick(q_wad: U256) -> Res<u16> {
    let t = q_wad.ck_div(U256::new(1_000_000_000_000_000))?;
    if t < U256::ONE {
        return Ok(1);
    }
    if t > U256::new(999) {
        return Ok(999);
    }
    u16::try_from(t).map_err(|_| MathError::Overflow)
}

/// `pacing`: per-slot market liquidation-lot pacing (per block on EVM, SD-01). A missing measured
/// cap disables mark-based forced-book liquidation.
pub fn pacing(
    requested_lots: U256,
    max_examinations: U256,
    cap_configured: bool,
    slot_remaining_lots: U256,
) -> Res<(U256, bool)> {
    if requested_lots == U256::ZERO || max_examinations == U256::ZERO {
        return Err(MathError::ZeroWorkBudget);
    }
    if !cap_configured {
        return Ok((U256::ZERO, true));
    }
    Ok((min_u(requested_lots, slot_remaining_lots), false))
}

/// `continuation`: positive equity that ran out of work or liquidity is NEEDS_MORE_WORK, never a
/// takeover.
pub fn continuation(healthy_after: bool, x_after: I256, em_after_q: I256) -> LiqResult {
    if x_after == I256::ZERO || healthy_after {
        return LiqResult::Done;
    }
    if em_after_q > I256::ZERO {
        return LiqResult::NeedsMoreWork;
    }
    LiqResult::TakeoverAuthorized
}
