//! `HazardMath.sol`, `HorizonMath.sol`, `MarginMath.sol`: the margin kernel.
//!
//! Requirements, hazards, k and drift round UP; eps' rounds DOWN. Any risk-domain failure returns
//! full backing with a reason; only unit violations error (`BadUnits`, `PriceNotInterior`).

use crate::num::{max_u, min_u, mul_div, mul_div_up, signed, sqrt_up, Ck, MathError, Res, WAD};
use crate::types::{PAYOFF_Q_PER_LOT, SECONDS_PER_DAY};
use ethnum::{I256, U256};

const U1000: U256 = U256::new(1000);
const MAX_ABS_POSITION_LOTS: U256 = U256::new(1 << 40);
/// 2^180 Q (`MarginMath.MAX_ABS_CASH_Q`).
const MAX_ABS_CASH_Q: I256 = I256::from_words(1 << 52, 0);

// --------------------------------------------------------------------------- HazardMath

pub const OK: u8 = 0;
pub const SUM_AT_LEAST_ONE: u8 = 1;
pub const ADVERSE_AT_EPSILON: u8 = 2;
pub const EPS_PRIME_ZERO: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tail {
    pub full_backing: bool,
    pub reason: u8,
    pub a_adv_wad: U256,
    pub eps_prime_wad: U256,
    pub k_wad: U256,
}

/// `HazardMath.hazardUp`: min(1, hazard * h / 86400), rounded up.
pub fn hazard_up(hazard_wad_per_day: U256, h_secs: U256) -> Res<U256> {
    Ok(min_u(
        WAD,
        mul_div_up(hazard_wad_per_day, h_secs, U256::from(SECONDS_PER_DAY))?,
    ))
}

/// `HazardMath.hazardUpWad`: same with the horizon in wad-seconds.
pub fn hazard_up_wad(hazard_wad_per_day: U256, h_wad: U256) -> Res<U256> {
    Ok(min_u(
        WAD,
        mul_div_up(
            hazard_wad_per_day,
            h_wad,
            U256::from(SECONDS_PER_DAY).ck_mul(WAD)?,
        )?,
    ))
}

/// `HazardMath.tail`: directional adverse probability, eps' (down) and Cantelli k (up).
pub fn tail(a0_wad: U256, a1_wad: U256, is_long: bool, epsilon_wad: U256) -> Res<Tail> {
    crate::prof!(b"k_tail");
    if epsilon_wad == U256::ZERO || epsilon_wad >= WAD || a0_wad > WAD || a1_wad > WAD {
        return Err(MathError::BadUnits);
    }
    let mut t = Tail::default();
    if a0_wad.ck_add(a1_wad)? >= WAD {
        t.full_backing = true;
        t.reason = SUM_AT_LEAST_ONE;
        return Ok(t);
    }
    t.a_adv_wad = if is_long { a0_wad } else { a1_wad };
    if t.a_adv_wad >= epsilon_wad {
        t.full_backing = true;
        t.reason = ADVERSE_AT_EPSILON;
        return Ok(t);
    }
    t.eps_prime_wad = mul_div(
        epsilon_wad.ck_sub(t.a_adv_wad)?,
        WAD,
        WAD.ck_sub(t.a_adv_wad)?,
    )?;
    if t.eps_prime_wad == U256::ZERO {
        t.full_backing = true;
        t.reason = EPS_PRIME_ZERO;
        return Ok(t);
    }
    // k = sqrt((1 - eps') / eps') in wad: sqrt((WAD - e) * WAD^2 / e), all rounded up.
    t.k_wad = sqrt_up(mul_div_up(
        WAD.ck_sub(t.eps_prime_wad)?,
        WAD.ck_mul(WAD)?,
        t.eps_prime_wad,
    )?)?;
    Ok(t)
}

/// `HazardMath.driftUp`: mLong = (1-q) a1 / (1-a0-a1); mShort = q a0 / (1-a0-a1).
pub fn drift_up(q_wad: U256, a0_wad: U256, a1_wad: U256, is_long: bool) -> Res<(bool, U256)> {
    if q_wad > WAD {
        return Err(MathError::BadUnits);
    }
    if a0_wad.ck_add(a1_wad)? >= WAD {
        return Ok((false, U256::ZERO));
    }
    let denom = WAD.ck_sub(a0_wad)?.ck_sub(a1_wad)?;
    let m = if is_long {
        mul_div_up(WAD.ck_sub(q_wad)?, a1_wad, denom)?
    } else {
        mul_div_up(q_wad, a0_wad, denom)?
    };
    Ok((true, m))
}

// --------------------------------------------------------------------------- HorizonMath

/// Empirical sigma upper envelope: strictly increasing horizons with nondecreasing sigma.
#[derive(Debug, Clone, Copy)]
pub struct Envelope<'a> {
    pub h_secs: &'a [u64],
    pub sigma_wad: &'a [U256],
    pub valid_from: u64,
    pub valid_until: u64,
}

/// `HorizonMath.horizonSecsUp`: h0 + queue + ceil(|x| * 60 / (1000 v)).
pub fn horizon_secs_up(
    abs_lots: U256,
    h0_secs: U256,
    absorption_claims_per_min: U256,
    queue_secs: U256,
) -> Res<U256> {
    if absorption_claims_per_min == U256::ZERO {
        return Err(MathError::BadUnits);
    }
    h0_secs.ck_add(queue_secs)?.ck_add(mul_div_up(
        abs_lots.ck_mul(U256::new(60))?,
        U256::ONE,
        U1000.ck_mul(absorption_claims_per_min)?,
    )?)
}

/// `HorizonMath.horizonWadUp`: the same horizon in wad-seconds.
pub fn horizon_wad_up(
    abs_lots: U256,
    h0_secs: U256,
    absorption_claims_per_min: U256,
    queue_secs: U256,
) -> Res<U256> {
    crate::prof!(b"k_horiz");
    if absorption_claims_per_min == U256::ZERO {
        return Err(MathError::BadUnits);
    }
    h0_secs.ck_add(queue_secs)?.ck_mul(WAD)?.ck_add(mul_div_up(
        abs_lots.ck_mul(U256::new(60))?.ck_mul(WAD)?,
        U256::ONE,
        U1000.ck_mul(absorption_claims_per_min)?,
    )?)
}

fn sigma_theory(q_wad: U256, h: U256, secs_to_t: U256, scale: U256) -> Res<U256> {
    if q_wad == U256::ZERO || q_wad >= WAD {
        return Err(MathError::PriceNotInterior);
    }
    let t = if secs_to_t == U256::ZERO {
        U256::ONE
    } else {
        secs_to_t
    };
    let rad = mul_div_up(q_wad.ck_mul(WAD.ck_sub(q_wad)?)?, h, t.ck_mul(scale)?)?;
    Ok(min_u(sqrt_up(rad)?, WAD))
}

/// `HorizonMath.sigmaTheoryUpWad`: min(1, sqrt(q(1-q) h / max(T-t, 1s))), h in wad-seconds.
pub fn sigma_theory_up_wad(q_wad: U256, h_wad: U256, secs_to_t: U256) -> Res<U256> {
    sigma_theory(q_wad, h_wad, secs_to_t, WAD)
}

/// `HorizonMath.sigmaTheoryUp`: the same with h in seconds.
pub fn sigma_theory_up(q_wad: U256, h_secs: U256, secs_to_t: U256) -> Res<U256> {
    sigma_theory(q_wad, h_secs, secs_to_t, U256::ONE)
}

/// `HorizonMath.isValidEnvelope`.
pub fn is_valid_envelope(e: &Envelope<'_>) -> bool {
    let n = e.h_secs.len();
    if n == 0 || n != e.sigma_wad.len() {
        return false;
    }
    e.h_secs
        .windows(2)
        .zip(e.sigma_wad.windows(2))
        .all(|(h, s)| h[1] > h[0] && s[1] >= s[0])
}

/// `HorizonMath.envelopeAt`: the first bin with horizon >= h; `None` = unavailable.
pub fn envelope_at(e: &Envelope<'_>, h_secs: U256, now_ts: U256) -> Option<U256> {
    if !is_valid_envelope(e)
        || now_ts < U256::from(e.valid_from)
        || now_ts >= U256::from(e.valid_until)
    {
        return None;
    }
    e.h_secs
        .iter()
        .zip(e.sigma_wad)
        .find(|(h, _)| U256::from(**h) >= h_secs)
        .map(|(_, s)| *s)
}

/// `HorizonMath.sigmaUpper`: min(1, max(theory, realized, template)).
pub fn sigma_upper(theory_wad: U256, realized_wad: U256, template_wad: U256) -> U256 {
    min_u(WAD, max_u(theory_wad, max_u(realized_wad, template_wad)))
}

// --------------------------------------------------------------------------- MarginMath

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Template {
    Scheduled = 0,
    Continuous = 1,
    Deadline = 2,
    Unscheduled = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Status {
    #[default]
    Flat = 0,
    Healthy = 1,
    BelowIm = 2,
    BelowMm = 3,
    Nonpositive = 4,
}

pub const R_OK: u8 = 0;
pub const R_FLAT: u8 = 1;
pub const R_CAP_1X: u8 = 2;
pub const R_HAZARD_DOMAIN: u8 = 3;
pub const R_MISSING_CALIBRATION: u8 = 4;
pub const R_IM_CAP_MEETS_LOSS: u8 = 5;

#[derive(Debug, Clone, Copy)]
pub struct RiskParams<'a> {
    pub h0_secs: U256,
    pub absorption_claims_per_min: U256,
    pub queue_secs: U256,
    pub hazard0_wad_per_day: U256,
    pub hazard1_wad_per_day: U256,
    pub epsilon_wad: U256,
    pub gamma_wad: U256,
    pub s_wad: U256,
    /// USDC per claim^2, wad.
    pub lambda_wad_per_claim: U256,
    pub template: Template,
    pub calibrated: bool,
    pub deployment_cap_x: U256,
    pub realized: Envelope<'a>,
    pub template_env: Envelope<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Margin {
    pub mm_q: U256,
    pub im_q: U256,
    /// |x| * w exactly.
    pub worst_q: U256,
    pub full_backing: bool,
    pub reason: u8,
    pub cap_x: U256,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Health {
    pub status: Status,
    pub e0_q: I256,
    pub e1_q: I256,
    pub mark_equity_q: I256,
    pub mm_q: U256,
    pub im_q: U256,
    pub full_backing: bool,
}

/// `MarginMath.directionalCap`.
pub fn directional_cap(
    t: Template,
    is_long: bool,
    calibrated: bool,
    deployment_cap_x: U256,
) -> Res<U256> {
    if deployment_cap_x == U256::ZERO {
        return Err(MathError::BadUnits);
    }
    if !calibrated {
        return Ok(U256::ONE);
    }
    let c: u128 = match t {
        Template::Scheduled => 5,
        Template::Continuous => 3,
        Template::Deadline => {
            if is_long {
                3
            } else {
                1
            }
        }
        Template::Unscheduled => 1,
    };
    Ok(min_u(U256::new(c), deployment_cap_x))
}

/// `MarginMath.sideMargin`: per-sign margin for |x| lots at mark q with T - t seconds left.
pub fn side_margin(
    abs_lots: U256,
    is_long: bool,
    q_wad: U256,
    secs_to_t: U256,
    now_ts: U256,
    p: &RiskParams<'_>,
) -> Res<Margin> {
    crate::prof!(b"k_sidem");
    if abs_lots > MAX_ABS_POSITION_LOTS || q_wad > WAD {
        return Err(MathError::BadUnits);
    }
    let w = if is_long { q_wad } else { WAD.ck_sub(q_wad)? };
    let mut m = Margin {
        worst_q: abs_lots.ck_mul(U1000)?.ck_mul(w)?,
        ..Margin::default()
    };
    m.cap_x = directional_cap(p.template, is_long, p.calibrated, p.deployment_cap_x)?;
    if abs_lots == U256::ZERO {
        m.reason = R_FLAT;
        return Ok(m);
    }
    if m.cap_x == U256::ONE {
        return Ok(full(m, R_CAP_1X));
    }
    if q_wad == U256::ZERO || q_wad >= WAD {
        return Err(MathError::PriceNotInterior);
    }
    let rate = match rate_wad(abs_lots, is_long, q_wad, secs_to_t, now_ts, p)? {
        Ok(rate) => rate,
        Err(reason) => return Ok(full(m, reason)),
    };
    let lambda_term = mul_div_up(
        p.lambda_wad_per_claim.ck_mul(abs_lots)?.ck_mul(abs_lots)?,
        U256::ONE,
        U256::new(2),
    )?;
    let mm = abs_lots.ck_mul(U1000)?.ck_mul(rate)?.ck_add(lambda_term)?;
    m.mm_q = min_u(m.worst_q, mm);
    let im = max_u(
        mul_div_up(p.gamma_wad, m.mm_q, WAD)?,
        mul_div_up(m.worst_q, U256::ONE, m.cap_x)?,
    );
    m.im_q = min_u(m.worst_q, im);
    if m.im_q >= m.worst_q {
        m.full_backing = true;
        m.reason = R_IM_CAP_MEETS_LOSS;
    }
    Ok(m)
}

/// Per-claim adverse move rate m + k sigma + s in wad (`Ok`), or a full-backing reason (`Err`).
fn rate_wad(
    abs_lots: U256,
    is_long: bool,
    q_wad: U256,
    secs_to_t: U256,
    now_ts: U256,
    p: &RiskParams<'_>,
) -> Res<Result<U256, u8>> {
    let h = horizon_wad_up(
        abs_lots,
        p.h0_secs,
        p.absorption_claims_per_min,
        p.queue_secs,
    )?;
    let a0 = hazard_up_wad(p.hazard0_wad_per_day, h)?;
    let a1 = hazard_up_wad(p.hazard1_wad_per_day, h)?;
    let t = tail(a0, a1, is_long, p.epsilon_wad)?;
    if t.full_backing {
        return Ok(Err(R_HAZARD_DOMAIN));
    }
    let (_, drift) = drift_up(q_wad, a0, a1, is_long)?;
    let Some(sigma) = sigma(q_wad, h, secs_to_t, now_ts, p)? else {
        return Ok(Err(R_MISSING_CALIBRATION));
    };
    Ok(Ok(drift
        .ck_add(mul_div_up(t.k_wad, sigma, WAD)?)?
        .ck_add(p.s_wad)?))
}

/// max(theory, realized, template) capped at 1; `None` when calibration is missing. Envelope bins
/// are looked up at ceil(h) seconds (step-up).
fn sigma(
    q_wad: U256,
    h_wad: U256,
    secs_to_t: U256,
    now_ts: U256,
    p: &RiskParams<'_>,
) -> Res<Option<U256>> {
    let h_secs = mul_div_up(h_wad, U256::ONE, WAD)?;
    let (Some(s_r), Some(s_t)) = (
        envelope_at(&p.realized, h_secs, now_ts),
        envelope_at(&p.template_env, h_secs, now_ts),
    ) else {
        return Ok(None);
    };
    Ok(Some(sigma_upper(
        sigma_theory_up_wad(q_wad, h_wad, secs_to_t)?,
        s_r,
        s_t,
    )))
}

fn full(mut m: Margin, reason: u8) -> Margin {
    m.mm_q = m.worst_q;
    m.im_q = m.worst_q;
    m.full_backing = true;
    m.reason = reason;
    m
}

/// `MarginMath.checkAccount`: |cash| < 2^180 Q and |lots| <= 2^40.
pub fn check_account(cash_q: I256, lots: I256) -> Res<()> {
    if cash_q >= MAX_ABS_CASH_Q || cash_q <= I256::ZERO.ck_sub(MAX_ABS_CASH_Q)? {
        return Err(MathError::BadUnits);
    }
    let bound = MAX_ABS_POSITION_LOTS.as_i256();
    if lots > bound || lots < I256::ZERO.ck_sub(bound)? {
        return Err(MathError::BadUnits);
    }
    Ok(())
}

/// `MarginMath.endpoints`: E0 = c, E1 = c + 1000 Q n.
pub fn endpoints(cash_q: I256, lots: I256) -> Res<(I256, I256)> {
    check_account(cash_q, lots)?;
    Ok((
        cash_q,
        cash_q.ck_add(PAYOFF_Q_PER_LOT.as_i256().ck_mul(lots)?)?,
    ))
}

/// `MarginMath.markEquityQ`: E(q) = c + 1000 n qWad (no second WAD division).
pub fn mark_equity_q(cash_q: I256, lots: I256, q_wad: U256) -> Res<I256> {
    check_account(cash_q, lots)?;
    if q_wad > WAD {
        return Err(MathError::BadUnits);
    }
    cash_q.ck_add(I256::new(1000).ck_mul(lots)?.ck_mul(q_wad.as_i256())?)
}

/// `MarginMath.health`: status from the side margin; full backing compares exact endpoints.
pub fn health(cash_q: I256, lots: I256, q_wad: U256, m: &Margin) -> Res<Health> {
    let (e0_q, e1_q) = endpoints(cash_q, lots)?;
    let mut h = Health {
        e0_q,
        e1_q,
        mark_equity_q: mark_equity_q(cash_q, lots, q_wad)?,
        mm_q: m.mm_q,
        im_q: m.im_q,
        full_backing: m.full_backing,
        status: Status::Flat,
    };
    if lots == I256::ZERO {
        h.status = if cash_q >= I256::ZERO {
            Status::Flat
        } else {
            Status::Nonpositive
        };
        return Ok(h);
    }
    if m.full_backing {
        h.status = if h.e0_q >= I256::ZERO && h.e1_q >= I256::ZERO {
            Status::Healthy
        } else if h.mark_equity_q <= I256::ZERO {
            Status::Nonpositive
        } else {
            Status::BelowMm
        };
        return Ok(h);
    }
    h.status = if h.mark_equity_q <= I256::ZERO {
        Status::Nonpositive
    } else if h.mark_equity_q.as_u256() < m.mm_q {
        Status::BelowMm
    } else if h.mark_equity_q.as_u256() < m.im_q {
        Status::BelowIm
    } else {
        Status::Healthy
    };
    Ok(h)
}

/// `MarginMath.displayLeverageBps`: display only; floor(exposure * 1e4 / E) for E > 0.
pub fn display_leverage_bps(exposure_q: U256, equity_q: I256) -> Res<Option<U256>> {
    if equity_q <= I256::ZERO {
        return Ok(None);
    }
    Ok(Some(mul_div(
        exposure_q,
        U256::new(10_000),
        equity_q.as_u256(),
    )?))
}

/// `QMath.signed` on a margin value, for callers comparing equity against a requirement.
pub fn as_signed(v: U256) -> Res<I256> {
    signed(v)
}
