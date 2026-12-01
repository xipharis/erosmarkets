//! `PricingMath.sol`: validity-weighted integrals, TWAP windows, impact mid, band, mark median,
//! funding rate and the movement trigger. TWAPs floor.
//!
//! The EVM library picks shorter windows by reading `block.chainid == 10143` (Monad testnet).
//! Solana has no chain id, so the profile is an explicit argument stored in the program's
//! configuration (SD-19). Values per profile are unchanged.

use crate::num::{floor_div, min_u, mul_div, signed, Ck, MathError, Res, WAD};
use ethnum::{I256, U256};

pub const STALE_SECS: u64 = 30;
pub const INDEX_WINDOW: u64 = 300;
pub const PERP_WINDOW: u64 = 60;
pub const BASIS_WINDOW: u64 = 900;
pub const TESTNET_INDEX_WINDOW: u64 = 60;
pub const TESTNET_BASIS_WINDOW: u64 = 60;
pub const TESTNET_INDEX_CARRY: u64 = 120;
pub const TESTNET_BOOK_CARRY: u64 = 300;
pub const INVALID_WINDOW: u64 = 86_400;
pub const MOVE_LOOKBACK: u64 = 300;
pub const MOVE_THRESHOLD_WAD: U256 = U256::new(100_000_000_000_000_000);
pub const BAND_WAD: U256 = U256::new(50_000_000_000_000_000);
pub const FUNDING_CLAMP_WAD: U256 = U256::new(50_000_000_000_000_000);
pub const FUNDING_OK: u8 = 0;
pub const FUNDING_DISABLED: u8 = 1;
pub const FUNDING_STALE_PRICE: u8 = 2;
pub const FUNDING_ZERO_OI: u8 = 3;

/// Replaces the EVM `block.chainid` switch (SD-19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PricingProfile {
    /// Every chain except Monad testnet on EVM: original windows and 30 s carries.
    Production = 0,
    /// The Monad-testnet profile: short index/basis windows, longer carries, fast startup.
    FastTestnet = 1,
}

impl PricingProfile {
    pub fn index_window(self) -> u64 {
        match self {
            Self::Production => INDEX_WINDOW,
            Self::FastTestnet => TESTNET_INDEX_WINDOW,
        }
    }
    pub fn basis_window(self) -> u64 {
        match self {
            Self::Production => BASIS_WINDOW,
            Self::FastTestnet => TESTNET_BASIS_WINDOW,
        }
    }
    pub fn index_carry(self) -> u64 {
        match self {
            Self::Production => STALE_SECS,
            Self::FastTestnet => TESTNET_INDEX_CARRY,
        }
    }
    pub fn book_carry(self) -> u64 {
        match self {
            Self::Production => STALE_SECS,
            Self::FastTestnet => TESTNET_BOOK_CARRY,
        }
    }
    pub fn fast_startup(self) -> bool {
        self == Self::FastTestnet
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sample {
    pub t: u64,
    pub price_wad: I256,
    pub valid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Twap {
    pub available: bool,
    pub twap_wad: I256,
    pub covered_secs: U256,
    pub integral: I256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cum {
    pub t: u64,
    pub price_wad: I256,
    pub valid: bool,
    pub cum_integral: I256,
    pub cum_covered: U256,
}

/// `PricingMath.twap`: a sample carries over [t, min(next.t, t + stale)); a later sample at the
/// same second replaces it with zero weight. Available only with full coverage.
pub fn twap(ss: &[Sample], window_end: u64, window_secs: u64, stale_secs: u64) -> Res<Twap> {
    if window_secs == 0 || stale_secs == 0 || window_secs > window_end {
        return Err(MathError::BadUnits);
    }
    let start = window_end.ck_sub(window_secs)?;
    let mut r = Twap::default();
    let mut prev_t: Option<u64> = None;
    let mut it = ss.iter().peekable();
    while let Some(s) = it.next() {
        if prev_t.is_some_and(|p| s.t < p) {
            return Err(MathError::Unsorted);
        }
        prev_t = Some(s.t);
        if s.t > window_end {
            break;
        }
        let next = it.peek().copied();
        if next.is_some_and(|n| n.t <= window_end && n.t == s.t) {
            continue;
        }
        if !s.valid {
            continue;
        }
        let mut seg_end = s.t.ck_add(stale_secs)?;
        if let Some(n) = next {
            if n.t < seg_end {
                seg_end = n.t;
            }
        }
        let lo = s.t.max(start);
        let hi = seg_end.min(window_end);
        if hi > lo {
            let dt = hi.ck_sub(lo)?;
            r.covered_secs = r.covered_secs.ck_add(U256::from(dt))?;
            r.integral = r.integral.ck_add(s.price_wad.ck_mul(I256::from(dt))?)?;
        }
    }
    if r.covered_secs == U256::from(window_secs) {
        r.available = true;
        r.twap_wad = floor_div(r.integral, I256::from(window_secs))?;
    }
    Ok(r)
}

/// `PricingMath.valueAt`: latest sample at or before t, if valid and fresh.
pub fn value_at(ss: &[Sample], t: u64, stale_secs: u64) -> Res<Option<I256>> {
    let mut last: Option<&Sample> = None;
    let mut prev_t: Option<u64> = None;
    for s in ss {
        if prev_t.is_some_and(|p| s.t < p) {
            return Err(MathError::Unsorted);
        }
        prev_t = Some(s.t);
        if s.t > t {
            break;
        }
        last = Some(s);
    }
    match last {
        Some(l) if l.valid && t.ck_sub(l.t)? <= stale_secs => Ok(Some(l.price_wad)),
        _ => Ok(None),
    }
}

/// `PricingMath.extend`: append a checkpoint.
pub fn extend(prev: &Cum, t: u64, price_wad: I256, valid: bool, stale_secs: u64) -> Res<Cum> {
    if t < prev.t {
        return Err(MathError::Unsorted);
    }
    let (cum_integral, cum_covered) = cum_at(prev, t, stale_secs)?;
    Ok(Cum {
        t,
        price_wad,
        valid,
        cum_integral,
        cum_covered,
    })
}

/// `PricingMath.cumAt`: cumulative (integral, covered) at t >= cp.t with the checkpoint's carry.
pub fn cum_at(cp: &Cum, t: u64, stale_secs: u64) -> Res<(I256, U256)> {
    if t < cp.t {
        return Err(MathError::Unsorted);
    }
    let mut integral = cp.cum_integral;
    let mut covered = cp.cum_covered;
    if cp.valid {
        let carry_end = cp.t.ck_add(stale_secs)?;
        let end = if carry_end < t { carry_end } else { t };
        let dt = end.ck_sub(cp.t)?;
        integral = integral.ck_add(cp.price_wad.ck_mul(I256::from(dt))?)?;
        covered = covered.ck_add(U256::from(dt))?;
    }
    Ok((integral, covered))
}

/// `PricingMath.twapFromCum`.
pub fn twap_from_cum(i0: I256, c0: U256, i1: I256, c1: U256, window_secs: u64) -> Res<Twap> {
    let mut r = Twap {
        covered_secs: c1.ck_sub(c0)?,
        integral: i1.ck_sub(i0)?,
        ..Twap::default()
    };
    if r.covered_secs == U256::from(window_secs) {
        r.available = true;
        r.twap_wad = floor_div(r.integral, I256::from(window_secs))?;
    }
    Ok(r)
}

/// `PricingMath.impactMid`: impact mid at depth N, or `None` if depth/spread fails.
pub fn impact_mid(
    impact_bid_wad: U256,
    impact_ask_wad: U256,
    bid_depth_lots: U256,
    ask_depth_lots: U256,
    depth_n_lots: U256,
    max_spread_wad: U256,
) -> Res<Option<U256>> {
    if depth_n_lots == U256::ZERO {
        return Err(MathError::BadUnits);
    }
    if bid_depth_lots < depth_n_lots || ask_depth_lots < depth_n_lots {
        return Ok(None);
    }
    if impact_bid_wad == U256::ZERO || impact_bid_wad > impact_ask_wad || impact_ask_wad >= WAD {
        return Ok(None);
    }
    if impact_ask_wad.ck_sub(impact_bid_wad)? > max_spread_wad {
        return Ok(None);
    }
    Ok(Some(
        impact_bid_wad
            .ck_add(impact_ask_wad)?
            .ck_div(U256::new(2))?,
    ))
}

/// `PricingMath.bandWad`: b(t) = 0.05 max(T - t, 0) / (T - listedAt), floored.
pub fn band_wad(now_ts: U256, scheduled_t: U256, listed_at: U256) -> Res<U256> {
    if scheduled_t <= listed_at {
        return Err(MathError::BadUnits);
    }
    let left = if scheduled_t > now_ts {
        scheduled_t.ck_sub(now_ts)?
    } else {
        U256::ZERO
    };
    mul_div(BAND_WAD, left, scheduled_t.ck_sub(listed_at)?)
}

/// `PricingMath.median3`.
pub fn median3(mut a: I256, mut b: I256, mut c: I256) -> I256 {
    if a > b {
        core::mem::swap(&mut a, &mut b);
    }
    if b > c {
        core::mem::swap(&mut b, &mut c);
    }
    if a > b {
        core::mem::swap(&mut a, &mut b);
    }
    b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkInputs {
    pub index_ok: bool,
    pub index_wad: U256,
    pub basis_ok: bool,
    pub basis_twap_wad: I256,
    pub perp_twap_ok: bool,
    pub perp_twap_wad: U256,
    pub perp_live_ok: bool,
    pub perp_live_wad: U256,
}

/// `PricingMath.mark`: median(I + basis, perp TWAP, live perp) clamped to I ± b(t) and [0, 1].
pub fn mark(m: &MarkInputs, now_ts: U256, scheduled_t: U256, listed_at: U256) -> Res<Option<U256>> {
    if !(m.index_ok && m.basis_ok && m.perp_twap_ok && m.perp_live_ok) {
        return Ok(None);
    }
    let idx = signed(m.index_wad)?;
    let mut med = median3(
        idx.ck_add(m.basis_twap_wad)?,
        signed(m.perp_twap_wad)?,
        signed(m.perp_live_wad)?,
    );
    let b = signed(band_wad(now_ts, scheduled_t, listed_at)?)?;
    let hi = idx.ck_add(b)?;
    let lo = idx.ck_sub(b)?;
    if med > hi {
        med = hi;
    }
    if med < lo {
        med = lo;
    }
    if med < I256::ZERO {
        med = I256::ZERO;
    }
    if med > WAD.as_i256() {
        med = WAD.as_i256();
    }
    Ok(Some(med.as_u256()))
}

/// `PricingMath.fundingRate`: trunc0(f * 1000 / 86400), f clamped to ±0.05 min(I, 1 - I).
pub fn funding_rate(mark_wad: U256, index_wad: U256) -> Res<I256> {
    if mark_wad > WAD || index_wad > WAD {
        return Err(MathError::BadUnits);
    }
    let bound = mul_div(
        FUNDING_CLAMP_WAD,
        min_u(index_wad, WAD.ck_sub(index_wad)?),
        WAD,
    )?
    .as_i256();
    let mut f = mark_wad.as_i256().ck_sub(index_wad.as_i256())?;
    if f > bound {
        f = bound;
    }
    let neg = I256::ZERO.ck_sub(bound)?;
    if f < neg {
        f = neg;
    }
    f.ck_mul(I256::new(1000))?.ck_div(I256::new(86_400))
}

/// `PricingMath.recommendEpochRate`.
pub fn recommend_epoch_rate(
    funding_enabled: bool,
    price_ok: bool,
    mark_wad: U256,
    index_wad: U256,
    oi_lots: U256,
) -> Res<(bool, I256, u8)> {
    if !funding_enabled {
        return Ok((false, I256::ZERO, FUNDING_DISABLED));
    }
    if !price_ok {
        return Ok((false, I256::ZERO, FUNDING_STALE_PRICE));
    }
    if oi_lots == U256::ZERO {
        return Ok((false, I256::ZERO, FUNDING_ZERO_OI));
    }
    Ok((true, funding_rate(mark_wad, index_wad)?, FUNDING_OK))
}

/// `PricingMath.movementTrigger`: |p(now) - p(now - 300)| > 0.10; missing data never triggers.
pub fn movement_trigger(index: &[Sample], now_ts: u64) -> Res<bool> {
    if now_ts < MOVE_LOOKBACK {
        return Ok(false);
    }
    let (Some(a), Some(b)) = (
        value_at(index, now_ts, STALE_SECS)?,
        value_at(index, now_ts.ck_sub(MOVE_LOOKBACK)?, STALE_SECS)?,
    ) else {
        return Ok(false);
    };
    let d = a.ck_sub(b)?;
    Ok(d.unsigned_abs() > MOVE_THRESHOLD_WAD)
}
