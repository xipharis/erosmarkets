//! Per-market risk and clearing state machine: port of `contracts/src/risk/*`, `engine/*`,
//! `pricing/*` and `settlement/*` (CP04). Pure: token effects are recorded, not executed.
#![cfg_attr(not(test), no_std)]
