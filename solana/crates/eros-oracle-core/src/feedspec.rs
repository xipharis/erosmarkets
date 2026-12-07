//! `FeedSpecLib`: Layer 1 FeedSpec validation at listing and `specHash`. `validate` returns the
//! first failing `BadFeed` code in code order: 1 https, 2 host, 3 {id}, 4 urlParam, 5 L1 host !=
//! allowList[0], 6 path, 7 finalValue, 8 op/type, 9 decimals, 10 target, 11 buffer/timeout,
//! 12 authRef (13, a non-zero spec without a feed, is the registry's check with `is_zero`).

use crate::host;
use crate::types::FeedSpec;
use crate::Keccak;

pub const L1_HOST: u8 = 5;
pub const PATH: u8 = 6;
pub const FINAL_VALUE: u8 = 7;
pub const OP_TYPE: u8 = 8;
pub const DECIMALS: u8 = 9;
pub const TARGET: u8 = 10;
pub const TIMING: u8 = 11;
pub const AUTH_REF: u8 = 12;
const MAX_PATH: usize = 256;
const MAX_INDEX_DIGITS: usize = 6;
const MAX_DECIMALS: u8 = 18;
/// `ValueType`.
pub const STRING: u8 = 0;
pub const DECIMAL: u8 = 2;
/// `Op`: EQ, NEQ, GT, GTE, LT, LTE.
pub const NEQ: u8 = 1;
pub const LTE: u8 = 5;

/// Globals bounds for `bufferSecs` and `l1TimeoutSecs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct TimingBounds {
    pub buffer_min_secs: u32,
    pub buffer_max_secs: u32,
    pub l1_timeout_min_secs: u32,
    pub l1_timeout_max_secs: u32,
}

pub fn validate(spec: &FeedSpec, l1_host: &[u8], auth_ref_known: bool, b: &TimingBounds) -> u8 {
    let code = host::check_template(&spec.url_template);
    if code != host::OK {
        return code;
    }
    if !host::is_valid_url_param(&spec.url_param) {
        return host::BAD_URL_PARAM;
    }
    let url = host::substitute(&spec.url_template, &spec.url_param);
    let (_, h) = host::host_of(&url);
    if h != l1_host {
        return L1_HOST;
    }
    if !is_valid_path(&spec.final_path) || !is_valid_path(&spec.value_path) {
        return PATH;
    }
    if spec.final_value.is_empty() {
        return FINAL_VALUE;
    }
    if !is_valid_op_for_type(spec.value_type, spec.op) {
        return OP_TYPE;
    }
    if !is_valid_decimals(spec.value_type, spec.decimals) {
        return DECIMALS;
    }
    if !is_valid_target(&spec.target, spec.value_type, spec.decimals) {
        return TARGET;
    }
    if !is_valid_timing(spec.buffer_secs, spec.l1_timeout_secs, b) {
        return TIMING;
    }
    if !auth_ref_known {
        return AUTH_REF;
    }
    host::OK
}

/// `keccak256(abi.encode(spec))` (ABI-identical to the CRE workflow tuple; SD-25).
pub fn spec_hash(spec: &FeedSpec, keccak: Keccak) -> [u8; 32] {
    keccak(&[&crate::abi::encode_feed(spec)])
}

pub fn is_zero(s: &FeedSpec) -> bool {
    *s == FeedSpec::default()
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'$' | b'-')
}

/// `seg(.seg)*`, `seg = [A-Za-z0-9_$-]+` then zero or more `[n]`, `n = 0|[1-9][0-9]{0,5}`;
/// 1 to 256 bytes.
pub fn is_valid_path(p: &[u8]) -> bool {
    if p.is_empty() || p.len() > MAX_PATH {
        return false;
    }
    let at = |i: usize| p.get(i).copied();
    let mut i = 0usize;
    loop {
        let start = i;
        while at(i).is_some_and(is_name_char) {
            i = i.saturating_add(1);
        }
        if i == start {
            return false;
        }
        while at(i) == Some(b'[') {
            i = i.saturating_add(1);
            let ds = i;
            while at(i).is_some_and(|c| c.is_ascii_digit()) {
                i = i.saturating_add(1);
            }
            let digits = i.saturating_sub(ds);
            if digits == 0 || digits > MAX_INDEX_DIGITS {
                return false;
            }
            if digits > 1 && at(ds) == Some(b'0') {
                return false;
            }
            if at(i) != Some(b']') {
                return false;
            }
            i = i.saturating_add(1);
        }
        if i == p.len() {
            return true;
        }
        if at(i) != Some(b'.') {
            return false;
        }
        i = i.saturating_add(1);
    }
}

/// STRING allows EQ/NEQ only; INT and DECIMAL allow all six operators.
pub fn is_valid_op_for_type(value_type: u8, op: u8) -> bool {
    if value_type > DECIMAL || op > LTE {
        return false;
    }
    if value_type == STRING {
        return op <= NEQ;
    }
    true
}

/// `decimals` may be non-zero only for DECIMAL, and at most 18.
pub fn is_valid_decimals(value_type: u8, decimals: u8) -> bool {
    if value_type == DECIMAL {
        return decimals <= MAX_DECIMALS;
    }
    decimals == 0
}

/// INT `-?(0|[1-9][0-9]*)`; DECIMAL also `(\.[0-9]+)?` with at most `decimals` fractional digits;
/// STRING non-empty.
pub fn is_valid_target(t: &[u8], value_type: u8, decimals: u8) -> bool {
    if value_type == STRING {
        return !t.is_empty();
    }
    let at = |i: usize| t.get(i).copied();
    let mut i = 0usize;
    if at(i) == Some(b'-') {
        i = 1;
    }
    let int_start = i;
    while at(i).is_some_and(|c| c.is_ascii_digit()) {
        i = i.saturating_add(1);
    }
    let int_digits = i.saturating_sub(int_start);
    if int_digits == 0 || (int_digits > 1 && at(int_start) == Some(b'0')) {
        return false;
    }
    if i == t.len() {
        return true;
    }
    if value_type != DECIMAL || at(i) != Some(b'.') {
        return false;
    }
    i = i.saturating_add(1);
    let fs = i;
    while at(i).is_some_and(|c| c.is_ascii_digit()) {
        i = i.saturating_add(1);
    }
    let frac = i.saturating_sub(fs);
    i == t.len() && frac > 0 && frac <= usize::from(decimals)
}

/// `bufferSecs < l1TimeoutSecs`, each inside its globals bounds.
pub fn is_valid_timing(buffer: u32, timeout: u32, b: &TimingBounds) -> bool {
    buffer < timeout
        && buffer >= b.buffer_min_secs
        && buffer <= b.buffer_max_secs
        && timeout >= b.l1_timeout_min_secs
        && timeout <= b.l1_timeout_max_secs
}
