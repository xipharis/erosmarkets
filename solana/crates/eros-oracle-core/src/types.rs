//! `oracle/src/types/OracleTypes.sol` structs used by the registry. Strings are byte vectors;
//! addresses are 32-byte keys.

use alloc::vec::Vec;

pub type Bytes = Vec<u8>;
pub type Key = [u8; 32];

/// `OracleConst`.
pub const A_MAX: u64 = 3;
pub const ATOMS_PER_LOT: u128 = 1000;
pub const BPS: u128 = 10_000;
pub const MAX_EVIDENCE_URI_BYTES: usize = 256;
pub const ENGINE_CAPTURE_GRACE_SECS: u64 = 3600;
pub const ENGINE_FALLBACK_PRICE_WAD: u128 = 500_000_000_000_000_000;

/// `FeedSpec` (Layer 1 feed); `value_type` = `ValueType`, `op` = `Op`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedSpec {
    pub url_template: Bytes,
    pub url_param: Bytes,
    pub auth_ref: Key,
    pub final_path: Bytes,
    pub final_value: Bytes,
    pub value_path: Bytes,
    pub value_type: u8,
    pub decimals: u8,
    pub op: u8,
    pub target: Bytes,
    pub buffer_secs: u32,
    pub l1_timeout_secs: u32,
}

/// `AIConfig` (the allow-list is stored separately; `allowListPtr` has no Solana counterpart).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiConfig {
    pub model_id_hashes: [Key; 3],
    pub prompt_hash: Key,
    pub calibrator_hash: Key,
    pub category_id: Key,
    pub high_conf_bps: u16,
}

/// `UMAConfig` (the venue config: bond currency, bonds and liveness).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UmaConfig {
    pub bond_currency: Key,
    pub min_bond: u128,
    pub bond_bps: u16,
    pub liveness_l1: u64,
    pub liveness_auto: u64,
    pub liveness_reviewed: u64,
}

/// `MarketInput` (the listing pack).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarketInput {
    pub market_id: Key,
    pub question: Bytes,
    pub rules: Bytes,
    pub claim_template: Bytes,
    pub window_start: u64,
    pub window_end: u64,
    pub tau: u64,
    pub group_id: Key,
    pub group_exclusive: bool,
    pub has_feed: bool,
    pub feed: FeedSpec,
    pub allow_list: Vec<Bytes>,
    pub ai: AiConfig,
    pub uma: UmaConfig,
    pub l2_deadline_secs: u32,
    pub void_secs: u32,
    pub monitor: Key,
    pub oi_cap_lots: u128,
}

/// `Globals` (append-only, versioned).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Globals {
    pub min_horizon_secs: u32,
    pub max_listing_horizon: u32,
    pub max_void_secs: u32,
    pub l2_min_secs: u32,
    pub l2_max_secs: u32,
    pub buffer_min_secs: u32,
    pub buffer_max_secs: u32,
    pub l1_timeout_min_secs: u32,
    pub l1_timeout_max_secs: u32,
    pub t_min_secs: u32,
    pub bond_bps_floor: u16,
    pub high_conf_floor_bps: u16,
    pub max_claim_bytes: u32,
    pub dvm_round_secs: u32,
    pub dvm_max_rolls: u8,
    pub review_target_secs: u32,
    pub void_slack_secs: u32,
    pub retry_window_secs: u32,
    pub early_ttl_secs: u32,
    pub min_request_interval_secs: u32,
    pub heartbeat_max_age_secs: u32,
    pub delta_pmax_bps: u16,
    pub n_min: u32,
    pub review_limit_atoms: u128,
    pub proposer_reward_atoms: u128,
}
