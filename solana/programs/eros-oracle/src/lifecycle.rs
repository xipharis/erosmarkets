//! `ResolutionOracle` lifecycle before any proposal (CP07 piece 2b): the early check, the
//! scheduled halt, the Layer 1 request, escalation to Layer 2 and the open deadline. Keeper steps
//! never fail on a state or time they do not act in: they return false (return data `[0]`), as
//! the EVM functions do. The resolution signer halts the listed perp engine or spot anchor by
//! CPI. Both supply the same halt snapshot interface.

use crate::listing::*;
use crate::state::*;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::{get_return_data, set_return_data};

/// `RState`.
pub const S_NONE: u8 = 0;
pub const S_EARLY_CHECK: u8 = 1;
pub const S_EARLY_REVIEW: u8 = 2;
pub const S_L1_PENDING: u8 = 3;
pub const S_L2_PENDING: u8 = 4;
pub const S_REVIEW: u8 = 5;
pub const S_OPEN: u8 = 6;

#[event]
pub struct StateChanged {
    pub market_id: [u8; 32],
    pub from: u8,
    pub to: u8,
}

#[event]
pub struct EarlyCheckRequested {
    pub market_id: [u8; 32],
    pub at: u64,
}

/// `reason`: 0 panel not known, 1 TTL.
#[event]
pub struct EarlyCheckCleared {
    pub market_id: [u8; 32],
    pub reason: u8,
}

#[event]
pub struct HaltRecorded {
    pub market_id: [u8; 32],
    pub economic_halt_at: u64,
    pub oi_halt_lots: u64,
    pub void_deadline: u64,
    pub trust_set_id: u32,
    pub early: bool,
}

#[event]
pub struct ResolutionRequested {
    pub market_id: [u8; 32],
    pub requested_at: u64,
    pub request_count: u32,
}

pub fn now() -> Result<u64> {
    u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| error!(OracleError::BadArgument))
}

fn is_pre_halt(s: u8) -> bool {
    s == S_NONE || s == S_EARLY_CHECK || s == S_EARLY_REVIEW
}

fn returned(b: bool) {
    set_return_data(&[u8::from(b)]);
}

/// Perp callers supply the engine accounts. Spot callers supply the anchor and its program,
/// with the read-only oracle program ID in each unused position (Anchor's optional sentinel).
#[derive(Accounts)]
pub struct EngineMarket<'info> {
    /// CHECK: the engine checks its Global; a spot listing requires the oracle program ID.
    pub global: UncheckedAccount<'info>,
    /// CHECK: bound to the oracle core; the target program checks its market's PDA and contents.
    #[account(mut)]
    pub market: UncheckedAccount<'info>,
    /// CHECK: checked by the perp engine against its market; absent for spot.
    #[account(mut)]
    pub traders: Option<UncheckedAccount<'info>>,
    /// CHECK: checked by the perp engine against its market; absent for spot.
    #[account(mut)]
    pub observations: Option<UncheckedAccount<'info>>,
    /// CHECK: checked by the perp engine against its market; absent for spot.
    #[account(mut)]
    pub reserve: Option<UncheckedAccount<'info>>,
    /// CHECK: the engine checks its event authority; spot requires the oracle program ID.
    pub event_authority: UncheckedAccount<'info>,
    /// CHECK: must match the program recorded when the oracle listed this market.
    pub program: UncheckedAccount<'info>,
}

impl<'info> EngineMarket<'info> {
    pub fn check(&self, core: &MarketCore) -> Result<()> {
        if self.market.key() != core.engine || self.program.key() != core.engine_program {
            return err!(OracleError::BadArgument);
        }
        if self.program.key() == eros_native::ID {
            require!(
                self.traders.is_none()
                    && self.observations.is_none()
                    && self.reserve.is_none()
                    && self.global.key() == crate::ID
                    && self.event_authority.key() == crate::ID
                    && !self.global.is_writable
                    && self.program.executable
                    && self.market.owner == &eros_native::ID
                    && self
                        .market
                        .try_borrow_data()?
                        .starts_with(eros_native::SpotAnchor::DISCRIMINATOR),
                OracleError::BadArgument
            );
        } else {
            require!(
                self.traders.is_some() && self.observations.is_some() && self.reserve.is_some(),
                OracleError::BadArgument
            );
        }
        Ok(())
    }

    fn core(&self) -> Result<eros_engine::cpi::accounts::MarketCore<'info>> {
        Ok(eros_engine::cpi::accounts::MarketCore {
            market: self.market.to_account_info(),
            traders: self
                .traders
                .as_ref()
                .ok_or(OracleError::BadArgument)?
                .to_account_info(),
            observations: self
                .observations
                .as_ref()
                .ok_or(OracleError::BadArgument)?
                .to_account_info(),
            reserve: self
                .reserve
                .as_ref()
                .ok_or(OracleError::BadArgument)?
                .to_account_info(),
        })
    }

    fn read_core(&self) -> Result<eros_engine::cpi::accounts::ReadCore<'info>> {
        let core = self.core()?;
        Ok(eros_engine::cpi::accounts::ReadCore {
            market: core.market,
            traders: core.traders,
            observations: core.observations,
            reserve: core.reserve,
        })
    }

    fn perp_resolve(
        &self,
        signer: &AccountInfo<'info>,
    ) -> Result<eros_engine::cpi::accounts::Resolve<'info>> {
        Ok(eros_engine::cpi::accounts::Resolve {
            resolution_authority: signer.clone(),
            global: self.global.to_account_info(),
            core: self.core()?,
            event_authority: self.event_authority.to_account_info(),
            program: self.program.to_account_info(),
        })
    }

    fn spot_resolve(
        &self,
        signer: &AccountInfo<'info>,
    ) -> eros_native::cpi::accounts::ResolveAnchor<'info> {
        eros_native::cpi::accounts::ResolveAnchor {
            resolution_authority: signer.clone(),
            anchor: self.market.to_account_info(),
        }
    }

    /// The native halt returns its snapshot directly. The perp snapshot comes from its view.
    fn halt(&self, signer: &AccountInfo<'info>, bump: u8) -> Result<(bool, u64, u64)> {
        let seeds: &[&[&[u8]]] = &[&[RESOLUTION_SIGNER_SEED, &[bump]]];
        if self.program.key() == eros_native::ID {
            eros_native::cpi::halt(CpiContext::new_with_signer(
                self.program.key(),
                self.spot_resolve(signer),
                seeds,
            ))?;
        } else {
            eros_engine::cpi::halt(CpiContext::new_with_signer(
                self.program.key(),
                self.perp_resolve(signer)?,
                seeds,
            ))?;
            eros_engine::cpi::view_halt_snapshot(CpiContext::new(
                self.program.key(),
                eros_engine::cpi::accounts::Read {
                    core: self.read_core()?,
                },
            ))?;
        }
        let (from, data) = get_return_data().ok_or(OracleError::EngineCallFailed)?;
        if from != self.program.key() {
            return err!(OracleError::EngineCallFailed);
        }
        let h = eros_engine::instructions::view::HaltView::try_from_slice(&data)
            .map_err(|_| OracleError::EngineCallFailed)?;
        let oi = u128::from_le_bytes(
            h.oi_halt_lots[..16]
                .try_into()
                .map_err(|_| OracleError::EngineCallFailed)?,
        );
        if h.oi_halt_lots[16..] != [0; 16] {
            return err!(OracleError::EngineCallFailed);
        }
        let oi = u64::try_from(oi).map_err(|_| OracleError::EngineCallFailed)?;
        Ok((h.halted, h.economic_halt_at, oi))
    }

    /// The oracle encodes YES/NO/INVALID as 1/2/3. Both resolution programs accept binary
    /// Y = 1/0 or a separate settle_invalid instruction.
    pub fn settle(&self, signer: &AccountInfo<'info>, bump: u8, outcome: u8) -> Result<()> {
        let y = match outcome {
            1 => Some(1),
            2 => Some(0),
            3 => None,
            _ => return err!(OracleError::BadArgument),
        };
        let seeds: &[&[&[u8]]] = &[&[RESOLUTION_SIGNER_SEED, &[bump]]];
        if self.program.key() == eros_native::ID {
            let cpi =
                CpiContext::new_with_signer(self.program.key(), self.spot_resolve(signer), seeds);
            match y {
                Some(y) => eros_native::cpi::settle(cpi, y)?,
                None => eros_native::cpi::settle_invalid(cpi)?,
            };
        } else {
            let cpi =
                CpiContext::new_with_signer(self.program.key(), self.perp_resolve(signer)?, seeds);
            match y {
                Some(y) => eros_engine::cpi::settle(cpi, y)?,
                None => eros_engine::cpi::settle_invalid(cpi)?,
            }
        }
        Ok(())
    }

    /// `IEngineMonitorView.marketRiskView().monitorRestricted`.
    fn monitor_restricted(&self) -> Result<bool> {
        if self.program.key() == eros_native::ID {
            return Ok(false);
        }
        eros_engine::cpi::view_market_risk(CpiContext::new(
            self.program.key(),
            eros_engine::cpi::accounts::Read {
                core: self.read_core()?,
            },
        ))?;
        let (from, data) = get_return_data().ok_or(OracleError::EngineCallFailed)?;
        if from != self.program.key() {
            return err!(OracleError::EngineCallFailed);
        }
        let v = eros_engine::generated::MarketRiskView::try_from_slice(&data)
            .map_err(|_| OracleError::EngineCallFailed)?;
        Ok(v.monitor_restricted)
    }
}

/// A market's records: the oracle's core and resolution.
#[event_cpi]
#[derive(Accounts)]
pub struct Progress<'info> {
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
}

/// A step that may halt the market: the records, the registry's state and the engine.
#[event_cpi]
#[derive(Accounts)]
pub struct HaltStep<'info> {
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    /// The globals version the market reads: the one pinned at its halt, else the current one
    /// (`_globals`); checked in the handler.
    pub globals: Box<Account<'info, GlobalsAccount>>,
    /// CHECK: the engine's resolution authority, a PDA of this program that signs the engine CPI.
    #[account(seeds = [RESOLUTION_SIGNER_SEED], bump)]
    pub resolution_signer: UncheckedAccount<'info>,
    pub engine: EngineMarket<'info>,
}

/// `_recordHalt`: the engine halts by CPI; the market copies its economic halt time and OI, sets
/// the void deadline once, and pins the active trust set and the current globals version.
pub fn record_halt<'info>(
    config: &OracleConfig,
    core: &MarketCore,
    r: &mut Resolution,
    engine: &EngineMarket<'info>,
    signer: &AccountInfo<'info>,
    bump: u8,
) -> Result<HaltRecorded> {
    let set_id = config.active_trust_set_id;
    if set_id == 0 {
        return err!(OracleError::NoActiveTrustSet);
    }
    let (halted, at, oi) = engine.halt(signer, bump)?;
    if !halted {
        return err!(OracleError::EngineCallFailed);
    }
    r.halted_at = at;
    r.oi_halt_lots = oi;
    r.void_deadline = at
        .max(core.tau)
        .checked_add(u64::from(core.void_secs))
        .ok_or(OracleError::BadArgument)?;
    r.trust_set_id = set_id;
    r.globals_version = config.globals_version;
    Ok(HaltRecorded {
        market_id: r.market_id,
        economic_halt_at: at,
        oi_halt_lots: oi,
        void_deadline: r.void_deadline,
        trust_set_id: set_id,
        early: at < core.tau,
    })
}

/// `_recordHalt` then `_haltToPending`: L1Pending (feed) or L2Pending (no feed, `l2StartedAt =
/// haltedAt`).
fn halt_to_pending(ctx: &mut Context<HaltStep>) -> Result<()> {
    let a = &mut ctx.accounts;
    let h = record_halt(
        &a.config,
        &a.core,
        &mut a.resolution,
        &a.engine,
        &a.resolution_signer.to_account_info(),
        ctx.bumps.resolution_signer,
    )?;
    emit_cpi!(h);
    let has_feed = ctx.accounts.core.has_feed;
    let r = &mut ctx.accounts.resolution;
    let to = if has_feed {
        S_L1_PENDING
    } else {
        r.l2_started_at = r.halted_at;
        S_L2_PENDING
    };
    let (id, from) = (r.market_id, r.state);
    r.state = to;
    emit_cpi!(StateChanged {
        market_id: id,
        from,
        to
    });
    Ok(())
}

/// `haltScheduled(id)`: at or after T, from None, EarlyCheck or EarlyReview.
pub fn run_halt_scheduled(mut ctx: Context<HaltStep>) -> Result<()> {
    ctx.accounts.engine.check(&ctx.accounts.core)?;
    if now()? < ctx.accounts.core.tau || !is_pre_halt(ctx.accounts.resolution.state) {
        returned(false);
        return Ok(());
    }
    halt_to_pending(&mut ctx)?;
    returned(true);
    Ok(())
}

/// `requestResolution(id)`: a feed market from `T + bufferSecs`, halting it first if needed; the
/// CRE log trigger at most once per `minRequestIntervalSecs` (the pinned globals version).
pub fn run_request_resolution(mut ctx: Context<HaltStep>) -> Result<()> {
    ctx.accounts.engine.check(&ctx.accounts.core)?;
    let c = &ctx.accounts.core;
    if !c.has_feed {
        return err!(OracleError::NoFeed);
    }
    let t = now()?;
    if t < c
        .tau
        .checked_add(u64::from(c.buffer_secs))
        .ok_or(OracleError::BadArgument)?
    {
        return err!(OracleError::TooEarly);
    }
    if is_pre_halt(ctx.accounts.resolution.state) {
        halt_to_pending(&mut ctx)?;
    }
    if ctx.accounts.resolution.state != S_L1_PENDING {
        returned(false);
        return Ok(());
    }
    // `_globals(r)`: the version pinned at the halt (set above or earlier).
    let want = ctx.accounts.resolution.globals_version;
    let (want_key, _) =
        Pubkey::find_program_address(&[GLOBALS_SEED, &want.to_le_bytes()], &crate::ID);
    if ctx.accounts.globals.key() != want_key {
        return err!(OracleError::BadArgument);
    }
    let interval = u64::from(ctx.accounts.globals.globals.min_request_interval_secs);
    let r = &mut ctx.accounts.resolution;
    if r.last_request_at != 0
        && t < r
            .last_request_at
            .checked_add(interval)
            .ok_or(OracleError::BadArgument)?
    {
        returned(false);
        return Ok(());
    }
    r.last_request_at = t;
    r.request_count = r
        .request_count
        .checked_add(1)
        .ok_or(OracleError::BadArgument)?;
    let (id, count) = (r.market_id, r.request_count);
    emit_cpi!(ResolutionRequested {
        market_id: id,
        requested_at: t,
        request_count: count
    });
    returned(true);
    Ok(())
}

/// `escalateToL2(id)`: L1Pending → L2Pending once `T + l1TimeoutSecs` has passed.
pub fn run_escalate_to_l2(ctx: Context<Progress>) -> Result<()> {
    let t = now()?;
    let due = ctx
        .accounts
        .core
        .tau
        .checked_add(u64::from(ctx.accounts.core.l1_timeout_secs))
        .ok_or(OracleError::BadArgument)?;
    let r = &mut ctx.accounts.resolution;
    if r.state != S_L1_PENDING || t < due {
        returned(false);
        return Ok(());
    }
    r.l2_started_at = t;
    let (id, from) = (r.market_id, r.state);
    r.state = S_L2_PENDING;
    emit_cpi!(StateChanged {
        market_id: id,
        from,
        to: S_L2_PENDING
    });
    returned(true);
    Ok(())
}

/// `openAfterDeadline(id)`: L2Pending or Review → Open at `retryOpensAt` when set, else at
/// `l2StartedAt + l2DeadlineSecs`; never before T (ORC-15).
pub fn run_open_after_deadline(ctx: Context<Progress>) -> Result<()> {
    let t = now()?;
    let (tau, l2) = (ctx.accounts.core.tau, ctx.accounts.core.l2_deadline_secs);
    let r = &mut ctx.accounts.resolution;
    if (r.state != S_L2_PENDING && r.state != S_REVIEW) || t < tau {
        returned(false);
        return Ok(());
    }
    let opens_at = if r.retry_opens_at != 0 {
        r.retry_opens_at
    } else {
        r.l2_started_at
            .checked_add(u64::from(l2))
            .ok_or(OracleError::BadArgument)?
    };
    if t < opens_at {
        returned(false);
        return Ok(());
    }
    let (id, from) = (r.market_id, r.state);
    r.state = S_OPEN;
    emit_cpi!(StateChanged {
        market_id: id,
        from,
        to: S_OPEN
    });
    returned(true);
    Ok(())
}

/// The market's monitor and the engine (for its reduce-only view).
#[event_cpi]
#[derive(Accounts)]
pub struct EarlyCheck<'info> {
    pub monitor: Signer<'info>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump, has_one = monitor @ OracleError::Unauthorized)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    pub engine: EngineMarket<'info>,
}

/// `requestEarlyCheck(id)`: the monitor, before T, once the engine is reduce-only: None →
/// EarlyCheck.
pub fn run_request_early_check(ctx: Context<EarlyCheck>) -> Result<()> {
    ctx.accounts.engine.check(&ctx.accounts.core)?;
    let t = now()?;
    let state = ctx.accounts.resolution.state;
    if state != S_NONE || t >= ctx.accounts.core.tau {
        msg!("WrongState({})", state);
        return err!(OracleError::WrongState);
    }
    if !ctx.accounts.engine.monitor_restricted()? {
        return err!(OracleError::EngineCallFailed);
    }
    let r = &mut ctx.accounts.resolution;
    r.early_started_at = t;
    r.state = S_EARLY_CHECK;
    let id = r.market_id;
    emit_cpi!(StateChanged {
        market_id: id,
        from: S_NONE,
        to: S_EARLY_CHECK
    });
    emit_cpi!(EarlyCheckRequested {
        market_id: id,
        at: t
    });
    Ok(())
}

/// `expireEarly(id)`: EarlyCheck or EarlyReview → None once the early TTL has run out.
pub fn run_expire_early(ctx: Context<Progress>) -> Result<()> {
    let t = now()?;
    let ttl = u64::from(ctx.accounts.core.early_ttl_secs);
    let r = &mut ctx.accounts.resolution;
    if r.state != S_EARLY_CHECK && r.state != S_EARLY_REVIEW {
        returned(false);
        return Ok(());
    }
    if t < r
        .early_started_at
        .checked_add(ttl)
        .ok_or(OracleError::BadArgument)?
    {
        returned(false);
        return Ok(());
    }
    // `_clearEarly(id, r, 1)`.
    r.early_started_at = 0;
    let (id, from) = (r.market_id, r.state);
    r.state = S_NONE;
    emit_cpi!(StateChanged {
        market_id: id,
        from,
        to: S_NONE
    });
    emit_cpi!(EarlyCheckCleared {
        market_id: id,
        reason: 1
    });
    returned(true);
    Ok(())
}
