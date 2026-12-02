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
    /// `MarketRegistry.factory`: the eros-engine program (default = none: `create_market` refuses).
    pub factory: Pubkey,
    /// The CRE chain selector of this cluster (SD-10, SD-26).
    pub cre_chain_selector: u64,
    /// `MarketRegistry.globalsVersion` (0 = none yet).
    pub globals_version: u32,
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
    /// Set by `create_market`: staged text is never reused.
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
}

/// Log the EVM error payload (its code) and return the program error.
pub fn coded(e: OracleError, name: &str, code: u8) -> Error {
    msg!("{}({})", name, code);
    e.into()
}
