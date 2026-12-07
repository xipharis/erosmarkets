//! Registry listings and governance registration of the vault's two OpenBook markets.
use crate::{events::SpotMarketDeployed, state::*, NativeError};
use anchor_lang::prelude::*;
use anchor_spl::token::Mint;
use eros_dex::{MarketView, BASE_LOT_SIZE, QUOTE_LOT_SIZE};
use eros_engine::ListingArgs;

#[derive(Accounts)]
pub struct InitializeNative<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub upgrade_authority: Signer<'info>,
    #[account(constraint = program.programdata_address()? == Some(program_data.key()) @ NativeError::RiskUnauthorized)]
    pub program: Program<'info, crate::program::ErosNative>,
    #[account(constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key()) @ NativeError::RiskUnauthorized)]
    pub program_data: Account<'info, ProgramData>,
    #[account(init, payer = payer, space = 8 + NativeConfig::INIT_SPACE, seeds = [CONFIG_SEED], bump)]
    pub config: Account<'info, NativeConfig>,
    /// CHECK: the upgrade authority selects the executable oracle whose PDAs may sign.
    #[account(executable, constraint = oracle_program.key() != Pubkey::default() @ NativeError::ZeroAddress)]
    pub oracle_program: UncheckedAccount<'info>,
    #[account(constraint = collateral.decimals == DECIMALS @ NativeError::BadConfig)]
    pub collateral: Account<'info, Mint>,
    pub system_program: Program<'info, System>,
}

pub fn run_initialize_native(ctx: Context<InitializeNative>, governance: Pubkey) -> Result<()> {
    require_keys_neq!(governance, Pubkey::default(), NativeError::BadConfig);
    ctx.accounts.config.set_inner(NativeConfig {
        governance,
        oracle_program: ctx.accounts.oracle_program.key(),
        collateral: ctx.accounts.collateral.key(),
        bump: ctx.bumps.config,
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(listing: ListingArgs)]
pub struct CreateSpotMarket<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(address = Pubkey::find_program_address(&[REGISTRY_SIGNER_SEED], &config.oracle_program).0 @ NativeError::OnlyRegistry)]
    pub registry: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump,
              constraint = program.key() == crate::ID @ NativeError::BadAccount)]
    pub config: Account<'info, NativeConfig>,
    #[account(init_if_needed, payer = payer, space = SpotAnchor::SPACE, seeds = [ANCHOR_SEED, &listing.market_id], bump)]
    pub anchor: Box<Account<'info, SpotAnchor>>,
    pub system_program: Program<'info, System>,
}

pub fn run_create_spot_market(
    ctx: Context<CreateSpotMarket>,
    listing: ListingArgs,
    engine_init: Vec<u8>,
) -> Result<()> {
    let config = &ctx.accounts.config;
    let (resolution_authority, _) =
        Pubkey::find_program_address(&[RESOLUTION_SIGNER_SEED], &config.oracle_program);
    require!(
        listing.registry == ctx.accounts.registry.key()
            && listing.resolution_authority == resolution_authority
            && listing.token == config.collateral,
        NativeError::BadConfig
    );
    let market_id = listing.market_id;
    ctx.accounts
        .anchor
        .initialize(listing, &engine_init, ctx.bumps.anchor)?;
    emit_cpi!(SpotMarketDeployed {
        market_id,
        anchor: ctx.accounts.anchor.key(),
    });
    Ok(())
}

#[derive(Accounts)]
pub struct RegisterDexMarkets<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub governance: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = governance @ NativeError::RiskUnauthorized)]
    pub config: Account<'info, NativeConfig>,
    #[account(seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump)]
    pub vault: Account<'info, OutcomeVault>,
    #[account(init, payer = payer, space = 8 + NativeDexMarkets::INIT_SPACE, seeds = [DEX_MARKETS_SEED, &vault.market_id], bump)]
    pub markets: Account<'info, NativeDexMarkets>,
    /// CHECK: OpenBook owns the account; the handler decodes its header and verifies the YES pair.
    #[account(owner = eros_dex::ID @ NativeError::BadAccount)]
    pub yes_market: UncheckedAccount<'info>,
    /// CHECK: OpenBook owns the account; the handler decodes its header and verifies the NO pair.
    #[account(owner = eros_dex::ID @ NativeError::BadAccount)]
    pub no_market: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn run_register_dex_markets(ctx: Context<RegisterDexMarkets>) -> Result<()> {
    let a = ctx.accounts;
    for (account, base) in [(&a.yes_market, a.vault.yes), (&a.no_market, a.vault.no)] {
        let market = MarketView::read(&account.try_borrow_data()?)
            .map_err(|_| error!(NativeError::BadAccount))?;
        require!(
            market.base_mint == base && market.quote_mint == a.config.collateral,
            NativeError::BadAccount
        );
        require!(
            market.base_decimals == DECIMALS
                && market.quote_decimals == DECIMALS
                && market.base_lot_size == BASE_LOT_SIZE
                && market.quote_lot_size == QUOTE_LOT_SIZE
                && market.maker_fee == 0
                && market.taker_fee == 0
                && market.time_expiry == 0
                && market.open_orders_admin.is_none()
                && market.consume_events_admin.is_none()
                && market.close_market_admin.is_none()
                && market.oracle_a.is_none()
                && market.oracle_b.is_none(),
            NativeError::BadConfig
        );
    }
    a.markets.set_inner(NativeDexMarkets {
        market_id: a.vault.market_id,
        yes_market: a.yes_market.key(),
        no_market: a.no_market.key(),
        bump: ctx.bumps.markets,
    });
    Ok(())
}
