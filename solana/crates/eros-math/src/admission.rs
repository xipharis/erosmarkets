//! `OrderAdmissionMath.sol`: all-prefix order admission (spec §7.3, §7.5).
//!
//! Endpoint deficits, the per-account deficit cap and market coverage are A-side values; they
//! arrive as a [`CoverageInput`] (or a closure for the halving search). This module never
//! computes reserve coverage itself.

use crate::margin::{mark_equity_q, side_margin, RiskParams};
use crate::num::{abs, signed, Ck, MathError, Res, Q, WAD};
use crate::types::RejectCode;
use ethnum::{I256, U256};

pub const NO_BID: u16 = 0;
pub const NO_ASK: u16 = 1000;
pub const MAX_HALVINGS: u32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderSums {
    pub bid_lots: u128,
    pub bid_value_q: U256,
    pub ask_lots: u128,
    pub ask_value_q: U256,
    pub fee_cap_q: U256,
    /// Conservative upper bound; 0 if none.
    pub max_bid_tick: u16,
    /// Conservative lower bound; 1000 if none.
    pub min_ask_tick: u16,
}

impl Default for OrderSums {
    /// `emptySums`.
    fn default() -> Self {
        Self {
            bid_lots: 0,
            bid_value_q: U256::ZERO,
            ask_lots: 0,
            ask_value_q: U256::ZERO,
            fee_cap_q: U256::ZERO,
            max_bid_tick: NO_BID,
            min_ask_tick: NO_ASK,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CoverageInput {
    pub d0_q: U256,
    pub d1_q: U256,
    pub deficit_cap_q: U256,
    pub market_ok: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Account {
    pub cash_q: I256,
    pub lots: I256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pricing {
    pub q_wad: U256,
    pub secs_to_t: U256,
    pub now_ts: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TakerRequest {
    pub requested_lots: U256,
    pub is_bid: bool,
    pub limit_tick: u16,
    pub fee_cap_per_lot_q: U256,
    pub min_lots: U256,
}

fn value_q(lots: U256, tick: u16) -> Res<U256> {
    lots.ck_mul(U256::from(tick))?.ck_mul(Q)
}

/// `addOrder`.
pub fn add_order(
    mut s: OrderSums,
    is_bid: bool,
    lots: U256,
    tick: u16,
    fee_cap_q: U256,
) -> Res<OrderSums> {
    if !(1..=999).contains(&tick) || lots == U256::ZERO || lots > U256::from(u64::MAX) {
        return Err(MathError::BadUnits);
    }
    let l = u128::try_from(lots).map_err(|_| MathError::BadUnits)?;
    if is_bid {
        s.bid_lots = s.bid_lots.ck_add(l)?;
        s.bid_value_q = s.bid_value_q.ck_add(value_q(lots, tick)?)?;
        if tick > s.max_bid_tick {
            s.max_bid_tick = tick;
        }
    } else {
        s.ask_lots = s.ask_lots.ck_add(l)?;
        s.ask_value_q = s.ask_value_q.ck_add(value_q(lots, tick)?)?;
        if tick < s.min_ask_tick {
            s.min_ask_tick = tick;
        }
    }
    s.fee_cap_q = s.fee_cap_q.ck_add(fee_cap_q)?;
    Ok(s)
}

/// `removeOrder`: exact release; any underflow or wrong-tick attribution errors (never saturates).
pub fn remove_order(
    mut s: OrderSums,
    is_bid: bool,
    lots: U256,
    tick: u16,
    fee_cap_q: U256,
) -> Res<OrderSums> {
    if !(1..=999).contains(&tick) {
        return Err(MathError::BadUnits);
    }
    let v = value_q(lots, tick)?;
    if fee_cap_q > s.fee_cap_q {
        return Err(MathError::ReservationUnderflow);
    }
    if is_bid {
        if lots > U256::from(s.bid_lots) || v > s.bid_value_q {
            return Err(MathError::ReservationUnderflow);
        }
        s.bid_lots = s
            .bid_lots
            .ck_sub(u128::try_from(lots).map_err(|_| MathError::ReservationUnderflow)?)?;
        s.bid_value_q = s.bid_value_q.ck_sub(v)?;
    } else {
        if lots > U256::from(s.ask_lots) || v > s.ask_value_q {
            return Err(MathError::ReservationUnderflow);
        }
        s.ask_lots = s
            .ask_lots
            .ck_sub(u128::try_from(lots).map_err(|_| MathError::ReservationUnderflow)?)?;
        s.ask_value_q = s.ask_value_q.ck_sub(v)?;
    }
    s.fee_cap_q = s.fee_cap_q.ck_sub(fee_cap_q)?;
    Ok(s)
}

/// `eMinQ`: c + x mQ - Qb max(PbidMax - mQ, 0) - Qa max(mQ - PaskMin, 0) - feeCap.
pub fn e_min_q(cash_q: I256, lots: I256, q_wad: U256, s: &OrderSums) -> Res<I256> {
    let m_q = U256::new(1000).ck_mul(q_wad)?;
    let mut e = mark_equity_q(cash_q, lots, q_wad)?;
    if s.bid_lots != 0 {
        let pb = U256::from(s.max_bid_tick).ck_mul(Q)?;
        if pb > m_q {
            e = e.ck_sub(signed(U256::from(s.bid_lots).ck_mul(pb.ck_sub(m_q)?)?)?)?;
        }
    }
    if s.ask_lots != 0 {
        let pa = U256::from(s.min_ask_tick).ck_mul(Q)?;
        if m_q > pa {
            e = e.ck_sub(signed(U256::from(s.ask_lots).ck_mul(m_q.ck_sub(pa)?)?)?)?;
        }
    }
    e.ck_sub(signed(s.fee_cap_q)?)
}

/// `reach`: reachable inventory [x - Qa, x + Qb].
pub fn reach(lots: I256, s: &OrderSums) -> Res<(I256, I256)> {
    Ok((
        lots.ck_sub(I256::from(s.ask_lots))?,
        lots.ck_add(I256::from(s.bid_lots))?,
    ))
}

/// `imUpperQ`: max(LongIM(max(0, xHi)), ShortIM(max(0, -xLo))) from the certified monotone kernel.
pub fn im_upper_q(
    lots: I256,
    s: &OrderSums,
    pr: &Pricing,
    p: &RiskParams<'_>,
) -> Res<(U256, bool)> {
    let (lo, hi) = reach(lots, s)?;
    let long_n = if hi > I256::ZERO {
        hi.as_u256()
    } else {
        U256::ZERO
    };
    let short_n = if lo < I256::ZERO { abs(lo) } else { U256::ZERO };
    let (mut im, mut full) = (U256::ZERO, false);
    if long_n != U256::ZERO {
        let ml = side_margin(long_n, true, pr.q_wad, pr.secs_to_t, pr.now_ts, p)?;
        im = ml.im_q;
        full = ml.full_backing;
    }
    if short_n != U256::ZERO {
        let ms = side_margin(short_n, false, pr.q_wad, pr.secs_to_t, pr.now_ts, p)?;
        if ms.im_q > im {
            im = ms.im_q;
        }
        full = full || ms.full_backing;
    }
    Ok((im, full))
}

/// `admit`: decision for the account's full commitment set (resting sums plus any permit).
pub fn admit(
    a: &Account,
    s: &OrderSums,
    pr: &Pricing,
    p: &RiskParams<'_>,
    cov: &CoverageInput,
) -> Res<(bool, RejectCode)> {
    if pr.q_wad == U256::ZERO || pr.q_wad >= WAD {
        return Ok((false, RejectCode::InvalidPriceOrSize));
    }
    if !cov.market_ok {
        return Ok((false, RejectCode::MarketCoverage));
    }
    if cov.d0_q > cov.deficit_cap_q || cov.d1_q > cov.deficit_cap_q {
        return Ok((false, RejectCode::AccountDeficitCap));
    }
    let (im, full) = im_upper_q(a.lots, s, pr, p)?;
    if full {
        // Exact full-backing predicate on A's order-aware endpoint deficits (assumption M-4).
        if cov.d0_q == U256::ZERO && cov.d1_q == U256::ZERO {
            return Ok((true, RejectCode::None));
        }
        return Ok((false, RejectCode::TakerCapacity));
    }
    if e_min_q(a.cash_q, a.lots, pr.q_wad, s)? >= signed(im)? {
        return Ok((true, RejectCode::None));
    }
    Ok((false, RejectCode::TakerCapacity))
}

/// `reduceOnlyCap`: opposite side, size <= |x|; never crosses zero.
pub fn reduce_only_cap(lots: I256, is_bid: bool, requested: U256) -> U256 {
    if lots == I256::ZERO || (lots > I256::ZERO) == is_bid {
        return U256::ZERO;
    }
    let abs_x = abs(lots);
    if requested < abs_x {
        requested
    } else {
        abs_x
    }
}

/// `safeTakerCap`: bounded halving search (<= 64 halvings). A returned cap has an all-prefix
/// proof; maximality is not promised. `coverage` returns A's values for a trial commitment set.
pub fn safe_taker_cap(
    req: &TakerRequest,
    a: &Account,
    resting: &OrderSums,
    pr: &Pricing,
    p: &RiskParams<'_>,
    mut coverage: impl FnMut(&Account, &OrderSums) -> Res<CoverageInput>,
) -> Res<(U256, u32, RejectCode)> {
    let mut cap = req.requested_lots;
    let mut steps: u32 = 0;
    let mut reason = RejectCode::BelowMinSize;
    while cap != U256::ZERO && cap >= req.min_lots {
        let trial = add_order(
            *resting,
            req.is_bid,
            cap,
            req.limit_tick,
            cap.ck_mul(req.fee_cap_per_lot_q)?,
        )?;
        let (ok, why) = admit(a, &trial, pr, p, &coverage(a, &trial)?)?;
        reason = why;
        if ok {
            return Ok((cap, steps, RejectCode::None));
        }
        if steps == MAX_HALVINGS {
            break;
        }
        cap = cap.ck_div(U256::new(2))?;
        steps = steps.ck_add(1)?;
    }
    if reason == RejectCode::None {
        reason = RejectCode::BelowMinSize;
    }
    Ok((U256::ZERO, steps, reason))
}
