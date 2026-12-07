//! eros-oracle-core: the rules of `oracle/src` (MarketRegistry listing validation and its libraries
//! HostLib, FeedSpecLib, ClaimRenderer, VoidBound, BondMath) as pure functions, ported line for
//! line with the Solidity names and the same error codes (`BadFeed`, `BadTimes`, …). No account,
//! clock or hash syscall is touched here: time is an argument and keccak256 comes from the caller
//! (the programs pass the syscall, tests an independent implementation).
#![no_std]

extern crate alloc;

pub mod abi;
pub mod bond;
pub mod claim;
pub mod feedspec;
pub mod host;
pub mod registry;
pub mod types;

/// keccak256 over the concatenation of `parts` (the syscall on-chain).
pub type Keccak = fn(&[&[u8]]) -> [u8; 32];
