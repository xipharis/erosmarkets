//! `MarketRegistry` rules: the §14.4 globals bounds (`BadGlobals` codes) and `createMarket`
//! rules 2-6 (`BadTimes`, `BadFeed`, `BadAllowList`, `BadAIConfig`, `BadUMAConfig`), each returning
//! its first failing code in the EVM order, or 0; plus the hashes the listing derives. Rule 1
//! (identity, active trust set, group) and the steps 7-9 side effects belong to the program.
//!
//! `mainnet` selects the stricter §14.4 column (EVM: `block.chainid == 143`). Mainnet is not
//! authorized for the port; the flag is kept so the rules stay identical.

use crate::abi::{tuple, word_u64, Slot};
use crate::bond::{min_void_secs, VoidInputs};
use crate::claim;
use crate::feedspec::{self, TimingBounds};
use crate::host;
use crate::types::*;
use crate::Keccak;
use alloc::vec::Vec;

const MIN_SECS: u32 = 60;
const MAX_LISTING_HORIZON: u32 = 2_588_400;
const MAINNET_MIN_HORIZON: u32 = 86_400;
const MAINNET_L2_MIN: u32 = 3_600;
const MAX_VOID_SECS: u32 = 90 * 86_400;
const MAINNET_T_MIN: u32 = 7_200;
const MAINNET_BOND_BPS_FLOOR: u16 = 1_112;
const HIGH_CONF_FLOOR: u16 = 5_000;
const MAINNET_HIGH_CONF_FLOOR: u16 = 9_000;
const MAX_CLAIM_BYTES: u32 = 32_768;
const MAINNET_DVM_ROUND: u32 = 172_800;
const MAINNET_DVM_ROLLS: u8 = 4;
const MAINNET_REVIEW_TARGET: u32 = 7_200;
const MAINNET_VOID_SLACK: u32 = 172_800;
const MAINNET_RETRY_WINDOW: u32 = 3_600;
const MAX_EARLY_TTL: u32 = 86_400;
const MAINNET_EARLY_TTL: u32 = 3_600;
const MAX_REQUEST_INTERVAL: u32 = 3_600;
const MIN_HEARTBEAT_AGE: u32 = 300;
const MAX_HEARTBEAT_AGE: u32 = 3_600;
const MAX_DELTA_PMAX_BPS: u16 = 200;
const MAINNET_N_MIN: u32 = 150;
const MAX_PROPOSER_REWARD: u128 = 1_000_000_000;

fn pair(min: u32, max: u32) -> bool {
    min >= MIN_SECS && min <= max
}

/// `_globalsCode`: the first failing §14.4 rule (1 horizon … 17 proposer reward), or 0.
pub fn globals_code(g: &Globals, mainnet: bool) -> u8 {
    if g.min_horizon_secs < MIN_SECS
        || g.min_horizon_secs > g.max_listing_horizon
        || g.max_listing_horizon > MAX_LISTING_HORIZON
        || (mainnet && g.min_horizon_secs < MAINNET_MIN_HORIZON)
    {
        return 1;
    }
    if !pair(g.l2_min_secs, g.l2_max_secs) || (mainnet && g.l2_min_secs < MAINNET_L2_MIN) {
        return 2;
    }
    if !pair(g.buffer_min_secs, g.buffer_max_secs) {
        return 3;
    }
    if !pair(g.l1_timeout_min_secs, g.l1_timeout_max_secs) {
        return 4;
    }
    if g.max_void_secs > MAX_VOID_SECS {
        return 5;
    }
    if g.t_min_secs < if mainnet { MAINNET_T_MIN } else { MIN_SECS } {
        return 6;
    }
    if g.bond_bps_floor < if mainnet { MAINNET_BOND_BPS_FLOOR } else { 1 } {
        return 7;
    }
    if g.high_conf_floor_bps
        < if mainnet {
            MAINNET_HIGH_CONF_FLOOR
        } else {
            HIGH_CONF_FLOOR
        }
    {
        return 8;
    }
    if g.max_claim_bytes > MAX_CLAIM_BYTES {
        return 9;
    }
    if mainnet && (g.dvm_round_secs < MAINNET_DVM_ROUND || g.dvm_max_rolls < MAINNET_DVM_ROLLS) {
        return 10;
    }
    if mainnet
        && (g.review_target_secs < MAINNET_REVIEW_TARGET || g.void_slack_secs < MAINNET_VOID_SLACK)
    {
        return 11;
    }
    if g.retry_window_secs
        < if mainnet {
            MAINNET_RETRY_WINDOW
        } else {
            MIN_SECS
        }
    {
        return 12;
    }
    if g.early_ttl_secs < if mainnet { MAINNET_EARLY_TTL } else { MIN_SECS }
        || g.early_ttl_secs > MAX_EARLY_TTL
    {
        return 13;
    }
    if g.min_request_interval_secs < MIN_SECS || g.min_request_interval_secs > MAX_REQUEST_INTERVAL
    {
        return 14;
    }
    if g.heartbeat_max_age_secs < MIN_HEARTBEAT_AGE || g.heartbeat_max_age_secs > MAX_HEARTBEAT_AGE
    {
        return 15;
    }
    if g.delta_pmax_bps > MAX_DELTA_PMAX_BPS || g.n_min < if mainnet { MAINNET_N_MIN } else { 1 } {
        return 16;
    }
    if g.proposer_reward_atoms > MAX_PROPOSER_REWARD {
        return 17;
    }
    0
}

/// `_minVoidSecs` under `g`.
pub fn min_void(
    g: &Globals,
    has_feed: bool,
    l1_timeout: u32,
    l2_deadline: u32,
    liveness_reviewed: u64,
) -> u128 {
    min_void_secs(&VoidInputs {
        has_feed,
        l1_timeout_secs: l1_timeout,
        l2_deadline_secs: l2_deadline,
        liveness_reviewed,
        dvm_max_rolls: g.dvm_max_rolls,
        dvm_round_secs: g.dvm_round_secs,
        review_target_secs: g.review_target_secs,
        retry_window_secs: g.retry_window_secs,
        void_slack_secs: g.void_slack_secs,
    })
}

/// Rule 2 `BadTimes`: 1 horizon, 2 window, 3 l2 bounds, 4 voidSecs < bound, 5 voidSecs > max,
/// 6 engine gate `T + captureGraceSecs <= listedAt + voidSecs` (listedAt = now).
pub fn times_code(m: &MarketInput, g: &Globals, now: u64) -> u8 {
    let now = u128::from(now);
    let tau = u128::from(m.tau);
    if tau < now.saturating_add(u128::from(g.min_horizon_secs))
        || tau > now.saturating_add(u128::from(g.max_listing_horizon))
    {
        return 1;
    }
    if m.window_start >= m.window_end || m.window_end > m.tau {
        return 2;
    }
    if m.l2_deadline_secs < g.l2_min_secs || m.l2_deadline_secs > g.l2_max_secs {
        return 3;
    }
    let bound = min_void(
        g,
        m.has_feed,
        m.feed.l1_timeout_secs,
        m.l2_deadline_secs,
        m.uma.liveness_reviewed,
    );
    let void = u128::from(m.void_secs);
    if void < bound {
        return 4;
    }
    if m.void_secs > g.max_void_secs {
        return 5;
    }
    // tau >= now here (rule 1 held).
    if void
        < tau
            .saturating_sub(now)
            .saturating_add(u128::from(ENGINE_CAPTURE_GRACE_SECS))
    {
        return 6;
    }
    0
}

/// Rule 3 `BadFeed` 1-12 through `FeedSpecLib` (Layer 1 host = `allowList[0]`), 13 for a non-zero
/// spec on a market without a feed.
pub fn feed_code(m: &MarketInput, g: &Globals, auth_ref_known: impl Fn(&Key) -> bool) -> u8 {
    if !m.has_feed {
        return if feedspec::is_zero(&m.feed) { 0 } else { 13 };
    }
    let l1_host = m.allow_list.first().map_or(&[][..], |h| h.as_slice());
    let known = m.feed.auth_ref == [0; 32] || auth_ref_known(&m.feed.auth_ref);
    let b = TimingBounds {
        buffer_min_secs: g.buffer_min_secs,
        buffer_max_secs: g.buffer_max_secs,
        l1_timeout_min_secs: g.l1_timeout_min_secs,
        l1_timeout_max_secs: g.l1_timeout_max_secs,
    };
    feedspec::validate(&m.feed, l1_host, known, &b)
}

/// Rule 4 `BadAllowList`: 1 empty, 2 a host breaks the HostLib rules (checked for every host
/// first), 3 a host is not an allowed provider.
pub fn allow_list_code(hosts: &[Bytes], provider_allowed: impl Fn(&[u8]) -> bool) -> u8 {
    if hosts.is_empty() {
        return 1;
    }
    if !hosts.iter().all(|h| host::is_valid_host(h)) {
        return 2;
    }
    if !hosts.iter().all(|h| provider_allowed(h)) {
        return 3;
    }
    0
}

/// Rule 5 `BadAIConfig`: 1 model hashes (three, distinct, non-zero), 2 prompt, 3 calibrator,
/// 4 category, 5 `highConfBps` outside `[highConfFloorBps, 10 000]`.
pub fn ai_code(ai: &AiConfig, g: &Globals) -> u8 {
    let [a, b, c] = &ai.model_id_hashes;
    let z = [0u8; 32];
    if *a == z || *b == z || *c == z || a == b || a == c || b == c {
        return 1;
    }
    if ai.prompt_hash == z {
        return 2;
    }
    if ai.calibrator_hash == z {
        return 3;
    }
    if ai.category_id == z {
        return 4;
    }
    if ai.high_conf_bps < g.high_conf_floor_bps || u128::from(ai.high_conf_bps) > BPS {
        return 5;
    }
    0
}

/// Rule 6 `BadUMAConfig`: 1 currency, 2 minBond below the venue minimum, 3 bondBps below the floor,
/// 4 liveness (each >= tMinSecs, reviewed >= max(L1, auto)), 5 template tokens, 6 worst-case claim
/// length above `maxClaimBytes` (with the substituted Layer 1 URL for feed markets).
pub fn uma_code(m: &MarketInput, g: &Globals, venue_min: u128, usdc: &Key) -> u8 {
    let u = &m.uma;
    if u.bond_currency != *usdc {
        return 1;
    }
    if u.min_bond < venue_min {
        return 2;
    }
    if u.bond_bps < g.bond_bps_floor {
        return 3;
    }
    let t_min = u64::from(g.t_min_secs);
    if u.liveness_l1 < t_min
        || u.liveness_auto < t_min
        || u.liveness_reviewed < t_min
        || u.liveness_reviewed < u.liveness_l1
        || u.liveness_reviewed < u.liveness_auto
    {
        return 4;
    }
    if !claim::is_valid_template(&m.claim_template) {
        return 5;
    }
    let l1_url_len = if m.has_feed {
        host::substitute(&m.feed.url_template, &m.feed.url_param).len()
    } else {
        0
    };
    let max_len = claim::worst_case_length(
        &m.claim_template,
        m.question.len(),
        m.rules.len(),
        l1_url_len,
    )
    .unwrap_or(usize::MAX);
    if u128::try_from(max_len).unwrap_or(u128::MAX) > u128::from(g.max_claim_bytes) {
        return 6;
    }
    0
}

/// `rulesHash = keccak256(bytes(rules))` (== the engine listing's `rulesHash`).
pub fn rules_hash(rules: &[u8], keccak: Keccak) -> Key {
    keccak(&[rules])
}

/// `gateHash = keccak256(abi.encode(modelIdHashes, promptHash, calibratorHash, highConfBps))`.
pub fn gate_hash(ai: &AiConfig, keccak: Keccak) -> Key {
    let mut b = Vec::with_capacity(6 * 32);
    for h in &ai.model_id_hashes {
        b.extend_from_slice(h);
    }
    b.extend_from_slice(&ai.prompt_hash);
    b.extend_from_slice(&ai.calibrator_hash);
    b.extend_from_slice(&word_u64(u64::from(ai.high_conf_bps)));
    keccak(&[&b])
}

/// `abi.encode(string[] hosts)`: offset word, then the dynamic array.
pub fn encode_string_array(hosts: &[Bytes]) -> Vec<u8> {
    let slots: Vec<Slot<'_>> = hosts.iter().map(|h| Slot::Bytes(h)).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&word_u64(32));
    out.extend_from_slice(&word_u64(u64::try_from(hosts.len()).unwrap_or(u64::MAX)));
    out.extend_from_slice(&tuple(&slots));
    out
}

/// The engine listing's `sourceHash = keccak256(abi.encode(specHash, keccak256(abi.encode(allowList))))`.
pub fn source_hash(spec_hash: &Key, allow_list: &[Bytes], keccak: Keccak) -> Key {
    let list = keccak(&[&encode_string_array(allow_list)]);
    keccak(&[spec_hash, &list])
}

/// `keccak256(abi.encode(g))` (the `GlobalsSet` event's hash): 25 static words in field order.
pub fn globals_hash(g: &Globals, keccak: Keccak) -> Key {
    let w = |v: u64| word_u64(v);
    let mut words: Vec<[u8; 32]> = [
        g.min_horizon_secs,
        g.max_listing_horizon,
        g.max_void_secs,
        g.l2_min_secs,
        g.l2_max_secs,
        g.buffer_min_secs,
        g.buffer_max_secs,
        g.l1_timeout_min_secs,
        g.l1_timeout_max_secs,
        g.t_min_secs,
    ]
    .iter()
    .map(|v| w(u64::from(*v)))
    .collect();
    words.push(w(u64::from(g.bond_bps_floor)));
    words.push(w(u64::from(g.high_conf_floor_bps)));
    words.push(w(u64::from(g.max_claim_bytes)));
    words.push(w(u64::from(g.dvm_round_secs)));
    words.push(w(u64::from(g.dvm_max_rolls)));
    for v in [
        g.review_target_secs,
        g.void_slack_secs,
        g.retry_window_secs,
        g.early_ttl_secs,
        g.min_request_interval_secs,
        g.heartbeat_max_age_secs,
    ] {
        words.push(w(u64::from(v)));
    }
    words.push(w(u64::from(g.delta_pmax_bps)));
    words.push(w(u64::from(g.n_min)));
    for v in [g.review_limit_atoms, g.proposer_reward_atoms] {
        let mut x = [0u8; 32];
        x[16..].copy_from_slice(&v.to_be_bytes());
        words.push(x);
    }
    let flat: Vec<u8> = words.concat();
    keccak(&[&flat])
}
