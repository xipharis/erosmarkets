//! Permissionless keeper paths, price ingress, oracle-only resolution, monitor and governance
//! controls, claims and reserve redemption, and read-only views.

use super::common::*;
use super::trade::open_keeper_ledger;
use crate::generated::EngineError;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::*;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::set_return_data;
use anchor_spl::token::TokenAccount;
use eros_math::U256;
use eros_risk::pricing::Observation;
use eros_risk::state::ParamsS;
use eros_risk::RiskError;

fn emit<'info>(
    core: &MarketCore<'info>,
    auth: &AccountInfo<'info>,
    program: &AccountInfo<'info>,
    host: &ProgramHost,
) -> Result<()> {
    emit_events(auth, program, core.market.key(), &host.events)
}

/// Any caller; the market's state alone gates the operation.
#[event_cpi]
#[derive(Accounts)]
pub struct Keep<'info> {
    pub core: MarketCore<'info>,
}

/// Any caller, with the book.
#[event_cpi]
#[derive(Accounts)]
pub struct KeepBook<'info> {
    pub core: MarketCore<'info>,
    #[account(mut, address = core.market.load()?.book @ EngineError::BadAccount)]
    pub book: AccountLoader<'info, BookAccount>,
}

/// Run a `Keep` operation and emit its events.
fn keep<T>(
    ctx: &Context<Keep>,
    f: impl FnOnce(
        &mut eros_risk::Engine<'_, ProgramHost<'_, '_>>,
    ) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let a = &ctx.accounts;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let out = run(&a.core, None, &mut host, &[], |e, _| f(e))?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )?;
    Ok(out)
}

pub fn run_activate_pricing(ctx: Context<Keep>) -> Result<()> {
    keep(&ctx, |e| e.activate_pricing())
}
pub fn run_touch(ctx: Context<Keep>, trader: u32) -> Result<()> {
    keep(&ctx, |e| e.touch(trader))
}
pub fn run_begin_rollover(ctx: Context<Keep>) -> Result<()> {
    keep(&ctx, |e| e.begin_rollover())
}
/// `rollPage(maximum)`; returns 1 when the rollover's pages are complete.
pub fn run_roll_page(ctx: Context<Keep>, maximum: u8) -> Result<()> {
    let done = keep(&ctx, |e| e.roll_page(maximum))?;
    set_return_data(&[u8::from(done)]);
    Ok(())
}
pub fn run_finish_rollover(ctx: Context<Keep>) -> Result<()> {
    keep(&ctx, |e| e.finish_rollover())
}
/// `floorSweep(maxAccounts)`; returns the sweep status.
pub fn run_floor_sweep(ctx: Context<Keep>, max_accounts: u64) -> Result<()> {
    let s = keep(&ctx, |e| e.floor_sweep(max_accounts))?;
    set_return_data(&[s]);
    Ok(())
}
pub fn run_materialize_scheduled_halt(ctx: Context<Keep>) -> Result<()> {
    keep(&ctx, |e| e.materialize_scheduled_halt())
}
/// `prepareSnapshotChunk(maxAccounts)`; returns (cursor, count, done).
pub fn run_prepare_snapshot_chunk(ctx: Context<Keep>, max_accounts: u64) -> Result<()> {
    let p = keep(&ctx, |e| e.prepare_snapshot_chunk(max_accounts))?;
    progress(&p);
    Ok(())
}
pub fn run_finish_preparation(ctx: Context<Keep>) -> Result<()> {
    let done = keep(&ctx, |e| e.finish_preparation())?;
    set_return_data(&[u8::from(done)]);
    Ok(())
}
pub fn run_capture_invalid_price(ctx: Context<Keep>) -> Result<()> {
    let (r, captured) = keep(&ctx, |e| e.capture_invalid_price())?;
    set_return_data(&[r as u8, u8::from(captured)]);
    Ok(())
}
pub fn run_select_conversion_mode(ctx: Context<Keep>) -> Result<()> {
    keep(&ctx, |e| e.select_conversion_mode())
}
/// `withdrawTreasury()`: escrows the treasury's share for `claim` by `Global.treasury`.
pub fn run_withdraw_treasury(ctx: Context<Keep>) -> Result<()> {
    let atoms = keep(&ctx, |e| e.withdraw_treasury())?;
    set_return_data(&atoms.to_le_bytes());
    Ok(())
}

// ------------------------------------------------------------------------- roll_pages

/// `RolloverBatcher.RolloverAdvanced`.
#[event]
pub struct RolloverAdvanced {
    pub engine: Pubkey,
    pub epoch: u64,
    pub cursor: u64,
    pub count: u64,
    pub pages: u8,
    pub completed: bool,
}

/// `RolloverBatcher.rollover(engine, expectedEpoch, expectedWork, expectedCursor, maxPages)`:
/// begin (when `expected_work` is 0), up to `max_pages` pages of 32, and finish once the sweep is
/// complete, guarded by the caller's snapshot. Returns (pages, completed).
pub fn run_roll_pages(
    ctx: Context<Keep>,
    expected_epoch: u64,
    expected_work: u8,
    expected_cursor: u64,
    max_pages: u8,
) -> Result<()> {
    if max_pages == 0 || max_pages > MAX_ROLL_PAGES || expected_work > 1 {
        return err!(EngineError::InvalidBounds);
    }
    {
        let mk = ctx.accounts.core.market.load()?;
        let m: &eros_risk::Market =
            bytemuck::try_from_bytes(&mk.engine).map_err(|_| EngineError::BadAccount)?;
        let a = &m.acct;
        if a.epoch.id != expected_epoch
            || a.work() as u8 != expected_work
            || a.cursor != expected_cursor
        {
            return err!(EngineError::StaleSnapshot);
        }
    }
    const SWEEPING: u8 = eros_math::types::AccountingState::RolloverSweep as u8;
    let (pages, completed, next, count, ok) = keep(&ctx, |e| {
        if expected_work == 0 {
            e.begin_rollover()?;
        }
        let (mut next, count) = (e.m.acct.cursor, e.m.acct.sweep_count);
        if e.m.acct.work() as u8 != SWEEPING || count > 1024 || next > count {
            return Ok((0, false, next, count, false));
        }
        let mut pages = 0u8;
        while next < count && pages < max_pages {
            let wanted = next.saturating_add(32).min(count);
            let done = e.roll_page(32)?;
            next = e.m.acct.cursor;
            if next != wanted
                || e.m.acct.sweep_count != count
                || e.m.acct.work() as u8 != SWEEPING
                || done != (next == count)
            {
                return Ok((pages, false, next, count, false));
            }
            pages = pages.saturating_add(1);
        }
        let mut completed = false;
        if next == count {
            e.finish_rollover()?;
            let a = &e.m.acct;
            if a.epoch.id != expected_epoch.saturating_add(1)
                || a.work() as u8 != 0
                || a.cursor != count
            {
                return Ok((pages, false, next, count, false));
            }
            completed = true;
        }
        Ok((pages, completed, next, count, true))
    })?;
    if !ok {
        return err!(EngineError::InvalidProgress);
    }
    emit_one(
        &ctx.accounts.event_authority.to_account_info(),
        &ctx.accounts.program.to_account_info(),
        RolloverAdvanced {
            engine: ctx.accounts.core.market.key(),
            epoch: expected_epoch,
            cursor: next,
            count,
            pages,
            completed,
        },
    )?;
    set_return_data(&[pages, u8::from(completed)]);
    Ok(())
}

// ------------------------------------------------------------------------- backstop_fund

/// `BackstopPool.fund(engine, atoms)`: only `Global.backstop_allocator`.
#[event_cpi]
#[derive(Accounts)]
pub struct BackstopFund<'info> {
    #[account(mut)]
    pub allocator: Signer<'info>,
    #[account(
        seeds = [GLOBAL_SEED],
        bump = global.bump,
        constraint = global.backstop_allocator == allocator.key() @ EngineError::Unauthorized,
    )]
    pub global: Box<Account<'info, Global>>,
    #[account(
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
        constraint = market.load()?.status == STATUS_LIVE @ EngineError::DeploymentFailed,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(
        init_if_needed,
        payer = allocator,
        space = BACKSTOP_LEDGER_SPACE,
        seeds = [BACKSTOP_SEED, market.key().as_ref()],
        bump,
    )]
    pub ledger: AccountLoader<'info, BackstopLedger>,
    /// CHECK: the backstop authority PDA (no data; it only owns the backstop token account).
    #[account(seeds = [BACKSTOP_SEED], bump)]
    pub backstop: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = allocator,
        seeds = [BACKSTOP_SEED, VAULT_TOKEN_SEED],
        bump,
        token::mint = mint,
        token::authority = backstop,
        token::token_program = token_program,
    )]
    pub backstop_token: Box<Account<'info, anchor_spl::token::TokenAccount>>,
    #[account(mut, token::mint = mint, token::authority = allocator)]
    pub from: Box<Account<'info, anchor_spl::token::TokenAccount>>,
    #[account(address = global.mint @ EngineError::BadMint, mint::decimals = global.decimals)]
    pub mint: Box<Account<'info, anchor_spl::token::Mint>>,
    pub token_program: Program<'info, anchor_spl::token::Token>,
    pub system_program: Program<'info, System>,
}

/// `BackstopFunded`: `atoms` earmarked to `market`.
#[event]
pub struct BackstopFunded {
    pub market: Pubkey,
    pub atoms: u64,
    pub earmarked_atoms: u64,
}

pub fn run_backstop_fund(ctx: Context<BackstopFund>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    if atoms == 0 {
        return err!(EngineError::BadArgument);
    }
    let market = a.market.key();
    let earmarked = {
        let fresh = a.ledger.as_ref().try_borrow_data()?[..8] == [0u8; 8];
        let mut l = if fresh {
            let mut l = a.ledger.load_init()?;
            l.market = market;
            l.bump = ctx.bumps.ledger;
            l
        } else {
            a.ledger.load_mut()?
        };
        l.earmarked_atoms = l
            .earmarked_atoms
            .checked_add(atoms)
            .ok_or(EngineError::BadArgument)?;
        l.earmarked_atoms
    };
    // The exact amount arrives: SPL `transfer_checked` moves exactly `atoms` (no fee mints).
    anchor_spl::token::transfer_checked(
        CpiContext::new(
            a.token_program.key(),
            anchor_spl::token::TransferChecked {
                from: a.from.to_account_info(),
                mint: a.mint.to_account_info(),
                to: a.backstop_token.to_account_info(),
                authority: a.allocator.to_account_info(),
            },
        ),
        atoms,
        a.global.decimals,
    )?;
    emit_one(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        BackstopFunded {
            market,
            atoms,
            earmarked_atoms: earmarked,
        },
    )
}

fn progress(p: &eros_risk::bridge::JobProgress) {
    let mut out = [0u8; 17];
    out[..8].copy_from_slice(&p.cursor.to_le_bytes());
    out[8..16].copy_from_slice(&p.count.to_le_bytes());
    out[16] = u8::from(p.done);
    set_return_data(&out);
}

/// `samplePerp()`: one depth capture from the book.
pub fn run_sample_perp(ctx: Context<KeepBook>) -> Result<()> {
    let a = &ctx.accounts;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let sealed = run(&a.core, Some(a.book.as_ref()), &mut host, &[], |e, b| {
        e.sample_perp(b.ok_or(RiskError::BadState)?)
    })?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )?;
    set_return_data(&[u8::from(sealed)]);
    Ok(())
}

// ------------------------------------------------------------------------- payout chunk

/// `prepare_payout_chunk` reclassifies fees into the treasury's vault escrow (A-I01).
#[event_cpi]
#[derive(Accounts)]
pub struct PreparePayout<'info> {
    pub core: MarketCore<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    #[account(mut, seeds = [VAULT_SEED], bump = global.vault_bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, global.treasury.as_ref()],
        bump = treasury_vault.load()?.bump,
    )]
    pub treasury_vault: AccountLoader<'info, VaultAccount>,
}

pub fn run_prepare_payout_chunk(ctx: Context<PreparePayout>, max_accounts: u64) -> Result<()> {
    let a = &ctx.accounts;
    let mut tv = a.treasury_vault.load_mut()?;
    let mut cv = a.collateral_vault.load_mut()?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_vault(vault_of(&mut cv))
        .with_user(funds_of(&mut tv)?);
    let p = run(&a.core, None, &mut host, &[], |e, _| {
        e.prepare_payout_chunk(max_accounts)
    })?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &events,
    )?;
    progress(&p);
    Ok(())
}

// ------------------------------------------------------------------------- observations

/// `PriceIngress.Observation`; wide integers 32-byte little-endian.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ObservationArgs {
    pub market_id: [u8; 32],
    pub source_id: [u8; 32],
    pub sequence: u64,
    pub observed_at: u64,
    pub published_at: u64,
    pub price_wad: [u8; 32],
    pub impact_bid_wad: [u8; 32],
    pub impact_ask_wad: [u8; 32],
    pub bid_depth_lots: [u8; 32],
    pub ask_depth_lots: [u8; 32],
    pub source_rules_hash: [u8; 32],
}

impl ObservationArgs {
    pub fn to_observation(&self) -> Observation {
        let w = |b: &[u8; 32]| U256::from_le_bytes(*b);
        Observation {
            market_id: self.market_id,
            source_id: self.source_id,
            sequence: self.sequence,
            observed_at: self.observed_at,
            published_at: self.published_at,
            price_wad: w(&self.price_wad),
            impact_bid_wad: w(&self.impact_bid_wad),
            impact_ask_wad: w(&self.impact_ask_wad),
            bid_depth_lots: w(&self.bid_depth_lots),
            ask_depth_lots: w(&self.ask_depth_lots),
            source_rules_hash: self.source_rules_hash,
        }
    }
}

/// The message the index source signs (SD-08): `sha256(domain || encoding)` with
/// `domain = sha256("eros:" || "observation" || program_id || cluster_tag || version)`, the
/// cluster tag read from `Global`. The engine refuses any other digest.
pub fn observation_digest(cluster_tag: &[u8; 32], o: &Observation) -> [u8; 32] {
    let domain = crate::host::observation_domain(cluster_tag);
    eros_risk::pricing::observation_message(&crate::host::sha256, &domain, o)
}

/// The ed25519 precompile instruction just before this one verified one signature over
/// `digest`; returns its public key. Every offset must point into that instruction itself.
pub fn verified_signer(ix_sysvar: &AccountInfo, digest: &[u8; 32]) -> Result<Pubkey> {
    use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};
    let bad = || error!(EngineError::BadSignatureInstruction);
    let cur = load_current_index_checked(ix_sysvar)?;
    let prev = cur.checked_sub(1).ok_or_else(bad)?;
    let ix = load_instruction_at_checked(usize::from(prev), ix_sysvar)?;
    if ix.program_id != solana_sdk_ids::ed25519_program::ID {
        return Err(bad());
    }
    let d = &ix.data;
    if d.len() < 16 || d[0] != 1 {
        return Err(bad());
    }
    // `d.len() >= 16` was checked; every offset read is below 16.
    let at = |i: usize| {
        let lo = d.get(i.saturating_add(2)).copied().unwrap_or(0);
        let hi = d.get(i.saturating_add(3)).copied().unwrap_or(0);
        usize::from(u16::from_le_bytes([lo, hi]))
    };
    let (sig, sig_ix, pk, pk_ix, msg, msg_len, msg_ix) =
        (at(0), at(2), at(4), at(6), at(8), at(10), at(12));
    let this = usize::from(u16::MAX);
    if sig_ix != this || pk_ix != this || msg_ix != this || msg_len != 32 {
        return Err(bad());
    }
    let get = |off: usize, n: usize| d.get(off..off.checked_add(n)?);
    get(sig, 64).ok_or_else(bad)?;
    let key = get(pk, 32).ok_or_else(bad)?;
    if get(msg, 32).ok_or_else(bad)? != digest {
        return Err(bad());
    }
    Pubkey::try_from(key).map_err(|_| bad())
}

#[event_cpi]
#[derive(Accounts)]
pub struct SubmitObservation<'info> {
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    pub core: MarketCore<'info>,
    /// CHECK: the instructions sysvar (address-checked).
    #[account(address = solana_sdk_ids::sysvar::instructions::ID @ EngineError::BadAccount)]
    pub instructions: UncheckedAccount<'info>,
}

/// `submitObservation(o, signature)`: the signature is the ed25519 instruction before this one.
pub fn run_submit_observation(ctx: Context<SubmitObservation>, obs: ObservationArgs) -> Result<()> {
    let a = &ctx.accounts;
    let o = obs.to_observation();
    let digest = observation_digest(&a.global.cluster_tag, &o);
    let signer = verified_signer(&a.instructions.to_account_info(), &digest)?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    run(&a.core, None, &mut host, &[], |e, _| {
        e.submit_observation(&o, &signer.to_bytes(), digest)
    })?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )
}

// ------------------------------------------------------------------------- oracle-only

/// The resolution authority (the eros-oracle `resolution_signer` PDA, signing by CPI).
#[event_cpi]
#[derive(Accounts)]
pub struct Resolve<'info> {
    pub resolution_authority: Signer<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump, has_one = resolution_authority @ EngineError::Unauthorized)]
    pub global: Box<Account<'info, Global>>,
    pub core: MarketCore<'info>,
}

fn resolve<T>(
    ctx: &Context<Resolve>,
    f: impl FnOnce(
        &mut eros_risk::Engine<'_, ProgramHost<'_, '_>>,
        &[u8; 32],
    ) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let a = &ctx.accounts;
    let caller = a.resolution_authority.key().to_bytes();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let out = run(&a.core, None, &mut host, &[], |e, _| f(e, &caller))?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )?;
    Ok(out)
}

pub fn run_halt(ctx: Context<Resolve>) -> Result<()> {
    resolve(&ctx, |e, c| e.halt(c))
}
/// `settle(y)`; returns 1 when the outcome was newly accepted.
pub fn run_settle(ctx: Context<Resolve>, outcome: u8) -> Result<()> {
    let fresh = resolve(&ctx, |e, c| e.settle(c, outcome))?;
    set_return_data(&[u8::from(fresh)]);
    Ok(())
}
pub fn run_settle_invalid(ctx: Context<Resolve>) -> Result<()> {
    let fresh = resolve(&ctx, |e, c| e.settle_invalid(c))?;
    set_return_data(&[u8::from(fresh)]);
    Ok(())
}

// ------------------------------------------------------------------------- monitor

/// The listing's monitor or governance; the engine checks which (`_onlyMonitor`).
#[event_cpi]
#[derive(Accounts)]
pub struct Monitor<'info> {
    pub caller: Signer<'info>,
    pub core: MarketCore<'info>,
}

fn monitor<T>(
    ctx: &Context<Monitor>,
    f: impl FnOnce(
        &mut eros_risk::Engine<'_, ProgramHost<'_, '_>>,
        &[u8; 32],
    ) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let a = &ctx.accounts;
    let caller = a.caller.key().to_bytes();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let out = run(&a.core, None, &mut host, &[], |e, _| f(e, &caller))?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )?;
    Ok(out)
}

pub fn run_request_reduce_only(ctx: Context<Monitor>, reason: [u8; 32]) -> Result<()> {
    monitor(&ctx, |e, c| e.request_reduce_only(c, reason))
}
pub fn run_clear_reduce_only(ctx: Context<Monitor>, reason: [u8; 32]) -> Result<()> {
    monitor(&ctx, |e, c| e.clear_reduce_only(c, reason))
}
pub fn run_raise_hazards(ctx: Context<Monitor>, h0: [u8; 32], h1: [u8; 32]) -> Result<()> {
    let (h0, h1) = (U256::from_le_bytes(h0), U256::from_le_bytes(h1));
    monitor(&ctx, |e, c| e.raise_hazards(c, h0, h1))
}

// ------------------------------------------------------------------------- risk profile staging

/// Bytes of the staged-profile buffer before the `ParamsS` (8-aligned after the discriminator).
pub const PARAMS_HEADER: usize = 8 + 40;
pub const PARAMS_BYTES: usize = core::mem::size_of::<ParamsS>();
pub const PARAMS_SPACE: usize = PARAMS_HEADER + PARAMS_BYTES;

/// A governance-written `RiskParams` buffer, PDA `["params", market]` (SD-22: a profile does
/// not fit one transaction).
#[account(zero_copy)]
#[repr(C)]
pub struct ParamsBuffer {
    pub market: Pubkey,
    pub written: u32,
    pub bump: u8,
    pub _pad: [u8; 3],
}

#[derive(Accounts)]
pub struct WriteParams<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(
        init_if_needed,
        payer = governance,
        space = PARAMS_SPACE,
        seeds = [PARAMS_SEED, market.key().as_ref()],
        bump,
    )]
    pub params: AccountLoader<'info, ParamsBuffer>,
    pub system_program: Program<'info, System>,
}

pub const PARAMS_SEED: &[u8] = b"params";

/// Write `bytes` at `offset` of the staged profile (governance only).
pub fn run_write_params(ctx: Context<WriteParams>, offset: u32, bytes: Vec<u8>) -> Result<()> {
    let a = &ctx.accounts;
    {
        let mk = a.market.load()?;
        let m: &eros_risk::Market =
            bytemuck::try_from_bytes(&mk.engine).map_err(|_| EngineError::BadAccount)?;
        let gov = m.cfg.listing.governance;
        if gov != a.governance.key().to_bytes() {
            return Err(crate::views::risk(RiskError::RiskUnauthorized));
        }
    }
    let fresh = a.params.as_ref().try_borrow_data()?[..8] == [0u8; 8];
    if fresh {
        let mut p = a.params.load_init()?;
        p.market = a.market.key();
        p.bump = ctx.bumps.params;
    }
    let off = usize::try_from(offset).map_err(|_| EngineError::BadArgument)?;
    let end = off
        .checked_add(bytes.len())
        .ok_or(EngineError::BadArgument)?;
    if end > PARAMS_BYTES {
        return err!(EngineError::BadArgument);
    }
    let mut d = a.params.as_ref().try_borrow_mut_data()?;
    let (from, to) = (
        off.saturating_add(PARAMS_HEADER),
        end.saturating_add(PARAMS_HEADER),
    );
    d.get_mut(from..to)
        .ok_or(EngineError::BadArgument)?
        .copy_from_slice(&bytes);
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct StageRiskParams<'info> {
    pub governance: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(seeds = [PARAMS_SEED, core.market.key().as_ref()], bump = params.load()?.bump)]
    pub params: AccountLoader<'info, ParamsBuffer>,
}

/// `stageRiskParams(params)` from the buffer (the engine checks governance and the profile).
pub fn run_stage_risk_params(ctx: Context<StageRiskParams>) -> Result<()> {
    let a = &ctx.accounts;
    let gov = a.governance.key().to_bytes();
    let d = a.params.as_ref().try_borrow_data()?;
    let p: &ParamsS = bytemuck::try_from_bytes(&d[PARAMS_HEADER..PARAMS_HEADER + PARAMS_BYTES])
        .map_err(|_| EngineError::BadAccount)?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    run(&a.core, None, &mut host, &[], |e, _| {
        e.stage_risk_params(&gov, p)
    })?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )
}

// ------------------------------------------------------------------------- claims

/// `CollateralVault.claim(engine, owner)` / `claimTrader(owner)`: anyone delivers; the tokens go
/// to a token account of `owner`.
#[event_cpi]
#[derive(Accounts)]
pub struct Claim<'info> {
    /// CHECK: the entitlement owner; only used as the recipient's authority and ledger key.
    pub owner: UncheckedAccount<'info>,
    pub core: MarketCore<'info>,
    pub custody: Custody<'info>,
    #[account(mut, token::mint = custody.global.mint, token::authority = owner)]
    pub owner_token: Box<Account<'info, TokenAccount>>,
}

/// `CollateralVault.claim(engine, owner)` (`trader = false`: `Unauthorized` while claims are
/// closed) or `ClaimEscrow.claimTrader(owner)` (`trader = true`: `BadState`).
pub fn run_claim(ctx: Context<Claim>, trader: bool) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let mut cv = a.custody.collateral_vault.load_mut()?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_vault(vault_of(&mut cv));
    let atoms = run(&a.core, None, &mut host, &[], |e, _| {
        if trader {
            e.claim_trader(&owner.to_bytes())
        } else {
            e.custody_claim(&owner.to_bytes())
        }
    })?;
    let (events, sends) = (
        core::mem::take(&mut host.events),
        core::mem::take(&mut host.sends),
    );
    drop(host);
    drop(cv);
    // Effects after the state update: the single payout to the owner.
    for (to, n) in sends {
        if to != owner.to_bytes() {
            return err!(EngineError::BadAccount);
        }
        a.custody
            .send(&a.owner_token.to_account_info(), amount(n)?)?;
    }
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &events,
    )?;
    set_return_data(&atoms.to_le_bytes());
    Ok(())
}

// ------------------------------------------------------------------------- reserve holders

#[event_cpi]
#[derive(Accounts)]
pub struct ReserveHolder<'info> {
    pub owner: Signer<'info>,
    pub core: MarketCore<'info>,
}

/// `ReserveVault.notice()`.
pub fn run_reserve_notice(ctx: Context<ReserveHolder>) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key().to_bytes();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    run(&a.core, None, &mut host, &[], |e, _| e.rv_notice(&owner))?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )
}

/// `redeemReserve(owner)`: anyone may call it (EVM has no caller check); the escrow is always
/// the owner's. `owner` is only a key: the engine finds its holder row in this market's
/// address-checked `ReserveVault` and refuses an owner that holds no shares.
#[event_cpi]
#[derive(Accounts)]
pub struct RedeemReserve<'info> {
    /// CHECK: the holder whose escrow this is; matched against the `ReserveVault` holder rows.
    pub owner: UncheckedAccount<'info>,
    pub core: MarketCore<'info>,
}

pub fn run_redeem_reserve(ctx: Context<RedeemReserve>) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key().to_bytes();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let atoms = run(&a.core, None, &mut host, &[], |e, _| {
        e.redeem_reserve(&owner)
    })?;
    emit(
        &a.core,
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        &host,
    )?;
    set_return_data(&atoms.to_le_bytes());
    Ok(())
}

// ------------------------------------------------------------------------- keeper fees

#[event_cpi]
#[derive(Accounts)]
pub struct WithdrawKeeper<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    #[account(mut, seeds = [VAULT_SEED], bump = global.vault_bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    /// The keeper's vault account, opened here if the keeper never deposited (a keeper needs
    /// no collateral to earn fees).
    #[account(
        init_if_needed,
        payer = keeper,
        space = VAULT_ACCOUNT_SPACE,
        seeds = [VAULT_ACCOUNT_SEED, keeper.key().as_ref()],
        bump,
    )]
    pub keeper_vault: AccountLoader<'info, VaultAccount>,
    #[account(
        mut,
        seeds = [KEEPER_SEED, core.market.key().as_ref(), keeper.key().as_ref()],
        bump = keeper_ledger.load()?.bump,
    )]
    pub keeper_ledger: AccountLoader<'info, KeeperLedger>,
    pub system_program: Program<'info, System>,
}

/// `withdrawKeeper()`: the keeper's whole atoms to their free balance.
pub fn run_withdraw_keeper(ctx: Context<WithdrawKeeper>) -> Result<()> {
    let a = &ctx.accounts;
    let keeper = a.keeper.key();
    let market = a.core.market.key();
    let mut ledger = open_keeper_ledger(&a.keeper_ledger, &market, &keeper, 0)?;
    let mut kv =
        super::vault::open_vault_account(&a.keeper_vault, &keeper, ctx.bumps.keeper_vault)?;
    let mut cv = a.collateral_vault.load_mut()?;
    let q: &mut eros_risk::pod::U256s = bytemuck::cast_mut(&mut ledger.keeper_q);
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_vault(vault_of(&mut cv))
        .with_user(funds_of(&mut kv)?)
        .with_keeper(keeper.to_bytes(), q);
    let atoms = run(&a.core, None, &mut host, &[], |e, _| {
        e.withdraw_keeper(&keeper.to_bytes())
    })?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        market,
        &events,
    )?;
    set_return_data(&atoms.to_le_bytes());
    Ok(())
}

// ------------------------------------------------------------------------- views

/// Read-only results through `set_return_data` (simulate the transaction to read them).
pub fn run_view_status(ctx: Context<Keep>) -> Result<()> {
    let a = &ctx.accounts;
    check_program(&a.program.to_account_info())?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let out = run(&a.core, None, &mut host, &[], |e, _| {
        Ok([e.phase() as u8, e.claims_status() as u8])
    })?;
    set_return_data(&out);
    Ok(())
}

/// `claimAtoms(engine, owner)`.
pub fn run_view_claim_atoms(ctx: Context<Keep>, owner: Pubkey) -> Result<()> {
    let a = &ctx.accounts;
    check_program(&a.program.to_account_info())?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let atoms = run(&a.core, None, &mut host, &[], |e, _| {
        e.claim_atoms(&owner.to_bytes())
    })?;
    set_return_data(&atoms.to_le_bytes());
    Ok(())
}
