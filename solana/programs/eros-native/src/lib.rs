//! Native complete-set custody and spot resolution, CP08.
use anchor_lang::prelude::*;
declare_id!("9d4sfzyVrx6DkunS8K5uTFpzPiNdrR5r6xGuxvVGdZQ6");
pub mod anchor;
pub mod errors;
pub mod events;
pub mod factory;
pub mod state;
pub mod vault;
pub use anchor::*;
use eros_engine::instructions::view::HaltView;
use eros_engine::ListingArgs;
pub use errors::*;
pub use factory::*;
pub use state::*;
pub use vault::*;

#[program]
pub mod eros_native {
    use super::*;
    pub fn initialize_native(ctx: Context<InitializeNative>, governance: Pubkey) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        factory::run_initialize_native(ctx, governance)
    }
    pub fn create_outcome_vault(
        ctx: Context<CreateOutcomeVault>,
        market_id: [u8; 32],
        rules_hash: [u8; 32],
        scheduled_t: u64,
        issuance_cap: [u8; 32],
    ) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_create_outcome_vault(ctx, market_id, rules_hash, scheduled_t, issuance_cap)
    }
    pub fn bind_market(ctx: Context<BindMarket>) -> Result<Pubkey> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_bind_market(ctx)
    }
    pub fn split(ctx: Context<SplitSets>, atoms: u64) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_split(ctx, atoms)
    }
    pub fn merge(ctx: Context<BurnSets>, atoms: u64) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_merge(ctx, atoms)
    }
    pub fn sync_resolution(ctx: Context<SyncResolution>) -> Result<[u8; 32]> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_sync_resolution(ctx)
    }
    pub fn redeem(ctx: Context<BurnSets>, yes_atoms: u64, no_atoms: u64) -> Result<u64> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_redeem(ctx, yes_atoms, no_atoms)
    }
    pub fn view_issuance_open(ctx: Context<ReadIssuance>) -> Result<bool> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_view_issuance_open(ctx)
    }
    pub fn view_redeem_value(
        ctx: Context<ReadVault>,
        yes_atoms: [u8; 32],
        no_atoms: [u8; 32],
    ) -> Result<[u8; 32]> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        vault::run_view_redeem_value(ctx, yes_atoms, no_atoms)
    }
    pub fn create_spot_market(
        ctx: Context<CreateSpotMarket>,
        listing: ListingArgs,
        engine_init: Vec<u8>,
    ) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        factory::run_create_spot_market(ctx, listing, engine_init)
    }
    pub fn halt(ctx: Context<ResolveAnchor>) -> Result<HaltView> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        anchor::run_halt(ctx)
    }
    pub fn materialize_scheduled_halt(ctx: Context<MaterializeAnchor>) -> Result<HaltView> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        anchor::run_materialize_scheduled_halt(ctx)
    }
    pub fn settle(ctx: Context<ResolveAnchor>, outcome: u8) -> Result<bool> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        anchor::run_settle(ctx, outcome)
    }
    pub fn settle_invalid(ctx: Context<ResolveAnchor>) -> Result<bool> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        anchor::run_settle_invalid(ctx)
    }
    pub fn register_dex_markets(ctx: Context<RegisterDexMarkets>) -> Result<()> {
        require!(ctx.remaining_accounts.is_empty(), NativeError::BadAccount);
        factory::run_register_dex_markets(ctx)
    }
}
