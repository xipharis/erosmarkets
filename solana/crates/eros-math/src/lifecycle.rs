//! `LifecycleMath.sol` (spec §5.1, §6.4, §8.3–8.5): time-derived stage, cutoffs, grace, the
//! bootstrap transition, INVALID readiness and finality acceptance. Times are Unix seconds.

use crate::num::{Ck, MathError, Res};
use crate::types::{FinalOutcome, PricingMode, Stage};

/// T - 12h30m.
pub const GRACE_START: u64 = 45_000;
/// T - 12h.
pub const FLOOR_START: u64 = 43_200;
/// T - 1h.
pub const REDUCE_ONLY_START: u64 = 3_600;
pub const INVALID_WINDOW: u64 = 86_400;
pub const INVALID_GRACE: u64 = 3_600;
pub const VOID_SECS: u64 = 30 * 86_400;
pub const MIN_LISTING_HORIZON: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Admission {
    None = 0,
    BackedOnly = 1,
    Leveraged = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InvalidReadiness {
    NotYet = 0,
    CaptureTwap = 1,
    WaitGrace = 2,
    CaptureFallback = 3,
    Blocked = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ClaimsStatus {
    AwaitingOutcome = 0,
    OracleFinalPricePending = 1,
    OracleFinalPreparing = 2,
    RecoveryRequired = 3,
    Claimable = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageView {
    pub stage: Stage,
    /// New commitments must be exactly backed.
    pub full_backing_by_time: bool,
    /// At/after T - 12h.
    pub funding_frozen: bool,
    /// Floor: legacy deficient accounts may be taken over.
    pub legacy_takeover_window: bool,
    pub halted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GraceState {
    pub active: bool,
    /// effectiveAt of the risk epoch where the deficiency was first seen.
    pub anchor: u64,
}

/// `deriveStage`: strongest restriction wins; boundaries inclusive; `halt_at == 0` = no early halt.
pub fn derive_stage(
    now_ts: u64,
    scheduled_t: u64,
    halt_at: u64,
    monitor_restricted: bool,
    claims_ready: bool,
) -> StageView {
    let halted = now_ts >= scheduled_t || (halt_at != 0 && now_ts >= halt_at);
    let to_t = scheduled_t.saturating_sub(now_ts);
    let floor = to_t <= FLOOR_START;
    let grace = to_t <= GRACE_START;
    let stage = if halted {
        if claims_ready {
            Stage::ClaimsReady
        } else {
            Stage::Halted
        }
    } else if to_t <= REDUCE_ONLY_START || monitor_restricted {
        Stage::ReduceOnly
    } else if floor {
        Stage::BackingFloor
    } else if grace {
        Stage::BackingGrace
    } else {
        Stage::Trading
    };
    StageView {
        stage,
        full_backing_by_time: grace || halted,
        funding_frozen: floor || halted,
        legacy_takeover_window: floor && !halted,
        halted,
    }
}

/// `economicHaltAt`: scheduled markets halt at T even if the keeper is late.
pub fn economic_halt_at(scheduled_t: u64, early_halt_at: u64) -> u64 {
    if early_halt_at != 0 && early_halt_at < scheduled_t {
        early_halt_at
    } else {
        scheduled_t
    }
}

/// `accrualCutoff`: min(economicHaltAt, activeEpoch.end), respecting a frozen rollover cutoff.
pub fn accrual_cutoff(halt_at: u64, active_epoch_end: u64, frozen_rollover_cutoff: u64) -> u64 {
    let mut end = active_epoch_end;
    if frozen_rollover_cutoff != 0 && frozen_rollover_cutoff < end {
        end = frozen_rollover_cutoff;
    }
    halt_at.min(end)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FundingCutoffInputs {
    pub now_ts: u64,
    pub active_epoch_end: u64,
    pub scheduled_t: u64,
    /// 0 = none.
    pub funding_stop_at: u64,
    pub funding_fresh_through: u64,
    /// 0 = none.
    pub halt_at: u64,
    /// 0 = none.
    pub frozen_rollover_cutoff: u64,
}

/// `fundingCutoff`: earliest of every stop.
pub fn funding_cutoff(i: &FundingCutoffInputs) -> Res<u64> {
    let mut c = i.now_ts.min(i.active_epoch_end);
    c = c.min(i.scheduled_t.ck_sub(FLOOR_START)?);
    c = c.min(i.funding_fresh_through);
    for opt in [i.funding_stop_at, i.halt_at, i.frozen_rollover_cutoff] {
        if opt != 0 && opt < c {
            c = opt;
        }
    }
    Ok(c)
}

/// `graceOnTouch`: nonrenewable grace (assumption M-5): set once, cleared only at/above IM.
pub fn grace_on_touch(g: GraceState, below_im: bool, risk_epoch_effective_at: u64) -> GraceState {
    if !below_im {
        return GraceState::default();
    }
    if g.active {
        return g;
    }
    GraceState {
        active: true,
        anchor: risk_epoch_effective_at,
    }
}

/// `graceExpired`.
pub fn grace_expired(
    g: GraceState,
    grace_secs: u64,
    now_ts: u64,
    scheduled_t: u64,
    below_mm: bool,
) -> Res<bool> {
    if below_mm {
        return Ok(true);
    }
    if !g.active {
        return Ok(false);
    }
    let end = g
        .anchor
        .ck_add(grace_secs)?
        .min(scheduled_t.ck_sub(FLOOR_START)?);
    Ok(now_ts >= end)
}

/// `pricingTransition`: BOOTSTRAP -> NORMAL only at a completed epoch opening with every
/// candidate valid. Halt overrides every mode; a missing index forbids new exposure.
#[allow(clippy::fn_params_excessive_bools)] // mirrors the Solidity signature
pub fn pricing_transition(
    mode: PricingMode,
    at_completed_epoch_opening: bool,
    index_valid: bool,
    basis_valid: bool,
    perp_twap_valid: bool,
    perp_live_valid: bool,
    halted: bool,
) -> (PricingMode, Admission) {
    let all_valid = index_valid && basis_valid && perp_twap_valid && perp_live_valid;
    let mut next = mode;
    if mode == PricingMode::Bootstrap && at_completed_epoch_opening && all_valid {
        next = PricingMode::NormalPricing;
    }
    if halted || !index_valid {
        return (next, Admission::None);
    }
    if next == PricingMode::NormalPricing && all_valid {
        return (next, Admission::Leveraged);
    }
    (next, Admission::BackedOnly)
}

/// `listingValid`.
pub fn listing_valid(listed_at: u64, scheduled_t: u64, grace: u64, void_secs: u64) -> Res<bool> {
    Ok(scheduled_t >= listed_at.ck_add(MIN_LISTING_HORIZON)?
        && scheduled_t.ck_add(grace)? <= listed_at.ck_add(void_secs)?)
}

/// `invalidWindow`: [T - 24h, T].
pub fn invalid_window(scheduled_t: u64) -> Res<(u64, u64)> {
    Ok((scheduled_t.ck_sub(INVALID_WINDOW)?, scheduled_t))
}

/// `invalidReadiness`: early INVALID waits for T; the fallback only for listings that disclosed
/// it and only at/after T + grace; legacy listings are BLOCKED.
pub fn invalid_readiness(
    now_ts: u64,
    scheduled_t: u64,
    window_complete: bool,
    fallback_listed: bool,
    grace: u64,
) -> Res<InvalidReadiness> {
    if now_ts < scheduled_t {
        return Ok(InvalidReadiness::NotYet);
    }
    if window_complete {
        return Ok(InvalidReadiness::CaptureTwap);
    }
    if !fallback_listed {
        return Ok(InvalidReadiness::Blocked);
    }
    Ok(if now_ts >= scheduled_t.ck_add(grace)? {
        InvalidReadiness::CaptureFallback
    } else {
        InvalidReadiness::WaitGrace
    })
}

/// `acceptFinality`: UNSET accepts; the same outcome is idempotent; a different outcome errors.
pub fn accept_finality(stored: FinalOutcome, incoming: FinalOutcome) -> Res<(FinalOutcome, bool)> {
    if incoming == FinalOutcome::Unset {
        return Err(MathError::BadOutcome);
    }
    if stored == FinalOutcome::Unset {
        return Ok((incoming, true));
    }
    if stored == incoming {
        return Ok((stored, false));
    }
    Err(MathError::ConflictingFinalOutcome)
}

/// `outcomeFromY`: oracle binary Y (0 = NO, 1 = YES); other values error.
pub fn outcome_from_y(y: u8) -> Res<FinalOutcome> {
    match y {
        0 => Ok(FinalOutcome::No),
        1 => Ok(FinalOutcome::Yes),
        _ => Err(MathError::BadOutcome),
    }
}

/// `claimsStatus`.
pub fn claims_status(
    finality: FinalOutcome,
    price_ready: bool,
    snapshot_complete: bool,
    payout_complete: bool,
    liabilities_covered: bool,
) -> ClaimsStatus {
    if finality == FinalOutcome::Unset {
        return ClaimsStatus::AwaitingOutcome;
    }
    if !price_ready {
        return ClaimsStatus::OracleFinalPricePending;
    }
    if !snapshot_complete || !payout_complete {
        return ClaimsStatus::OracleFinalPreparing;
    }
    if !liabilities_covered {
        return ClaimsStatus::RecoveryRequired;
    }
    ClaimsStatus::Claimable
}
