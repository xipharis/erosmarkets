//! On-chain price-time CLOB: port of `contracts/src/Book.sol` (CP03).
//!
//! 999 ticks (0.001..0.999) per side, a bitmap for best-price lookup, FIFO levels, and a
//! fixed-capacity order slab with a free list and per-slot generations (public id = gen << 24 |
//! slot). The book drives Risk & Clearing only through [`BookRiskHooks`], with the same call order
//! as `IBookRiskHooks`: one action and one taker permit per order, one `try_matched_fill` per
//! examined maker, and an unrest only for lots that stop resting unfilled. The book never touches
//! accounts and risk never touches the book.
//!
//! Solana differences (docs_port/SPEC_DELTAS.md):
//! - SD-01: expiry is a slot (`u64`), checked against the caller's current slot.
//! - SD-05: the order slab has a fixed capacity (`orders.len()`); a full book is `BookFull`. The
//!   MIP-8 "never return to zero" tricks (bitmap sentinel, `Level.used`) are dropped.
//!
//! Atomicity: an `Err` leaves the in-memory book in an undefined state, exactly as an EVM revert
//! would before rollback. On-chain, the failed transaction discards every account write.
#![cfg_attr(not(test), no_std)]

mod book;
mod types;

pub use book::Book;
pub use types::*;
