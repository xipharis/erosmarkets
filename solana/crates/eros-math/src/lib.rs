//! Pure risk math kernel: port of `contracts/src/math/*` (CP02). No floats, checked arithmetic,
//! explicit directed rounding. Expected values come from the Python reference, never from this crate.
//!
//! | Rust module | Solidity libraries |
//! |---|---|
//! | `num` | `QMath`, Solady `FixedPointMathLib` (`fullMulDiv`, `sqrt`), `mulmod` |
//! | `types` | `MathTypes`, `RiskTypes` |
//! | `ledger` | `LedgerMath`, `CoverageMath`, `FeeMath`, `SettlementMath` |
//! | `funding` | `FundingMath`, `PremiumMath` |
//! | `margin` | `HazardMath`, `HorizonMath`, `MarginMath` |
//! | `pricing` | `PricingMath` (chain-id switch → `PricingProfile`, SD-19) |
//! | `admission` | `OrderAdmissionMath` |
//! | `liquidation` | `LiquidationMath` |
//! | `lifecycle` | `LifecycleMath` |
#![cfg_attr(not(test), no_std)]

pub mod admission;
pub mod funding;
pub mod ledger;
pub mod lifecycle;
pub mod liquidation;
pub mod margin;
pub mod num;
pub mod pricing;
pub mod prof;
pub mod types;

pub use ethnum::{I256, U256};
pub use num::{MathError, Res};
