//! Shared units and enums: `MathTypes.sol` and `RiskTypes.sol`. Enum discriminants keep the
//! Solidity ordinals, so `as u8` matches `uint8(x)` on EVM.

use crate::num::{MathError, Res};
use ethnum::U256;

pub const ATOMS_PER_USDC: U256 = U256::new(1_000_000);
pub const LOTS_PER_CLAIM: U256 = U256::new(1000);
pub const WAD_PER_TICK: U256 = U256::new(1_000_000_000_000_000);
/// One winning lot pays 1,000 atoms = 1000 * Q.
pub const PAYOFF_Q_PER_LOT: U256 = U256::new(1_000 * 1_000_000_000_000_000_000);
pub const Q_PER_USDC: U256 = U256::new(1_000_000 * 1_000_000_000_000_000_000);
pub const MIN_TICK: u16 = 1;
pub const MAX_TICK: u16 = 999;
pub const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Side {
    Buy = 0,
    Sell = 1,
}

/// Engine-local encoding; never cast an external oracle enum into this enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FinalOutcome {
    Unset = 0,
    No = 1,
    Yes = 2,
    Invalid = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum OracleOutcome {
    None = 0,
    Yes = 1,
    No = 2,
    Invalid = 3,
}

/// `MathTypes.fromBinaryY`: settle(uint8 Y) with 0 = NO, 1 = YES.
pub fn from_binary_y(y: u8) -> Res<FinalOutcome> {
    match y {
        0 => Ok(FinalOutcome::No),
        1 => Ok(FinalOutcome::Yes),
        _ => Err(MathError::InvalidBinaryOutcome),
    }
}

/// `MathTypes.fromOracleOutcome`: explicit mapping from the oracle's differently ordered enum.
pub fn from_oracle_outcome(o: OracleOutcome) -> Res<FinalOutcome> {
    match o {
        OracleOutcome::Yes => Ok(FinalOutcome::Yes),
        OracleOutcome::No => Ok(FinalOutcome::No),
        OracleOutcome::Invalid => Ok(FinalOutcome::Invalid),
        OracleOutcome::None => Err(MathError::OutcomeNotFinal),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AccountingState {
    Ready = 0,
    RolloverSweep = 1,
    FloorSweep = 2,
    HaltSweep = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Trading = 0,
    BackingGrace = 1,
    BackingFloor = 2,
    ReduceOnly = 3,
    Halted = 4,
    ClaimsReady = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PricingMode {
    Bootstrap = 0,
    NormalPricing = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ClearingPhase {
    Live = 0,
    Halted = 1,
    Preparing = 2,
    Ready = 3,
    Complete = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AdmissionMode {
    Normal = 0,
    VoluntaryReduction = 1,
    ForcedReduction = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum StepStatus {
    Filled = 0,
    PruneMaker = 1,
    StopTaker = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RejectCode {
    None = 0,
    Halted = 1,
    BadStage = 2,
    OutsideBand = 3,
    BelowMinSize = 4,
    NoReduciblePosition = 5,
    MakerBelowIm = 6,
    MakerBelowMm = 7,
    TakerCapacity = 8,
    AccountDeficitCap = 9,
    MarketCoverage = 10,
    InvalidPriceOrSize = 11,
    StaleOrder = 12,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RemovalReason {
    UserCancel = 0,
    Expired = 1,
    StaleMarketEpoch = 2,
    StaleAccountEpoch = 3,
    StaleReduceVersion = 4,
    SelfTrade = 5,
    FailedReadmission = 6,
    Filled = 7,
    ReduceOnlyExhausted = 8,
    CrossedRemainder = 9,
    Replaced = 10,
}
