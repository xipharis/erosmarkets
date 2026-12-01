//! Pure risk math kernel: port of `contracts/src/math/*` (CP02). No floats, checked arithmetic,
//! explicit directed rounding. Expected values come from the Python reference, never from this crate.
#![cfg_attr(not(test), no_std)]
