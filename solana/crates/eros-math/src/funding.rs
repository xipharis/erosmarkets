//! `FundingMath.sol` and `PremiumMath.sol`.

use crate::num::{
    abs, cash, max_u, min_u, mul_div, mul_div_up, mul_mod, position, positive, Ck, MathError, Res,
    WAD,
};
use ethnum::{I256, U256};

// --------------------------------------------------------------------------- FundingMath

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Delta {
    pub seconds_accrued: u64,
    pub index_q: I256,
    pub flow_q: U256,
    pub reserve_payment_q: I256,
    pub trader_payer_q: U256,
    pub stopped: bool,
}

/// `FundingMath.rate`: clamp(mark - index, ±min(I, 1-I)/20) * 1000 / 86400, truncated toward zero.
pub fn rate(mark_wad: U256, index_wad: U256) -> Res<I256> {
    if mark_wad > WAD || index_wad == U256::ZERO || index_wad >= WAD {
        return Err(MathError::Domain);
    }
    let mut basis = mark_wad.as_i256().ck_sub(index_wad.as_i256())?;
    let cap = min_u(index_wad, WAD.ck_sub(index_wad)?)
        .ck_div(U256::new(20))?
        .as_i256();
    if basis > cap {
        basis = cap;
    }
    let neg_cap = I256::ZERO.ck_sub(cap)?;
    if basis < neg_cap {
        basis = neg_cap;
    }
    basis.ck_mul(I256::new(1000))?.ck_div(I256::new(86_400))
}

/// `FundingMath.authorization`: min(oi * |r| * secondsLeft, slack).
pub fn authorization(oi: U256, r: I256, seconds_left: u64, slack_q: U256) -> Res<U256> {
    Ok(min_u(
        oi.ck_mul(abs(r))?.ck_mul(U256::from(seconds_left))?,
        slack_q,
    ))
}

/// `FundingMath.advance`: accrue up to what the budget affords; stop when it runs out.
pub fn advance(elapsed: u64, r: I256, oi: U256, reserve_lots: i128, budget: U256) -> Res<Delta> {
    if oi < abs(I256::from(reserve_lots)) {
        return Err(MathError::Domain);
    }
    let mut d = Delta::default();
    if oi == U256::ZERO || r == I256::ZERO {
        d.stopped = true;
        return Ok(d);
    }
    let per_second = oi.ck_mul(abs(r))?;
    let affordable = budget.ck_div(per_second)?;
    let accrued = min_u(U256::from(elapsed), affordable);
    d.seconds_accrued = u64::try_from(accrued).map_err(|_| MathError::Overflow)?;
    d.index_q = r.ck_mul(I256::from(d.seconds_accrued))?;
    d.flow_q = per_second.ck_mul(U256::from(d.seconds_accrued))?;
    d.reserve_payment_q = I256::from(reserve_lots).ck_mul(d.index_q)?;
    d.trader_payer_q = d.flow_q.ck_sub(positive(d.reserve_payment_q))?;
    d.stopped = affordable <= U256::from(elapsed);
    Ok(d)
}

// --------------------------------------------------------------------------- PremiumMath

/// 172800e36: 2 days in seconds × 1e36 (WAD hazard × WAD load). Words checked by
/// `charge_denominator_matches_definition`.
pub(crate) const CHARGE_DENOMINATOR: U256 =
    U256::from_words(0x1fb, 0xd045_7063_0dae_37c0_6467_3000_0000_0000);

const TWO_POW_182: U256 = U256::from_words(1 << 54, 0);
const TWO_POW_128: U256 = U256::from_words(1, 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Segment {
    pub principal_cash_q: I256,
    pub lots: i128,
    pub rate_q_per_lot_sec: I256,
    pub start: u64,
    pub funding_stop: u64,
    pub surcharge_until: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tariff {
    pub hazard0_wad_per_day: U256,
    pub hazard1_wad_per_day: U256,
    pub load_wad: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Charge {
    whole: U256,
    remainder: U256,
    slope_scale: U256,
}

/// `PremiumMath.positiveIntegralUp`: ceil of the positive-part area of a linear function.
pub fn positive_integral_up(a: I256, b: I256, dt: u64) -> Res<U256> {
    if abs(a) >= TWO_POW_182 || abs(b) > TWO_POW_128 || dt > 3600 {
        return Err(MathError::Domain);
    }
    let end = a.ck_add(b.ck_mul(I256::from(dt))?)?;
    let zero = I256::ZERO;
    if a >= zero && end >= zero {
        return mul_div_up(a.ck_add(end)?.as_u256(), U256::from(dt), U256::new(2));
    }
    if a <= zero && end <= zero {
        return Ok(U256::ZERO);
    }
    let two_b = U256::new(2).ck_mul(abs(b))?;
    if a < zero {
        return mul_div_up(end.as_u256(), end.as_u256(), two_b);
    }
    mul_div_up(a.as_u256(), a.as_u256(), two_b)
}

/// `PremiumMath.cumulative`: exact rational charge from the segment origin, rounded up once.
pub fn cumulative(s: &Segment, t: &Tariff, until: u64) -> Res<U256> {
    if until < s.start
        || until.ck_sub(s.start)? > 3600
        || abs(s.rate_q_per_lot_sec) > WAD
        || t.hazard0_wad_per_day > WAD
        || t.hazard1_wad_per_day > WAD
        || t.load_wad > WAD
    {
        return Err(MathError::Domain);
    }
    cash(s.principal_cash_q)?;
    position(I256::from(s.lots))?;
    let lots = I256::from(s.lots);
    let lots_rate = lots.ck_mul(s.rate_q_per_lot_sec)?;
    let mut charge = Charge {
        whole: U256::ZERO,
        remainder: U256::ZERO,
        slope_scale: max_u(abs(lots_rate), U256::ONE),
    };
    let mut left = s.start;
    while left < until {
        let mut right = until;
        if s.funding_stop > left && s.funding_stop < right {
            right = s.funding_stop;
        }
        if s.surcharge_until > left && s.surcharge_until < right {
            right = s.surcharge_until;
        }
        let funded = left.min(s.funding_stop);
        let mut c = s.principal_cash_q;
        if funded > s.start {
            c = c.ck_sub(lots_rate.ck_mul(I256::from(funded.ck_sub(s.start)?))?)?;
        }
        let slope = if left < s.funding_stop {
            lots_rate
        } else {
            I256::ZERO
        };
        let load = WAD
            .ck_add(t.load_wad)?
            .ck_mul(U256::new(if left < s.surcharge_until { 4 } else { 1 }))?;
        let duration = right.ck_sub(left)?;
        let neg_c = I256::ZERO.ck_sub(c)?;
        accumulate(
            &mut charge,
            neg_c,
            slope,
            duration,
            t.hazard0_wad_per_day.ck_mul(load)?,
        )?;
        accumulate(
            &mut charge,
            neg_c.ck_sub(lots.ck_mul(I256::new(1000 * 1_000_000_000_000_000_000))?)?,
            slope,
            duration,
            t.hazard1_wad_per_day.ck_mul(load)?,
        )?;
        left = right;
    }
    let denominator = CHARGE_DENOMINATOR.ck_mul(charge.slope_scale)?;
    let total = charge.whole.ck_add(charge.remainder.ck_div(denominator)?)?;
    if charge.remainder.ck_rem(denominator)? != U256::ZERO {
        return total.ck_add(U256::ONE);
    }
    Ok(total)
}

fn accumulate(
    charge: &mut Charge,
    intercept: I256,
    slope: I256,
    duration: u64,
    coefficient: U256,
) -> Res<()> {
    let endpoint = intercept.ck_add(slope.ck_mul(I256::from(duration))?)?;
    let zero = I256::ZERO;
    let mut denominator = CHARGE_DENOMINATOR;
    let mut remainder_scale = charge.slope_scale;
    let numerator = if intercept >= zero && endpoint >= zero {
        intercept
            .ck_add(endpoint)?
            .as_u256()
            .ck_mul(U256::from(duration))?
    } else if intercept <= zero && endpoint <= zero {
        return Ok(());
    } else {
        let positive_endpoint = if intercept > zero {
            intercept
        } else {
            endpoint
        }
        .as_u256();
        denominator = denominator.ck_mul(charge.slope_scale)?;
        remainder_scale = U256::ONE;
        positive_endpoint.ck_mul(positive_endpoint)?
    };
    charge.whole = charge
        .whole
        .ck_add(mul_div(numerator, coefficient, denominator)?)?;
    charge.remainder = charge
        .remainder
        .ck_add(mul_mod(numerator, coefficient, denominator)?.ck_mul(remainder_scale)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charge_denominator_matches_definition() {
        let expected = U256::new(172_800)
            .checked_mul(WAD)
            .and_then(|v| v.checked_mul(WAD))
            .unwrap();
        assert_eq!(CHARGE_DENOMINATOR, expected);
        assert_eq!(TWO_POW_182, U256::ONE.checked_shl(182).unwrap());
        assert_eq!(TWO_POW_128, U256::ONE.checked_shl(128).unwrap());
    }
}
