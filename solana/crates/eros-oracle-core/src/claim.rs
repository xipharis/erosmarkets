//! `ClaimRenderer`: the claim template's token rules and the worst-case rendered length the
//! registry bounds at listing. Tokens: MARKET_ID, CHAIN_ID, ORACLE, QUESTION, RULES, TAU_UTC,
//! TAU_UNIX (optional, at most once), OUTCOME, EVIDENCE, EVIDENCE_HASH, each in double braces;
//! every double opening brace must start one of them.
//!
//! SD-26: on Solana `{{CHAIN_ID}}` renders the CRE chain selector (a u64, at most 20 digits, as
//! EVM's chain id bound) and `{{ORACLE}}` the eros-oracle program id in base58 (at most 44
//! characters, where EVM's checksummed address is 42), so the worst case is 2 bytes longer.

use crate::host::index_of;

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
