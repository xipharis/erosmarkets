//! Solidity `abi.encode` for the oracle's hashed structs, so `specHash = keccak256(abi.encode(feed))`
//! is the same value the CRE workflow, the feedspec package and the EVM registry compute (kept from
//! EVM on purpose: SD-25).

use crate::types::FeedSpec;
use alloc::vec::Vec;

/// One ABI head or tail slot.
pub enum Slot<'a> {
    /// A static value, already a 32-byte word.
    Word([u8; 32]),
    /// A dynamic `string` / `bytes`.
    Bytes(&'a [u8]),
}

pub fn word_u64(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_usize(v: usize) -> [u8; 32] {
    word_u64(u64::try_from(v).unwrap_or(u64::MAX))
}

fn padded_len(n: usize) -> usize {
    n.div_ceil(32).saturating_mul(32)
}

/// The encoding of a tuple whose members are `slots` (heads, then tails in order).
pub fn tuple(slots: &[Slot<'_>]) -> Vec<u8> {
    let head = slots.len().saturating_mul(32);
    let mut tail_at = head;
    let mut out = Vec::new();
    for s in slots {
        match s {
            Slot::Word(w) => out.extend_from_slice(w),
            Slot::Bytes(b) => {
                out.extend_from_slice(&word_usize(tail_at));
                tail_at = tail_at
                    .saturating_add(32)
                    .saturating_add(padded_len(b.len()));
            }
        }
    }
    for s in slots {
        if let Slot::Bytes(b) = s {
            out.extend_from_slice(&word_usize(b.len()));
            out.extend_from_slice(b);
            out.resize(
                out.len()
                    .saturating_add(padded_len(b.len()).saturating_sub(b.len())),
                0,
            );
        }
    }
    out
}

/// `abi.encode(feed)`: one dynamic tuple argument, so an offset word (0x20) then the tuple.
pub fn encode_feed(f: &FeedSpec) -> Vec<u8> {
    let t = tuple(&[
        Slot::Bytes(&f.url_template),
        Slot::Bytes(&f.url_param),
        Slot::Word(f.auth_ref),
        Slot::Bytes(&f.final_path),
        Slot::Bytes(&f.final_value),
        Slot::Bytes(&f.value_path),
        Slot::Word(word_u64(u64::from(f.value_type))),
        Slot::Word(word_u64(u64::from(f.decimals))),
        Slot::Word(word_u64(u64::from(f.op))),
        Slot::Bytes(&f.target),
        Slot::Word(word_u64(u64::from(f.buffer_secs))),
        Slot::Word(word_u64(u64::from(f.l1_timeout_secs))),
    ]);
    let mut out = Vec::with_capacity(t.len().saturating_add(32));
    out.extend_from_slice(&word_u64(32));
    out.extend_from_slice(&t);
    out
}
