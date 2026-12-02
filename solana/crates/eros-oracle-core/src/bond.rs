//! `VoidBound` and `BondMath`. Units: lots in, USDC atoms out; seconds.

use crate::types::{UmaConfig, ATOMS_PER_LOT, A_MAX, BPS};

/// `VoidBound.Inputs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoidInputs {
    pub has_feed: bool,
    pub l1_timeout_secs: u32,
    pub l2_deadline_secs: u32,
    pub liveness_reviewed: u64,
    pub dvm_max_rolls: u8,
    pub dvm_round_secs: u32,
    pub review_target_secs: u32,
    pub retry_window_secs: u32,
    pub void_slack_secs: u32,
}

/// `T_L1 + T_L2 + A_max·(T_live + (R_max + 2)·T_round) + (A_max − 1)·(T_r + T_retry) + T_slack`.
/// Every input is at most 64 bits, so the 128-bit result cannot overflow.
pub fn min_void_secs(i: &VoidInputs) -> u128 {
    let a_max = u128::from(A_MAX);
    let t_l1 = if i.has_feed {
        u128::from(i.l1_timeout_secs)
    } else {
        0
    };
    let per_attempt = u128::from(i.liveness_reviewed).saturating_add(
        (u128::from(i.dvm_max_rolls).saturating_add(2))
            .saturating_mul(u128::from(i.dvm_round_secs)),
    );
    let per_retry =
        u128::from(i.review_target_secs).saturating_add(u128::from(i.retry_window_secs));
    t_l1.saturating_add(u128::from(i.l2_deadline_secs))
        .saturating_add(a_max.saturating_mul(per_attempt))
        .saturating_add(a_max.saturating_sub(1).saturating_mul(per_retry))
        .saturating_add(u128::from(i.void_slack_secs))
}

/// `max(minBond, venueMinimumBond, ceil(oiLots × 1000 × bondBps / 10 000))`; `None` on overflow
/// (EVM reverts on the checked `oiLots × 1000`).
pub fn bond(
    oi_lots: u128,
    min_bond: u128,
    bond_bps: u16,
    venue_minimum_bond: u128,
) -> Option<u128> {
    let num = oi_lots
        .checked_mul(ATOMS_PER_LOT)?
        .checked_mul(u128::from(bond_bps))?;
    let b = num.div_ceil(BPS);
    Some(b.max(min_bond).max(venue_minimum_bond))
}

pub fn bond_for(oi_lots: u128, uma: &UmaConfig, venue_minimum_bond: u128) -> Option<u128> {
    bond(oi_lots, uma.min_bond, uma.bond_bps, venue_minimum_bond)
}

/// Fresh: not revoked, has sent a heartbeat, not in the future, at most `max_age` old.
pub fn is_watchdog_fresh(now: u64, last: u64, max_age: u32, revoked: bool) -> bool {
    if revoked || last == 0 || last > now {
        return false;
    }
    now.saturating_sub(last) <= u64::from(max_age)
}

/// `Path` (`OracleTypes.sol`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Path {
    None = 0,
    L1 = 1,
    L2Auto = 2,
    Reviewed = 3,
    Permissionless = 4,
}

/// `BondMath.liveness`: L1 / L2_AUTO fall back to the reviewed liveness when the watchdog is
/// not fresh. `None` for `Path::None` (EVM `NoPath`).
pub fn liveness(path: Path, uma: &UmaConfig, watchdog_fresh: bool) -> Option<u64> {
    match path {
        Path::None => None,
        Path::L1 if watchdog_fresh => Some(uma.liveness_l1),
        Path::L2Auto if watchdog_fresh => Some(uma.liveness_auto),
        _ => Some(uma.liveness_reviewed),
    }
}
