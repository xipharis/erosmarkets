//! `MarketRegistry` governance setters and listing-text staging (CP07 piece 1b). `createMarket`
//! (rules 1-6, steps 7-9) joins once the trust set, treasury and venue exist.

use crate::state::*;
use anchor_lang::prelude::*;
use eros_oracle_core::registry::{globals_code, globals_hash};

/// Constructor arguments that are not accounts.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct OracleArgs {
    pub governance: Pubkey,
    pub guardian: Pubkey,
    pub lister: Pubkey,
    /// The engine program (may be default: no listing until `set_factory`).
    pub factory: Pubkey,
    /// The cluster's CRE chain selector (from the deployment manifest).
    pub cre_chain_selector: u64,
    /// SD-08 cluster tag (from the deployment manifest; nonzero).
    pub cluster_tag: [u8; 32],
}

#[derive(Accounts)]
pub struct InitializeOracle<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    /// The program's upgrade authority: only the deployer binds the roles.
    pub upgrade_authority: Signer<'info>,
    #[account(constraint = program.programdata_address()? == Some(program_data.key()) @ OracleError::Unauthorized)]
    pub program: Program<'info, crate::program::ErosOracle>,
    #[account(constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key()) @ OracleError::Unauthorized)]
    pub program_data: Account<'info, ProgramData>,
    #[account(init, payer = payer, space = 8 + OracleConfig::INIT_SPACE, seeds = [ORACLE_SEED], bump)]
    pub config: Account<'info, OracleConfig>,
    /// The bond mint (EVM `usdc`).
    /// CHECK: recorded only; the treasury and venue check it as a mint when they use it.
    pub usdc: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn run_initialize_oracle(ctx: Context<InitializeOracle>, a: OracleArgs) -> Result<()> {
    let none = Pubkey::default();
    if a.governance == none
        || a.guardian == none
        || ctx.accounts.usdc.key() == none
        || a.cluster_tag == [0; 32]
    {
        return err!(OracleError::ZeroAddress);
    }
    let c = &mut ctx.accounts.config;
    c.governance = a.governance;
    c.guardian = a.guardian;
    c.usdc = ctx.accounts.usdc.key();
    c.lister = a.lister;
    c.factory = a.factory;
    c.cre_chain_selector = a.cre_chain_selector;
    c.cluster_tag = a.cluster_tag;
    c.globals_version = 0;
    c.trust_set_count = 0;
    c.active_trust_set_id = 0;
    c.sim_mode = a.cre_chain_selector == crate::sim::DEVNET_SELECTOR;
    c.bump = ctx.bumps.config;
    Ok(())
}

/// A governance-only change to `OracleConfig`.
#[event_cpi]
#[derive(Accounts)]
pub struct Governed<'info> {
    pub governance: Signer<'info>,
    #[account(mut, seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
}

#[event]
pub struct ListerSet {
    pub lister: Pubkey,
}

#[event]
pub struct FactorySet {
    pub factory: Pubkey,
}

pub fn run_set_lister(ctx: Context<Governed>, lister: Pubkey) -> Result<()> {
    ctx.accounts.config.lister = lister;
    emit_cpi!(ListerSet { lister });
    Ok(())
}

pub fn run_set_factory(ctx: Context<Governed>, factory: Pubkey) -> Result<()> {
    ctx.accounts.config.factory = factory;
    emit_cpi!(FactorySet { factory });
    Ok(())
}

// ------------------------------------------------------------------------- globals

#[event_cpi]
#[derive(Accounts)]
pub struct SetGlobals<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(mut, seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init,
        payer = governance,
        space = 8 + GlobalsAccount::INIT_SPACE,
        seeds = [GLOBALS_SEED, &config.globals_version.saturating_add(1).to_le_bytes()],
        bump,
    )]
    pub globals: Account<'info, GlobalsAccount>,
    pub system_program: Program<'info, System>,
}

#[event]
pub struct GlobalsSet {
    pub version: u32,
    /// `keccak256(abi.encode(g))`.
    pub globals_hash: [u8; 32],
}

pub fn run_set_globals(ctx: Context<SetGlobals>, g: GlobalsArgs) -> Result<()> {
    // Mainnet is not authorized: the stricter §14.4 column never applies to this deployment.
    let code = globals_code(&g.core(), false);
    if code != 0 {
        return Err(coded(OracleError::BadGlobals, "BadGlobals", code));
    }
    let c = &mut ctx.accounts.config;
    let v = c
        .globals_version
        .checked_add(1)
        .ok_or(OracleError::BadArgument)?;
    c.globals_version = v;
    let a = &mut ctx.accounts.globals;
    a.version = v;
    a.globals = g;
    emit_cpi!(GlobalsSet {
        version: v,
        globals_hash: globals_hash(&g.core(), crate::keccak),
    });
    Ok(())
}

// ------------------------------------------------------------------------- providers, auth refs, categories

#[event_cpi]
#[derive(Accounts)]
#[instruction(host_hash: [u8; 32])]
pub struct SetProvider<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init_if_needed,
        payer = governance,
        space = 8 + Provider::INIT_SPACE,
        seeds = [PROVIDER_SEED, host_hash.as_ref()],
        bump,
    )]
    pub provider: Account<'info, Provider>,
    pub system_program: Program<'info, System>,
}

#[event]
pub struct ProviderSet {
    pub host: Vec<u8>,
    pub allowed: bool,
}

pub fn run_set_provider(
    ctx: Context<SetProvider>,
    host_hash: [u8; 32],
    host: Vec<u8>,
    allowed: bool,
) -> Result<()> {
    if crate::keccak(&[&host]) != host_hash {
        return err!(OracleError::HashMismatch);
    }
    let p = &mut ctx.accounts.provider;
    p.host_hash = host_hash;
    p.allowed = allowed;
    emit_cpi!(ProviderSet { host, allowed });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(auth_ref: [u8; 32])]
pub struct SetAuthRef<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init_if_needed,
        payer = governance,
        space = 8 + AuthRef::INIT_SPACE,
        seeds = [AUTH_REF_SEED, auth_ref.as_ref()],
        bump,
    )]
    pub auth: Account<'info, AuthRef>,
    pub system_program: Program<'info, System>,
}

#[event]
pub struct AuthRefSet {
    pub auth_ref: [u8; 32],
    pub known: bool,
}

pub fn run_set_auth_ref(ctx: Context<SetAuthRef>, auth_ref: [u8; 32], known: bool) -> Result<()> {
    let a = &mut ctx.accounts.auth;
    a.auth_ref = auth_ref;
    a.known = known;
    emit_cpi!(AuthRefSet { auth_ref, known });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(category_id: [u8; 32])]
pub struct SetCategory<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init_if_needed,
        payer = governance,
        space = 8 + Category::INIT_SPACE,
        seeds = [CATEGORY_SEED, category_id.as_ref()],
        bump,
    )]
    pub category: Account<'info, Category>,
    pub system_program: Program<'info, System>,
}

#[event]
pub struct CategorySet {
    pub category_id: [u8; 32],
    pub gate_hash: [u8; 32],
    pub u95_bps: u16,
    pub sample_n: u32,
    pub validated: bool,
}

/// Every validated call stamps `validatedAt = now` (a changed validated category restarts its
/// clock); an unvalidated call clears it.
pub fn run_set_category(
    ctx: Context<SetCategory>,
    category_id: [u8; 32],
    gate_hash: [u8; 32],
    u95_bps: u16,
    sample_n: u32,
    validated: bool,
) -> Result<()> {
    let now = u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| OracleError::BadArgument)?;
    let c = &mut ctx.accounts.category;
    c.category_id = category_id;
    c.gate_hash = gate_hash;
    c.u95_bps = u95_bps;
    c.sample_n = sample_n;
    c.validated = validated;
    c.validated_at = if validated { now } else { 0 };
    emit_cpi!(CategorySet {
        category_id,
        gate_hash,
        u95_bps,
        sample_n,
        validated
    });
    Ok(())
}

// ------------------------------------------------------------------------- listing text (SD-15)

#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct BeginListingText<'info> {
    #[account(mut)]
    pub lister: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = lister @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init,
        payer = lister,
        space = MARKET_TEXT_HEADER,
        seeds = [MARKET_TEXT_SEED, market_id.as_ref()],
        bump,
    )]
    pub text: Account<'info, MarketText>,
    pub system_program: Program<'info, System>,
}

/// SD-15: open a market's staged listing text of `total_len` bytes (the lister only).
pub fn run_begin_listing_text(
    ctx: Context<BeginListingText>,
    market_id: [u8; 32],
    total_len: u32,
) -> Result<()> {
    if market_id == [0; 32] || total_len == 0 || total_len > MAX_LISTING_TEXT {
        return err!(OracleError::BadArgument);
    }
    let t = &mut ctx.accounts.text;
    t.market_id = market_id;
    t.lister = ctx.accounts.lister.key();
    t.total_len = total_len;
    t.consumed = false;
    Ok(())
}

#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct StageListingChunk<'info> {
    #[account(mut)]
    pub lister: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = lister @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        mut,
        seeds = [MARKET_TEXT_SEED, market_id.as_ref()],
        bump,
        has_one = lister @ OracleError::Unauthorized,
    )]
    pub text: Account<'info, MarketText>,
    pub system_program: Program<'info, System>,
}

/// Write `bytes` at `offset` of the staged text, growing the account to cover it (at most 10 KiB a
/// call, the lister paying the rent). Nothing may land outside the declared length, and nothing
/// changes once `create_market` has consumed the text.
pub fn run_stage_listing_chunk(
    ctx: Context<StageListingChunk>,
    _market_id: [u8; 32],
    offset: u32,
    bytes: Vec<u8>,
) -> Result<()> {
    let (total_len, consumed) = (ctx.accounts.text.total_len, ctx.accounts.text.consumed);
    if consumed {
        return err!(OracleError::TextConsumed);
    }
    let end = offset
        .checked_add(u32::try_from(bytes.len()).map_err(|_| OracleError::BadArgument)?)
        .ok_or(OracleError::BadArgument)?;
    if bytes.is_empty() || end > total_len {
        return err!(OracleError::BadArgument);
    }
    // The account must hold header + end bytes; grow it (Anchor writes the header back on exit).
    let info = ctx.accounts.text.to_account_info();
    let need = MARKET_TEXT_HEADER.saturating_add(end as usize);
    if info.data_len() < need {
        if need.saturating_sub(info.data_len()) > MAX_DATA_INCREASE {
            return err!(OracleError::BadArgument);
        }
        let rent = Rent::get()?
            .minimum_balance(need)
            .saturating_sub(info.lamports());
        if rent > 0 {
            anchor_lang::system_program::transfer(
                CpiContext::new(
                    ctx.accounts.system_program.key(),
                    anchor_lang::system_program::Transfer {
                        from: ctx.accounts.lister.to_account_info(),
                        to: info.clone(),
                    },
                ),
                rent,
            )?;
        }
        info.resize(need)?;
    }
    let mut d = info.try_borrow_mut_data()?;
    let at = MARKET_TEXT_HEADER.saturating_add(offset as usize);
    d.get_mut(at..at.saturating_add(bytes.len()))
        .ok_or(OracleError::BadArgument)?
        .copy_from_slice(&bytes);
    Ok(())
}

/// Audit fix (CP07): close a staged listing text that `create_market` has not consumed, so a
/// lister change never strands its `market_id`. The current lister or governance may close it; the
/// rent goes back to the lister who opened it and paid for it. A consumed text is never closed.
#[event_cpi]
#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct CloseListingText<'info> {
    /// The current lister or governance (checked in the handler).
    pub authority: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        mut,
        seeds = [MARKET_TEXT_SEED, market_id.as_ref()],
        bump,
        close = rent_receiver,
    )]
    pub text: Account<'info, MarketText>,
    /// CHECK: must be the lister that opened the text (it paid the rent); checked in the handler.
    #[account(mut)]
    pub rent_receiver: UncheckedAccount<'info>,
}

#[event]
pub struct ListingTextClosed {
    pub market_id: [u8; 32],
    pub by: Pubkey,
}

pub fn run_close_listing_text(ctx: Context<CloseListingText>, market_id: [u8; 32]) -> Result<()> {
    let a = &ctx.accounts;
    let by = a.authority.key();
    if by != a.config.lister && by != a.config.governance {
        return err!(OracleError::Unauthorized);
    }
    if a.rent_receiver.key() != a.text.lister {
        return err!(OracleError::Unauthorized);
    }
    if a.text.consumed {
        return err!(OracleError::TextConsumed);
    }
    emit_cpi!(ListingTextClosed { market_id, by });
    Ok(())
}
