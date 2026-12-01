//! On-chain price-time CLOB: port of `contracts/src/Book.sol` (CP03). Drives risk only through the
//! `BookRiskHooks` seam; never touches accounts.
#![cfg_attr(not(test), no_std)]
