//! eros-oracle accounts (MAPPING.md `eros-oracle` outline) and errors. The rules live in
//! `eros-oracle-core`; these are the stored values and their PDA seeds.

use anchor_lang::prelude::*;
use eros_oracle_core::types::Globals;

pub const ORACLE_SEED: &[u8] = b"oracle";
pub const GLOBALS_SEED: &[u8] = b"globals";
pub const PROVIDER_SEED: &[u8] = b"provider";
pub const AUTH_REF_SEED: &[u8] = b"auth_ref";
pub const CATEGORY_SEED: &[u8] = b"category";
pub const MARKET_TEXT_SEED: &[u8] = b"market_text";
pub const TRUST_SET_SEED: &[u8] = b"trust_set";
pub const WATCHDOG_SEED: &[u8] = b"watchdog";

/// SD-27: a trust set's committee holds at most this many members (EVM: unbounded), so member
/// revocations fit a 16-bit map and the committee fits one `create_trust_set` transaction.
pub const MAX_COMMITTEE: usize = 16;
/// SD-30: six Ed25519 signatures fit a reviewed-proposal transaction with an address lookup
/// table and a compact evidence URI. The committee membership cap remains sixteen.
pub const MAX_REVIEWED_SIGNATURES: u8 = 6;

/// The most bytes one instruction may add to an account (`MAX_PERMITTED_DATA_INCREASE`).
pub const MAX_DATA_INCREASE: usize = 10 * 1024;
/// SD-15: the staged listing text is at most this long (the largest claim template, 32 KiB, plus
/// question, rules and allow-list).
pub const MAX_LISTING_TEXT: u32 = 64 * 1024;

/// `ResolutionOracle` / `MarketRegistry` immutables and governance-set roles, PDA `["oracle"]`.
#[account]
#[derive(InitSpace)]
pub struct OracleConfig {
    pub governance: Pubkey,
    pub guardian: Pubkey,
    /// The collateral (bond) mint: EVM `usdc`.
    pub usdc: Pubkey,
    /// `MarketRegistry.lister`.
    pub lister: Pubkey,
    /// `MarketRegistry.factory`: the eros-engine or eros-native program (default = none: `create_market` refuses).
    pub factory: Pubkey,
    /// The CRE chain selector of this cluster (SD-10, SD-26).
    pub cre_chain_selector: u64,
    /// SD-08 cluster tag of signed payloads (from the deployment manifest; nonzero).
    pub cluster_tag: [u8; 32],
    /// `MarketRegistry.globalsVersion` (0 = none yet).
    pub globals_version: u32,
    /// `ResolutionOracle.trustSetCount` (ids start at 1).
    pub trust_set_count: u32,
    /// `ResolutionOracle.activeTrustSetId` (0 = none).
    pub active_trust_set_id: u32,
    /// Permanently disabled by `lock_production` (SD-10).
    pub sim_mode: bool,
    pub sim_forwarder: Pubkey,
    pub sim_forwarder_state: Pubkey,
    pub bump: u8,
}

/// `TrustSetInput`: every party a market trusts (keys are ed25519, SD-08).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq, InitSpace)]
pub struct TrustSetInput {
    /// The CRE Keystone Forwarder program (production) or the mock forwarder (sim) (SD-10).
    pub forwarder: Pubkey,
    /// The forwarder's configured state account; the authority PDA binds this state (SD-10).
    pub forwarder_state: Pubkey,
    pub production: bool,
    /// Accepted Layer 1 workflow ids: [old, new] during a redeploy.
    pub workflow_ids: [[u8; 32]; 2],
    /// The CRE workflow owner as the report metadata carries it (SD-10).
    pub workflow_owner: [u8; 20],
    /// 0 = not checked.
    pub workflow_name: [u8; 10],
    pub runner_attestor: Pubkey,
    /// Strictly ascending, non-zero (SD-27: at most `MAX_COMMITTEE`).
    #[max_len(MAX_COMMITTEE)]
    pub committee: Vec<Pubkey>,
    /// 1 <= threshold <= min(committee.len(), MAX_REVIEWED_SIGNATURES) (SD-30).
    pub threshold: u8,
    pub watchdog: Pubkey,
    /// The assertion venue program (`IAssertionVenue`).
    pub venue: Pubkey,
}

/// `TrustSet`, PDA `["trust_set", id]` (id as u32 little-endian).
#[account]
#[derive(InitSpace)]
pub struct TrustSet {
    pub id: u32,
    pub cfg: TrustSetInput,
    pub workflow_id_revoked: [bool; 2],
    pub attestor_revoked: bool,
    pub watchdog_revoked: bool,
    pub created_at: u64,
    /// `isMemberRevoked`: bit i = committee[i] (SD-27).
    pub member_revoked: u16,
    pub bump: u8,
}

/// `_watchdogSets[key]` and `lastHeartbeat[key]`, PDA `["watchdog", key]`.
#[account]
#[derive(InitSpace)]
pub struct Watchdog {
    pub key: Pubkey,
    /// Trust sets naming this key as their non-revoked watchdog (heartbeat authority).
    pub sets: u32,
    pub last_heartbeat: u64,
    pub bump: u8,
}

/// `Globals`, field for field (Borsh).
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct GlobalsArgs {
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

impl GlobalsArgs {
    pub fn core(&self) -> Globals {
        Globals {
            min_horizon_secs: self.min_horizon_secs,
            max_listing_horizon: self.max_listing_horizon,
            max_void_secs: self.max_void_secs,
            l2_min_secs: self.l2_min_secs,
            l2_max_secs: self.l2_max_secs,
            buffer_min_secs: self.buffer_min_secs,
            buffer_max_secs: self.buffer_max_secs,
            l1_timeout_min_secs: self.l1_timeout_min_secs,
            l1_timeout_max_secs: self.l1_timeout_max_secs,
            t_min_secs: self.t_min_secs,
            bond_bps_floor: self.bond_bps_floor,
            high_conf_floor_bps: self.high_conf_floor_bps,
            max_claim_bytes: self.max_claim_bytes,
            dvm_round_secs: self.dvm_round_secs,
            dvm_max_rolls: self.dvm_max_rolls,
            review_target_secs: self.review_target_secs,
            void_slack_secs: self.void_slack_secs,
            retry_window_secs: self.retry_window_secs,
            early_ttl_secs: self.early_ttl_secs,
            min_request_interval_secs: self.min_request_interval_secs,
            heartbeat_max_age_secs: self.heartbeat_max_age_secs,
            delta_pmax_bps: self.delta_pmax_bps,
            n_min: self.n_min,
            review_limit_atoms: self.review_limit_atoms,
            proposer_reward_atoms: self.proposer_reward_atoms,
        }
    }
}

/// One globals version, PDA `["globals", version (u32 LE)]`; every version stays readable.
#[account]
#[derive(InitSpace)]
pub struct GlobalsAccount {
    pub version: u32,
    pub globals: GlobalsArgs,
}

/// `_providerAllowed[keccak256(host)]`, PDA `["provider", keccak256(host)]`.
#[account]
#[derive(InitSpace)]
pub struct Provider {
    pub host_hash: [u8; 32],
    pub allowed: bool,
}

/// `authRefKnown[authRef]`, PDA `["auth_ref", authRef]`.
#[account]
#[derive(InitSpace)]
pub struct AuthRef {
    pub auth_ref: [u8; 32],
    pub known: bool,
}

/// `Category`, PDA `["category", categoryId]`.
#[account]
#[derive(InitSpace)]
pub struct Category {
    pub category_id: [u8; 32],
    pub gate_hash: [u8; 32],
    pub u95_bps: u16,
    pub sample_n: u32,
    pub validated: bool,
    /// `validated ? now : 0`.
    pub validated_at: u64,
}

/// SD-15: a market's listing text staged in chunks before `create_market`, PDA
/// `["market_text", marketId]`: the header, then `total_len` bytes.
#[account]
#[derive(InitSpace)]
pub struct MarketText {
    pub market_id: [u8; 32],
    pub lister: Pubkey,
    /// Declared at the first chunk; every later chunk must stay inside it.
    pub total_len: u32,
    /// Set by `create_market`; only abandoning a CREATED listing resets it.
    pub consumed: bool,
}
/// Bytes of `MarketText` before the staged text (discriminator included).
pub const MARKET_TEXT_HEADER: usize = 8 + MarketText::INIT_SPACE;

#[error_code]
pub enum OracleError {
    #[msg("the signer is not the required authority")]
    Unauthorized,
    #[msg("a required address is zero")]
    ZeroAddress,
    /// The failing §14.4 rule's code is in the log (`BadGlobals(<code>)`).
    #[msg("a globals bound is violated")]
    BadGlobals,
    #[msg("an instruction argument is out of range")]
    BadArgument,
    #[msg("the supplied hash does not match its preimage")]
    HashMismatch,
    #[msg("the staged listing text is already used")]
    TextConsumed,
    /// The failing C.3 rule's code is in the log (`BadTrustSet(<code>)`; 0 = no such set).
    #[msg("a trust set rule is violated")]
    BadTrustSet,
    #[msg("the key is not a member of the trust set's committee")]
    NotCommitteeMember,
    #[msg("the market id is zero or already listed")]
    DuplicateMarket,
    #[msg("no trust set is active")]
    NoActiveTrustSet,
    #[msg("no engine program is bound (factory)")]
    NoFactory,
    #[msg("the staged listing text is incomplete or does not match its hash")]
    TextIncomplete,
    #[msg("a group's markets must agree on exclusivity")]
    GroupMismatch,
    #[msg("the market has no Layer 1 feed")]
    NoFeed,
    #[msg("too early for this step")]
    TooEarly,
    /// The current state is in the log (`WrongState(<state>)`).
    #[msg("the market is not in a state this step acts in")]
    WrongState,
    #[msg("the engine call failed or returned an unexpected state")]
    EngineCallFailed,
    #[msg("the signature is missing, malformed or not from the required keys")]
    BadSignature,
    #[msg("fewer than the committee threshold signed")]
    NotEnoughSignatures,
    #[msg("committee signers must be strictly ascending")]
    SignersNotSorted,
    #[msg("the signed payload has expired")]
    SignatureExpired,
    /// The failing check is in the log (`BadPayload(<code>)`).
    #[msg("the signed payload does not match the market")]
    BadPayload,
    /// The failing gate rule is in the log (`GateClosed(<code>)`).
    #[msg("the panel auto gate does not pass")]
    GateClosed,
    #[msg("the outcome is NONE, unknown or already rejected")]
    OutcomeNotAllowed,
    #[msg("the exclusive group already has a YES")]
    GroupYesTaken,
    #[msg("the market has used every assertion attempt")]
    MaxAttempts,
    #[msg("the assertion could not finish before the void deadline")]
    ExpiryAfterVoidDeadline,
    /// `TreasuryShort(bond, have)` is in the log.
    #[msg("the assertion ledger cannot fund the bond")]
    TreasuryShort,
    #[msg("the market's funded bonds would exceed maxPerMarket")]
    PerMarketCapExceeded,
    #[msg("the market has no live, undisputed assertion in its liveness")]
    NoLiveAssertion,
    #[msg("maxOpenDisputes watchdog disputes are open")]
    TooManyOpenDisputes,
    /// Rule codes are in the log (`BadTimes(<code>)`, ...).
    #[msg("listing rule 2 (times) is violated")]
    BadTimes,
    #[msg("listing rule 3 (feed) is violated")]
    BadFeed,
    #[msg("listing rule 4 (allow-list) is violated")]
    BadAllowList,
    #[msg("listing rule 5 (AI config) is violated")]
    BadAIConfig,
    #[msg("listing rule 6 (venue config) is violated")]
    BadUMAConfig,
    /// `InsufficientLedger(ledger, need, have)` is in the log.
    #[msg("the ledger holds less than the amount")]
    InsufficientLedger,
    /// `BelowCommitments(need, have)` is in the log.
    #[msg("the assertion ledger does not cover every listing commitment")]
    BelowCommitments,
    #[msg("simulation mode is permanently disabled")]
    SimModeOff,
    #[msg("an active production trust set with a live workflow is required")]
    ProductionSetRequired,
    #[msg("the report does not match the market or observation window")]
    BadReport,
    #[msg("the forwarder metadata is malformed")]
    BadMetadata,
    #[msg("the workflow identity is not trusted")]
    WrongWorkflow,
    #[msg("the testnet faucet amount exceeds its per-call cap")]
    AboveFaucetCap,
}

/// Log the EVM error payload (its code) and return the program error.
pub fn coded(e: OracleError, name: &str, code: u8) -> Error {
    msg!("{}({})", name, code);
    e.into()
}
