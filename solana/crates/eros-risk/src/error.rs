//! Errors keep the Solidity names (SD-18: same-named errors collapse into one variant, as their
//! EVM selectors already do). Solidity arithmetic panics (0x11, 0x12) are `Arith`.

use eros_math::MathError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskError {
    // RiskStorage
    Unauthorized,
    BadState,
    BadUnits,
    Coverage,
    Rejected,
    Stale,
    // ReserveVault
    Locked,
    // CollateralVault
    TransferFailed,
    // PriceIngress / ObservationStore
    WrongMarket,
    UnknownSource,
    SourceAlreadyConfigured,
    BadSignature,
    DuplicateOrOldSequence,
    BackwardsObservation,
    FutureTimestamp,
    BadTimestampOrder,
    BadPrice,
    NonMonotoneSample,
    // RiskPricing
    OutsideBootstrapBand,
    PricingActivationUnavailable,
    // RiskContextPort / MonitorPolicy / BookRiskEngine
    AlreadyInitialized,
    BadListing(u8),
    RiskUnauthorized,
    ProfileHashMismatch,
    ProfileListingMismatch,
    ProfileHazardBounds,
    HazardDecrease,
    InvalidCalibratedProfile,
    // RiskAccountingBridge / OrderRisk / BookRiskEngine
    UnknownTrader(u32),
    StaleEpochMutation,
    ReserveSeedRequired,
    // BookRiskAdapter / OrderLifecycle
    ForcedReductionNotUserSelectable,
    TooManySteps,
    SnapshotMismatch,
    RestRejected(eros_math::types::RejectCode),
    UnexpectedCoverageFailure(u32),
    BadProposal,
    NotSizeDown,
    // FloorLifecycle / RiskLiquidation
    FloorNotActive,
    BadWorkBudget,
    // ResolutionIngress / SettlementController / ConversionGate
    ScheduledHaltNotYet,
    NotHalted,
    OutcomeOrPricePending,
    PreparationIncomplete,
    BadChunk,
    ConversionDisabled,
    ConversionNotEligible(u8),
    CashClaimsClosedByConversion,
    // BookRiskEngine
    UnsafeInitialConfiguration,
    InvalidDeploymentDependency,
    SameBlockBookSample,
    /// A book-level error raised while risk drove the book (liquidation's forced IOC).
    Book(eros_book::BookError<()>),
    /// Checked-arithmetic failure (Solidity `Panic(0x11)` / `Panic(0x12)`).
    Arith,
    /// A kernel error other than overflow/division/BadUnits (e.g. `Domain`).
    Math(MathError),
}

pub type R<T> = Result<T, RiskError>;

impl From<MathError> for RiskError {
    fn from(e: MathError) -> Self {
        match e {
            MathError::Overflow | MathError::DivisionByZero => RiskError::Arith,
            MathError::BadUnits => RiskError::BadUnits,
            other => RiskError::Math(other),
        }
    }
}

impl RiskError {
    /// The Solidity error name (for logs and the differential replay).
    pub fn name(&self) -> &'static str {
        match self {
            RiskError::Unauthorized => "Unauthorized",
            RiskError::BadState => "BadState",
            RiskError::BadUnits => "BadUnits",
            RiskError::Coverage => "Coverage",
            RiskError::Rejected => "Rejected",
            RiskError::Stale => "Stale",
            RiskError::Locked => "Locked",
            RiskError::TransferFailed => "TransferFailed",
            RiskError::WrongMarket => "WrongMarket",
            RiskError::UnknownSource => "UnknownSource",
            RiskError::SourceAlreadyConfigured => "SourceAlreadyConfigured",
            RiskError::BadSignature => "BadSignature",
            RiskError::DuplicateOrOldSequence => "DuplicateOrOldSequence",
            RiskError::BackwardsObservation => "BackwardsObservation",
            RiskError::FutureTimestamp => "FutureTimestamp",
            RiskError::BadTimestampOrder => "BadTimestampOrder",
            RiskError::BadPrice => "BadPrice",
            RiskError::NonMonotoneSample => "NonMonotoneSample",
            RiskError::OutsideBootstrapBand => "OutsideBootstrapBand",
            RiskError::PricingActivationUnavailable => "PricingActivationUnavailable",
            RiskError::AlreadyInitialized => "AlreadyInitialized",
            RiskError::BadListing(_) => "BadListing",
            RiskError::RiskUnauthorized => "RiskUnauthorized",
            RiskError::ProfileHashMismatch => "ProfileHashMismatch",
            RiskError::ProfileListingMismatch => "ProfileListingMismatch",
            RiskError::ProfileHazardBounds => "ProfileHazardBounds",
            RiskError::HazardDecrease => "HazardDecrease",
            RiskError::InvalidCalibratedProfile => "InvalidCalibratedProfile",
            RiskError::UnknownTrader(_) => "UnknownTrader",
            RiskError::StaleEpochMutation => "StaleEpochMutation",
            RiskError::ReserveSeedRequired => "ReserveSeedRequired",
            RiskError::ForcedReductionNotUserSelectable => "ForcedReductionNotUserSelectable",
            RiskError::TooManySteps => "TooManySteps",
            RiskError::SnapshotMismatch => "SnapshotMismatch",
            RiskError::RestRejected(_) => "RestRejected",
            RiskError::UnexpectedCoverageFailure(_) => "UnexpectedCoverageFailure",
            RiskError::BadProposal => "BadProposal",
            RiskError::NotSizeDown => "NotSizeDown",
            RiskError::FloorNotActive => "FloorNotActive",
            RiskError::BadWorkBudget => "BadWorkBudget",
            RiskError::ScheduledHaltNotYet => "ScheduledHaltNotYet",
            RiskError::NotHalted => "NotHalted",
            RiskError::OutcomeOrPricePending => "OutcomeOrPricePending",
            RiskError::PreparationIncomplete => "PreparationIncomplete",
            RiskError::BadChunk => "BadChunk",
            RiskError::ConversionDisabled => "ConversionDisabled",
            RiskError::ConversionNotEligible(_) => "ConversionNotEligible",
            RiskError::CashClaimsClosedByConversion => "CashClaimsClosedByConversion",
            RiskError::UnsafeInitialConfiguration => "UnsafeInitialConfiguration",
            RiskError::InvalidDeploymentDependency => "InvalidDeploymentDependency",
            RiskError::SameBlockBookSample => "SameBlockBookSample",
            RiskError::Book(b) => book_name(b),
            RiskError::Arith => "Arith",
            RiskError::Math(m) => math_name(*m),
        }
    }
}

fn math_name(e: MathError) -> &'static str {
    match e {
        MathError::Overflow | MathError::DivisionByZero => "Arith",
        MathError::Domain => "Domain",
        MathError::Bounds => "Bounds",
        MathError::BadUnits => "BadUnits",
        MathError::PriceNotInterior => "PriceNotInterior",
        MathError::Unsorted => "Unsorted",
        MathError::ReservationUnderflow => "ReservationUnderflow",
        MathError::ZeroWorkBudget => "ZeroWorkBudget",
        MathError::BadOutcome => "BadOutcome",
        MathError::ConflictingFinalOutcome => "ConflictingFinalOutcome",
        MathError::InvalidBinaryOutcome => "InvalidBinaryOutcome",
        MathError::OutcomeNotFinal => "OutcomeNotFinal",
    }
}

/// The Solidity name of a book error.
pub fn book_name<E>(e: &eros_book::BookError<E>) -> &'static str {
    use eros_book::BookError as B;
    match e {
        B::MarketExists => "MarketExists",
        B::NoMarket => "NoMarket",
        B::NotLive => "NotLive",
        B::NotOwner => "NotOwner",
        B::BookFull => "BookFull",
        B::BadTick => "BadTick",
        B::BadSize => "BadSize",
        B::BadMaxFills => "BadMaxFills",
        B::PostOnlyCrosses => "PostOnlyCrosses",
        B::BadExpiry => "BadExpiry",
        B::BatchActionLimit => "BatchActionLimit",
        B::BatchStepLimit => "BatchStepLimit",
        B::Overflow => "Arith",
        B::Risk(_) => "Risk",
    }
}

/// Collapse a book error raised under the risk hooks into one `RiskError`.
pub fn from_book(e: eros_book::BookError<RiskError>) -> RiskError {
    use eros_book::BookError as B;
    match e {
        B::Risk(r) => r,
        B::MarketExists => RiskError::Book(B::MarketExists),
        B::NoMarket => RiskError::Book(B::NoMarket),
        B::NotLive => RiskError::Book(B::NotLive),
        B::NotOwner => RiskError::Book(B::NotOwner),
        B::BookFull => RiskError::Book(B::BookFull),
        B::BadTick => RiskError::Book(B::BadTick),
        B::BadSize => RiskError::Book(B::BadSize),
        B::BadMaxFills => RiskError::Book(B::BadMaxFills),
        B::PostOnlyCrosses => RiskError::Book(B::PostOnlyCrosses),
        B::BadExpiry => RiskError::Book(B::BadExpiry),
        B::BatchActionLimit => RiskError::Book(B::BatchActionLimit),
        B::BatchStepLimit => RiskError::Book(B::BatchStepLimit),
        B::Overflow => RiskError::Arith,
    }
}
