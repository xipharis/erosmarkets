//! Canonical native custody and spot-resolution records (CP08).
use anchor_lang::prelude::*;
use eros_engine::ListingArgs;

pub const REGISTRY_SIGNER_SEED: &[u8] = b"registry_signer";
pub const RESOLUTION_SIGNER_SEED: &[u8] = b"resolution_signer";
pub const CONFIG_SEED: &[u8] = b"native_config";
pub const VAULT_SEED: &[u8] = b"outcome_vault";
pub const YES_SEED: &[u8] = b"yes";
pub const NO_SEED: &[u8] = b"no";
pub const ESCROW_SEED: &[u8] = b"outcome_escrow";
pub const ANCHOR_SEED: &[u8] = b"spot_anchor";
pub const DEX_MARKETS_SEED: &[u8] = b"native_dex_markets";
pub const DECIMALS: u8 = 6;
pub const WAD: u64 = 1_000_000_000_000_000_000;
#[constant]
pub const INVALID_PRICE_WAD: u64 = 500_000_000_000_000_000u64;
pub const MAX_ISSUANCE_CAP: u128 = 1_000_000_000_000_000_000_000_000_000_000;

/// Initialized once by the native program's upgrade authority; read-only on market paths.
#[account]
#[derive(InitSpace)]
pub struct NativeConfig {
    pub governance: Pubkey,
    pub oracle_program: Pubkey,
    pub collateral: Pubkey,
    pub bump: u8,
}

/// All wide integers use the engine SDK's 32-byte little-endian representation.
#[account]
#[derive(InitSpace)]
pub struct OutcomeVault {
    pub market_id: [u8; 32],
    pub registry: Pubkey,
    pub collateral: Pubkey,
    pub rules_hash: [u8; 32],
    pub scheduled_t: u64,
    pub issuance_cap: [u8; 32],
    pub yes: Pubkey,
    pub no: Pubkey,
    pub engine: Pubkey,
    pub engine_program: Pubkey,
    pub resolved: bool,
    pub final_outcome: u8,
    pub payout_yes_wad: [u8; 32],
    pub outstanding_sets: [u8; 32],
    pub total_redeemed_atoms: [u8; 32],
    pub bump: u8,
}

/// Immutable, validated DEX market addresses registered after the mints exist.
#[account]
#[derive(InitSpace)]
pub struct NativeDexMarkets {
    pub market_id: [u8; 32],
    pub yes_market: Pubkey,
    pub no_market: Pubkey,
    pub bump: u8,
}

#[account]
pub struct SpotAnchor {
    pub listing: ListingArgs,
    pub listing_hash: [u8; 32],
    pub halted: bool,
    pub halt_recorded_at: u64,
    pub snapshot_id: [u8; 32],
    pub final_outcome: u8,
    pub bump: u8,
}
impl SpotAnchor {
    // ListingArgs Borsh: sixteen 32-byte values, seven u64, one u32 and three u8.
    pub const SPACE: usize = 8 + 575 + 32 + 1 + 8 + 32 + 1 + 1;
}
