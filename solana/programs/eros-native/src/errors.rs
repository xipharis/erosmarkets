use anchor_lang::prelude::*;

#[error_code]
pub enum NativeError {
    BadConfig,
    AlreadyBound,
    NotBound,
    NotListed,
    BindingMismatch,
    IssuanceClosed,
    CapExceeded,
    ZeroAmount,
    Resolved,
    NotResolved,
    FinalityNotAccepted,
    InvalidPricePending,
    BadSettlementPrice,
    RiskUnauthorized,
    BadListing,
    BadOutcome,
    ConflictingFinalOutcome,
    ScheduledHaltNotYet,
    OnlyRegistry,
    MarketExists,
    BadAccount,
    ArithmeticOverflow,
    ZeroAddress,
}
