//! `MarketFactory` + `CollateralVault` constructor (`initialize_global`), `deployMarket`
//! (`create_market`) and the creation of the market's large accounts (`init_market_accounts`,
//! the engine constructor and `_initBook(8)`).

use crate::generated::EngineError;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::*;
use anchor_lang::prelude::*;
use anchor_spl::token::{Mint, Token, TokenAccount};
use eros_math::pricing::PricingProfile;
use eros_math::U256;
use eros_risk::pod::U256s;
use eros_risk::sampler::EngineSettings;
use eros_risk::state::ListingS;
use eros_risk::Engine;

/// `MarketFactory` constructor arguments that are not accounts.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct GlobalArgs {
    pub governance: Pubkey,
    pub treasury: Pubkey,
    pub registry: Pubkey,
    pub resolution_authority: Pubkey,
    pub backstop_allocator: Pubkey,
    /// `PricingProfile as u8` (SD-19; devnet uses FastTestnet = 1).
    pub pricing_profile: u8,
    /// SD-08 cluster tag (from the deployment manifest; nonzero).
    pub cluster_tag: [u8; 32],
}

/// `IMarketConfig.Listing`, field for field. Wide integers are 32-byte little-endian.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ListingArgs {
    pub market_id: [u8; 32],
    pub token: Pubkey,
    pub registry: Pubkey,
    pub resolution_authority: Pubkey,
    pub monitor: Pubkey,
    pub governance: Pubkey,
    pub source_hash: [u8; 32],
    pub rules_hash: [u8; 32],
    pub index_source_id: [u8; 32],
    pub index_signer: Pubkey,
    pub index_rules_hash: [u8; 32],
    pub scheduled_t: u64,
    pub listed_at: u64,
    pub capture_grace_secs: u64,
    pub void_secs: u64,
    pub min_order_lots: u64,
    pub max_order_lots: u64,
    pub max_liq_lots_per_slot: u64,
    pub fallback_price_wad: [u8; 32],
    pub deployment_cap_x: [u8; 32],
    pub depth_n_lots: [u8; 32],
    pub max_spread_wad: [u8; 32],
    pub bootstrap_band_wad: [u8; 32],
    pub max_traders: u32,
    pub fallback_listed: u8,
    pub template: u8,
    pub funding_enabled: u8,
}

fn w(b: &[u8; 32]) -> U256s {
    U256s::of(U256::from_le_bytes(*b))
}

impl ListingArgs {
    pub fn to_pod(&self) -> ListingS {
        ListingS {
            market_id: self.market_id,
            token: self.token.to_bytes(),
            registry: self.registry.to_bytes(),
            resolution_authority: self.resolution_authority.to_bytes(),
            monitor: self.monitor.to_bytes(),
            governance: self.governance.to_bytes(),
            source_hash: self.source_hash,
            rules_hash: self.rules_hash,
            index_source_id: self.index_source_id,
            index_signer: self.index_signer.to_bytes(),
            index_rules_hash: self.index_rules_hash,
            scheduled_t: self.scheduled_t,
            listed_at: self.listed_at,
            capture_grace_secs: self.capture_grace_secs,
            void_secs: self.void_secs,
            min_order_lots: self.min_order_lots,
            max_order_lots: self.max_order_lots,
            max_liq_lots_per_slot: self.max_liq_lots_per_slot,
            fallback_price_wad: w(&self.fallback_price_wad),
            deployment_cap_x: w(&self.deployment_cap_x),
            depth_n_lots: w(&self.depth_n_lots),
            max_spread_wad: w(&self.max_spread_wad),
            bootstrap_band_wad: w(&self.bootstrap_band_wad),
            max_traders: self.max_traders,
            fallback_listed: self.fallback_listed,
            template: self.template,
            funding_enabled: self.funding_enabled,
            _pad: 0,
        }
    }
}

// ------------------------------------------------------------------------- initialize_global

#[derive(Accounts)]
#[instruction(args: GlobalArgs)]
pub struct InitializeGlobal<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    /// The program's upgrade authority: only the deployer can bind the globals.
    pub upgrade_authority: Signer<'info>,
    #[account(constraint = program.programdata_address()? == Some(program_data.key()) @ EngineError::Unauthorized)]
    pub program: Program<'info, crate::program::ErosEngine>,
    #[account(constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key()) @ EngineError::Unauthorized)]
    pub program_data: Account<'info, ProgramData>,
    #[account(init, payer = payer, space = 8 + Global::INIT_SPACE, seeds = [GLOBAL_SEED], bump)]
    pub global: Account<'info, Global>,
    #[account(init, payer = payer, space = COLLATERAL_VAULT_SPACE, seeds = [VAULT_SEED], bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    #[account(
        init,
        payer = payer,
        seeds = [VAULT_SEED, VAULT_TOKEN_SEED],
        bump,
        token::mint = mint,
        token::authority = collateral_vault,
        token::token_program = token_program,
    )]
    pub vault_token: Account<'info, TokenAccount>,
    /// The collateral mint: six decimals, as the EVM `CollateralVault` (`BadUnits`).
    #[account(constraint = mint.decimals == 6 @ EngineError::BadUnits)]
    pub mint: Account<'info, Mint>,
    /// The treasury's vault account: fee reclassification credits it (A-I01).
    #[account(
        init,
        payer = payer,
        space = VAULT_ACCOUNT_SPACE,
        seeds = [VAULT_ACCOUNT_SEED, args.treasury.as_ref()],
        bump,
    )]
    pub treasury_vault: AccountLoader<'info, VaultAccount>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

pub fn run_initialize_global(ctx: Context<InitializeGlobal>, args: GlobalArgs) -> Result<()> {
    let none = Pubkey::default();
    if args.governance == none
        || args.treasury == none
        || args.registry == none
        || args.resolution_authority == none
        || args.pricing_profile > PricingProfile::FastTestnet as u8
        || args.cluster_tag == [0; 32]
    {
        return err!(EngineError::InvalidDependency);
    }
    ctx.accounts.collateral_vault.load_init()?;
    {
        let mut t = ctx.accounts.treasury_vault.load_init()?;
        t.owner = args.treasury;
        t.bump = ctx.bumps.treasury_vault;
    }
    let g = &mut ctx.accounts.global;
    g.governance = args.governance;
    g.mint = ctx.accounts.mint.key();
    g.decimals = ctx.accounts.mint.decimals;
    g.treasury = args.treasury;
    g.registry = args.registry;
    g.resolution_authority = args.resolution_authority;
    g.backstop_allocator = args.backstop_allocator;
    g.pricing_profile = args.pricing_profile;
    g.cluster_tag = args.cluster_tag;
    g.version = 1;
    g.bump = ctx.bumps.global;
    g.vault_bump = ctx.bumps.collateral_vault;
    g.vault_token_bump = ctx.bumps.vault_token;
    Ok(())
}

// ------------------------------------------------------------------------- create_market

#[derive(Accounts)]
#[instruction(listing: ListingArgs)]
pub struct CreateMarket<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    /// `msg.sender == registry`.
    pub registry: Signer<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump, has_one = registry @ EngineError::Unauthorized)]
    pub global: Account<'info, Global>,
    #[account(
        init,
        payer = payer,
        space = MARKET_SPACE,
        seeds = [MARKET_SEED, listing.market_id.as_ref()],
        bump,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    pub system_program: Program<'info, System>,
}

/// The listing hash: the digest the engine's `init_market` takes of the same parts (SD-21).
pub fn listing_hash(l: &ListingS) -> [u8; 32] {
    crate::host::digest(&eros_risk::config::listing_parts(l))
}

pub fn run_create_market(
    ctx: Context<CreateMarket>,
    listing: ListingArgs,
    expected_hash: [u8; 32],
    book_capacity: u32,
) -> Result<()> {
    let g = &ctx.accounts.global;
    if listing.market_id == [0; 32]
        || listing.registry != g.registry
        || listing.resolution_authority != g.resolution_authority
        || listing.governance != g.governance
        || listing.token != g.mint
    {
        return err!(EngineError::InvalidListing);
    }
    if !(MIN_BOOK_CAPACITY..=MAX_BOOK_CAPACITY).contains(&book_capacity) {
        return err!(EngineError::BadCapacity);
    }
    let l = listing.to_pod();
    // The engine constructor's clock-free checks, so an invalid listing never takes a market id.
    eros_risk::sampler::check_engine_config(&g.treasury.to_bytes(), &l).map_err(risk)?;
    match eros_risk::config::validate_listing(&l) {
        Ok((true, _)) => {}
        Ok((false, reason)) => return Err(risk(eros_risk::RiskError::BadListing(reason))),
        Err(e) => return Err(risk(e)),
    }
    let h = listing_hash(&l);
    if h != expected_hash {
        return err!(EngineError::ListingHashMismatch);
    }
    let mut mk = ctx.accounts.market.load_init()?;
    mk.market_id = listing.market_id;
    mk.listing_hash = h;
    mk.book_capacity = book_capacity;
    mk.creator = ctx.accounts.payer.key();
    mk.status = STATUS_CREATED;
    mk.bump = ctx.bumps.market;
    engine_of(&mut mk)?.cfg.listing = l;
    Ok(())
}

/// The registry recovers an abandoned id before any large accounts or economic state are bound.
#[derive(Accounts)]
pub struct CloseCreatedMarket<'info> {
    pub authority: Signer<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Account<'info, Global>,
    #[account(
        mut,
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
        close = rent_receiver,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    /// CHECK: the market creator paid the rent; checked before closing.
    #[account(mut)]
    pub rent_receiver: UncheckedAccount<'info>,
}

pub fn run_close_created_market(ctx: Context<CloseCreatedMarket>) -> Result<()> {
    let a = &ctx.accounts;
    if a.authority.key() != a.global.registry {
        return err!(EngineError::Unauthorized);
    }
    let market = a.market.load()?;
    if a.rent_receiver.key() != market.creator {
        return err!(EngineError::Unauthorized);
    }
    if market.status != STATUS_CREATED {
        return err!(EngineError::MarketExists);
    }
    Ok(())
}

// ------------------------------------------------------------------------- init_market_accounts

#[event_cpi]
#[derive(Accounts)]
pub struct InitMarketAccounts<'info> {
    /// The market's creator (`create_market` payer). `#[account(zero)]` does not make the large
    /// accounts sign, so without this anyone could bind accounts the creator created earlier.
    #[account(constraint = creator.key() == market.load()?.creator @ EngineError::Unauthorized)]
    pub creator: Signer<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Account<'info, Global>,
    #[account(seeds = [VAULT_SEED], bump = global.vault_bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    #[account(mut, seeds = [MARKET_SEED, market.load()?.market_id.as_ref()], bump = market.load()?.bump)]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(zero)]
    pub book: AccountLoader<'info, BookAccount>,
    #[account(zero)]
    pub traders: AccountLoader<'info, TraderTable>,
    #[account(zero)]
    pub observations: AccountLoader<'info, ObservationStore>,
    #[account(zero)]
    pub reserve: AccountLoader<'info, ReserveVault>,
}

// ------------------------------------------------------------------------- grow_book

/// The most bytes one instruction may add to an account (`MAX_PERMITTED_DATA_INCREASE`).
pub const MAX_DATA_INCREASE: usize = 10 * 1024;

/// SD-05: anyone grows a live market's order slab, paying the extra rent.
#[event_cpi]
#[derive(Accounts)]
pub struct GrowBook<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(
        mut,
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
        constraint = market.load()?.status == STATUS_LIVE @ EngineError::DeploymentFailed,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(mut, address = market.load()?.book @ EngineError::BadAccount)]
    pub book: AccountLoader<'info, BookAccount>,
    pub system_program: Program<'info, System>,
}

/// `BookGrown`: the order slab now holds `capacity` slots (slot 0 included).
#[event]
pub struct BookGrown {
    pub market: Pubkey,
    pub capacity: u32,
}

/// Append `additional` empty order slots. Growth never moves or rewrites a byte that exists:
/// the header, the levels and every live order keep their place, so every order id stays valid.
pub fn run_grow_book(ctx: Context<GrowBook>, additional: u32) -> Result<()> {
    let a = &ctx.accounts;
    if additional == 0 {
        return err!(EngineError::BadArgument);
    }
    let cap = a.market.load()?.book_capacity;
    let info = a.book.as_ref();
    if info.data_len() != book_bytes(cap) || a.book.load()?.capacity != cap {
        return err!(EngineError::BadAccount);
    }
    let new_cap = cap
        .checked_add(additional)
        .ok_or(EngineError::BadCapacity)?;
    let add_bytes = book_bytes(new_cap).saturating_sub(book_bytes(cap));
    if new_cap > MAX_BOOK_CAPACITY || add_bytes > MAX_DATA_INCREASE {
        return err!(EngineError::BadCapacity);
    }
    let new_len = book_bytes(new_cap);
    let need = Rent::get()?
        .minimum_balance(new_len)
        .saturating_sub(info.lamports());
    if need > 0 {
        anchor_lang::system_program::transfer(
            CpiContext::new(
                a.system_program.key(),
                anchor_lang::system_program::Transfer {
                    from: a.payer.to_account_info(),
                    to: info.clone(),
                },
            ),
            need,
        )?;
    }
    // The runtime zero-fills the grown region.
    info.resize(new_len)?;
    a.book.load_mut()?.capacity = new_cap;
    a.market.load_mut()?.book_capacity = new_cap;
    let market = a.market.key();
    emit_one(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        BookGrown {
            market,
            capacity: new_cap,
        },
    )
}

pub fn run_init_market_accounts(ctx: Context<InitMarketAccounts>) -> Result<()> {
    let a = &ctx.accounts;
    let market_key = a.market.key();
    let (book_key, traders_key, obs_key, reserve_key) = (
        a.book.key(),
        a.traders.key(),
        a.observations.key(),
        a.reserve.key(),
    );
    distinct(&[market_key, book_key, traders_key, obs_key, reserve_key])?;
    let mut mk = a.market.load_mut()?;
    if mk.status != STATUS_CREATED {
        return err!(EngineError::MarketExists);
    }
    let cap = mk.book_capacity;
    let sized = |info: &AccountInfo, want: usize| info.data_len() == want;
    if !sized(a.book.as_ref(), book_bytes(cap))
        || !sized(a.traders.as_ref(), table_bytes(0))
        || !sized(a.observations.as_ref(), OBS_BYTES)
        || !sized(a.reserve.as_ref(), RESERVE_BYTES)
    {
        return err!(EngineError::BadAccount);
    }
    {
        let mut b = a.book.load_init()?;
        b.market = market_key;
        b.capacity = cap;
    }
    a.traders.load_init()?.market = market_key;
    a.observations.load_init()?.market = market_key;
    a.reserve.load_init()?.market = market_key;

    let g = &a.global;
    let profile = if g.pricing_profile == PricingProfile::FastTestnet as u8 {
        PricingProfile::FastTestnet
    } else {
        PricingProfile::Production
    };
    let settings = EngineSettings {
        profile,
        max_halvings: MAX_HALVINGS,
        taker_fee_wad: U256::ZERO,
        market_key: market_key.to_bytes(),
        observation_domain: crate::host::observation_domain(&g.cluster_tag),
    };
    let expected = mk.listing_hash;
    let m = engine_of(&mut mk)?;
    let listing = m.cfg.listing;
    let mut book_data = a.book.as_ref().try_borrow_mut_data()?;
    let mut obs_data = a.observations.as_ref().try_borrow_mut_data()?;
    let mut rv_data = a.reserve.as_ref().try_borrow_mut_data()?;
    let parts = book_parts(&mut book_data)?;
    let obs = obs_of(&mut obs_data)?;
    let rv = reserve_of(&mut rv_data)?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, market_key);
    let mut rows: [eros_risk::TraderRow; 0] = [];
    let mut e = Engine::new(m, &mut rows, rv, obs, &mut host);
    let out = e
        .init_engine(&g.treasury.to_bytes(), &listing, &settings)
        .and_then(|()| {
            let mut book = eros_book::Book::new(parts.hdr, parts.levels, parts.orders);
            book.init(DEFAULT_MAX_FILLS, &mut e)
                .map_err(eros_risk::error::from_book)
        });
    let hash = e.m.cfg.listing_hash;
    finish(&host, out)?;
    if hash != expected {
        return err!(EngineError::ListingHashMismatch);
    }
    mk.book = book_key;
    mk.traders = traders_key;
    mk.observations = obs_key;
    mk.reserve = reserve_key;
    mk.status = STATUS_LIVE;
    let market_id = mk.market_id;
    drop(mk);
    let auth = a.event_authority.to_account_info();
    let prog = a.program.to_account_info();
    emit_events(&auth, &prog, market_key, &mut host.events)?;
    emit_one(
        &auth,
        &prog,
        MarketDeployed {
            market_id,
            engine: market_key,
            vault: a.collateral_vault.key(),
            listing_hash: hash,
        },
    )
}
