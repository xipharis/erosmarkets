//! `ClaimRenderer`: the claim template's token rules and the worst-case rendered length the
//! registry bounds at listing. Tokens: MARKET_ID, CHAIN_ID, ORACLE, QUESTION, RULES, TAU_UTC,
//! TAU_UNIX (optional, at most once), OUTCOME, EVIDENCE, EVIDENCE_HASH, each in double braces;
//! every double opening brace must start one of them.
//!
//! SD-26: on Solana `{{CHAIN_ID}}` renders the CRE chain selector (a u64, at most 20 digits, as
//! EVM's chain id bound) and `{{ORACLE}}` the eros-oracle program id in base58 (at most 44
//! characters, where EVM's checksummed address is 42), so the worst case is 2 bytes longer.

use crate::host::index_of;
use alloc::vec::Vec;

pub const TOKENS: [&[u8]; 10] = [
    b"{{MARKET_ID}}",
    b"{{CHAIN_ID}}",
    b"{{ORACLE}}",
    b"{{QUESTION}}",
    b"{{RULES}}",
    b"{{TAU_UTC}}",
    b"{{TAU_UNIX}}",
    b"{{OUTCOME}}",
    b"{{EVIDENCE}}",
    b"{{EVIDENCE_HASH}}",
];
const TAU_UNIX: usize = 6;

pub const LEN_MARKET_ID: usize = 66;
pub const LEN_CHAIN_ID: usize = 20;
/// SD-26: a base58 Solana address is at most 44 characters (EVM: 42).
pub const LEN_ORACLE: usize = 44;
pub const LEN_TAU_UTC: usize = 20;
pub const LEN_TAU_UNIX: usize = 20;
pub const LEN_OUTCOME: usize = 7;
pub const LEN_EVIDENCE_HASH: usize = 66;
pub const FIXED_TOKEN_OUTPUT: usize = LEN_MARKET_ID
    + LEN_CHAIN_ID
    + LEN_ORACLE
    + LEN_TAU_UTC
    + LEN_TAU_UNIX
    + LEN_OUTCOME
    + LEN_EVIDENCE_HASH;
pub const MIN_EVIDENCE: usize = 256;
/// `"Layer 1 CRE report, value " + 0x-hash + ", source "`.
pub const L1_EVIDENCE_FIXED: usize = 26 + 66 + 9;

/// The token at `i` (index, length), if any.
fn token_at(t: &[u8], i: usize) -> Option<(usize, usize)> {
    let rest = t.get(i..)?;
    TOKENS
        .iter()
        .enumerate()
        .find(|(_, tok)| rest.starts_with(tok))
        .map(|(k, tok)| (k, tok.len()))
}

/// (every `{{` starts a token, per-token counts, total token bytes).
fn scan(t: &[u8]) -> (bool, [usize; 10], usize) {
    let mut counts = [0usize; 10];
    let (mut i, mut bytes) = (0usize, 0usize);
    while let Some(at) = index_of(t, b"{{", i) {
        let Some((k, len)) = token_at(t, at) else {
            return (false, counts, 0);
        };
        counts[k] = counts[k].saturating_add(1);
        bytes = bytes.saturating_add(len);
        i = at.saturating_add(len);
    }
    (true, counts, bytes)
}

fn counts_valid(c: &[usize; 10]) -> bool {
    c.iter()
        .enumerate()
        .all(|(k, n)| if k == TAU_UNIX { *n <= 1 } else { *n == 1 })
}

pub fn is_valid_template(t: &[u8]) -> bool {
    let (ok, counts, _) = scan(t);
    ok && counts_valid(&counts)
}

/// Upper bound on the rendered claim (`l1_url_len`: the substituted Layer 1 URL, 0 without a
/// feed). `None` for a template whose tokens are invalid (EVM reverts `InvalidTemplate`).
pub fn worst_case_length(
    t: &[u8],
    question_len: usize,
    rules_len: usize,
    l1_url_len: usize,
) -> Option<usize> {
    let (ok, _, token_bytes) = scan(t);
    if !ok {
        return None;
    }
    let l1 = L1_EVIDENCE_FIXED.saturating_add(l1_url_len);
    Some(
        t.len()
            .saturating_sub(token_bytes)
            .saturating_add(question_len)
            .saturating_add(rules_len)
            .saturating_add(FIXED_TOKEN_OUTPUT)
            .saturating_add(l1.max(MIN_EVIDENCE)),
    )
}

/// `ClaimRenderer.Fields`. `chain_id` and `oracle` are the rendered texts: on Solana the CRE chain
/// selector in decimal and the program id in base58 (SD-26); `outcome` is `Outcome` (1 YES, 2 NO,
/// 3 INVALID).
pub struct Fields<'a> {
    pub market_id: [u8; 32],
    pub chain_id: &'a [u8],
    pub oracle: &'a [u8],
    pub question: &'a [u8],
    pub rules: &'a [u8],
    pub tau: u64,
    pub outcome: u8,
    pub evidence: &'a [u8],
    pub evidence_hash: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    InvalidTemplate,
    NoOutcome,
}

/// `0x` and 64 lowercase hex digits.
pub fn hex32(b: &[u8; 32]) -> Vec<u8> {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = Vec::with_capacity(66);
    s.extend_from_slice(b"0x");
    for x in b {
        s.push(H[usize::from(x >> 4)]);
        s.push(H[usize::from(x & 15)]);
    }
    s
}

/// `ClaimRenderer.l1Evidence`.
pub fn l1_evidence(value_hash: &[u8; 32], url: &[u8]) -> Vec<u8> {
    let mut s = b"Layer 1 CRE report, value ".to_vec();
    s.extend_from_slice(&hex32(value_hash));
    s.extend_from_slice(b", source ");
    s.extend_from_slice(url);
    s
}

/// `ClaimRenderer.render`: one pass; an invalid template wins over a missing outcome.
pub fn render(t: &[u8], f: &Fields<'_>) -> Result<Vec<u8>, RenderError> {
    let (mut out, mut counts, mut i) = (Vec::with_capacity(t.len()), [0usize; 10], 0usize);
    while let Some(at) = index_of(t, b"{{", i) {
        let (k, len) = token_at(t, at).ok_or(RenderError::InvalidTemplate)?;
        counts[k] = counts[k].saturating_add(1);
        out.extend_from_slice(&t[i..at]);
        value(k, f, &mut out);
        i = at.saturating_add(len);
    }
    if !counts_valid(&counts) {
        return Err(RenderError::InvalidTemplate);
    }
    if f.outcome == 0 {
        return Err(RenderError::NoOutcome);
    }
    out.extend_from_slice(&t[i..]);
    Ok(out)
}

fn value(k: usize, f: &Fields<'_>, out: &mut Vec<u8>) {
    match k {
        0 => out.extend_from_slice(&hex32(&f.market_id)),
        1 => out.extend_from_slice(f.chain_id),
        2 => out.extend_from_slice(f.oracle),
        3 => out.extend_from_slice(f.question),
        4 => out.extend_from_slice(f.rules),
        5 => utc(f.tau, out),
        6 => decimal(u128::from(f.tau), 1, out),
        7 => out.extend_from_slice(match f.outcome {
            1 => b"YES".as_slice(),
            2 => b"NO",
            _ => b"INVALID",
        }),
        8 => out.extend_from_slice(f.evidence),
        _ => out.extend_from_slice(&hex32(&f.evidence_hash)),
    }
}

/// `v` in decimal, zero-padded to at least `width` digits.
fn decimal(v: u128, width: usize, out: &mut Vec<u8>) {
    let mut d = [0u8; 39];
    let (mut n, mut v) = (0usize, v);
    loop {
        d[n] = b'0'.saturating_add(u8::try_from(v % 10).unwrap_or(0));
        n = n.saturating_add(1);
        v /= 10;
        if v == 0 {
            break;
        }
    }
    for _ in n..width {
        out.push(b'0');
    }
    out.extend(d[..n].iter().rev());
}

/// `YYYY-MM-DDTHH:MM:SSZ` (`DateTimeLib.timestampToDate`: the proleptic Gregorian civil date).
fn utc(ts: u64, out: &mut Vec<u8>) {
    let days = u128::from(ts / 86_400);
    let secs = u128::from(ts % 86_400);
    // Howard Hinnant's civil_from_days for days >= 0 (era 0 starts 0000-03-01). Every value is
    // small and non-negative (days < 2^64 / 86 400), so the saturating forms never saturate.
    let z = days.saturating_add(719_468);
    let era = z / 146_097;
    let doe = z.saturating_sub(era.saturating_mul(146_097));
    let yoe = doe
        .saturating_sub(doe / 1_460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let d = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let m = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let y = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(u128::from(m <= 2));
    decimal(y, 4, out);
    out.push(b'-');
    decimal(m, 2, out);
    out.push(b'-');
    decimal(d, 2, out);
    out.push(b'T');
    decimal(secs / 3_600, 2, out);
    out.push(b':');
    decimal(secs % 3_600 / 60, 2, out);
    out.push(b':');
    decimal(secs % 60, 2, out);
    out.push(b'Z');
}
