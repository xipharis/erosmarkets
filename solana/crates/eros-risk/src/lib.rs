//! Risk & clearing state machine (CP04): a port of the EVM engine's risk, accounting, pricing,
//! liquidation and settlement modules (`contracts/src/{risk,engine,pricing,settlement}`), over
//! zero-copy storage. The same code runs in tests and inside the program (CP05).
//!
//! Layering follows the Solidity inheritance chain. Person A's posting layer (`accounting`) is the
//! only code that moves balances; the risk layers decide and then call it.
//!
//! Atomicity: an `Err` leaves storage partially written, exactly like an EVM revert before
//! rollback. On-chain the failed transaction discards every write; tests snapshot and restore.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod accounting;
pub mod accrual;
pub mod admission;
pub mod bridge;
pub mod clearing;
pub mod collateral;
pub mod config;
pub mod context;
pub mod custody;
pub mod engine;
pub mod error;
pub mod event;
pub mod halt;
pub mod hooks;
pub mod host;
pub mod liquidation;
pub mod payout;
pub mod pod;
pub mod previews;
pub mod pricing;
pub mod reservations;
pub mod reserve_vault;
pub mod sampler;
pub mod settlement;
pub mod state;
pub mod views;

pub use engine::Engine;
pub use error::{RiskError, R};
pub use event::Event;
pub use host::Host;
pub use pod::Addr;
pub use state::{Market, TraderRow};
