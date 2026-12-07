//! Computed views (MAPPING.md: `view_*`). Each runs the engine's own view over the market's
//! accounts and returns its result through Anchor's return data (simulate the transaction to
//! read it); nothing is written and no event is emitted. Plain stored fields are account reads
//! decoded by the generated clients (CP09) and need no instruction.

use crate::generated as g;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::{book_parts, finish, obs_of, reserve_of, rows_of};
use anchor_lang::prelude::*;
use eros_math::types::Side;
use eros_math::U256;
use eros_risk::state::{BASIS, INDEX, PERP};
use eros_risk::{Engine, RiskError};

/// The same identity and ownership checks as MarketCore, without writable privileges.
#[derive(Accounts)]
pub struct ReadCore<'info> {
    #[account(
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
        constraint = market.load()?.status == STATUS_LIVE @ g::EngineError::DeploymentFailed,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(address = market.load()?.traders @ g::EngineError::BadAccount)]
    pub traders: AccountLoader<'info, TraderTable>,
    #[account(address = market.load()?.observations @ g::EngineError::BadAccount)]
    pub observations: AccountLoader<'info, ObservationStore>,
    #[account(address = market.load()?.reserve @ g::EngineError::BadAccount)]
    pub reserve: AccountLoader<'info, ReserveVault>,
}

#[derive(Accounts)]
pub struct Read<'info> {
    pub core: ReadCore<'info>,
}

#[derive(Accounts)]
pub struct ReadBook<'info> {
    pub core: ReadCore<'info>,
    #[account(address = core.market.load()?.book @ g::EngineError::BadAccount)]
    pub book: AccountLoader<'info, BookAccount>,
}

/// The engine shares its storage layout with mutations, but only an immutable engine reference
/// reaches a view. Solana receives read-only accounts and rejects any changed account bytes.
fn read_core<T>(
    core: &ReadCore,
    f: impl FnOnce(&Engine<'_, ProgramHost<'_, '_>>) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let mut md = core.market.as_ref().try_borrow_mut_data()?;
    let mut td = core.traders.as_ref().try_borrow_mut_data()?;
    let mut od = core.observations.as_ref().try_borrow_mut_data()?;
    let mut rd = core.reserve.as_ref().try_borrow_mut_data()?;
    let m = bytemuck::try_from_bytes_mut(&mut md[ENGINE_OFFSET..])
        .map_err(|_| g::EngineError::BadAccount)?;
    let mut host = ProgramHost::new()?;
    let out = f(&Engine::new_view(
        m,
        rows_of(&mut td)?,
        reserve_of(&mut rd)?,
        obs_of(&mut od)?,
        &mut host,
    ));
    finish(&host, out)
}

fn read<T>(
    ctx: &Context<Read>,
    f: impl FnOnce(&Engine<'_, ProgramHost<'_, '_>>) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    read_core(&ctx.accounts.core, f)
}

/// (`phase`, `claimsStatus`).
pub fn status(ctx: Context<Read>) -> Result<[u8; 2]> {
    read(&ctx, |e| Ok([e.phase() as u8, e.claims_status() as u8]))
}

/// `claimAtoms(engine, owner)`.
pub fn claim_atoms(ctx: Context<Read>, owner: Pubkey) -> Result<[u8; 32]> {
    read(&ctx, |e| e.claim_atoms(&owner.to_bytes())).map(|v| v.to_le_bytes())
}

/// `IMarketConfig.ProfileVersion`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ProfileVersion {
    pub version: u64,
    pub profile_hash: [u8; 32],
    pub effective_at: u64,
}

/// `IResolutionIngress.HaltView`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct HaltView {
    pub halted: bool,
    pub economic_halt_at: u64,
    pub halt_recorded_at: u64,
    pub frozen_account_count: u64,
    pub frozen_book_epoch: u64,
    pub oi_halt_lots: [u8; 32],
    pub funding_index_at_halt: [u8; 32],
    pub accounting_epoch_at_halt: u64,
    pub accrual_cutoff: u64,
    pub premium_tariff_hash: [u8; 32],
    pub snapshot_id: [u8; 32],
}

/// `floorProgress()`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct FloorProgress {
    pub status: u8,
    pub cursor: u64,
    pub count: u64,
    pub generation: u64,
    pub takeovers: u64,
}

/// `freshness()`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Freshness {
    pub fresh_through: u64,
    pub epoch_fresh_stop: u64,
    pub movement_restricted: bool,
}

/// `invalidWindow()`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct InvalidWindow {
    pub start: u64,
    pub end: u64,
    pub have_start: bool,
    pub have_end: bool,
}

/// `liquidationBlockBudget()` (SD-01: per slot).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct SlotBudget {
    pub cap: u64,
    pub remaining: u64,
}

/// A pair of 32-byte little-endian values: `coverageSlacks()` (s0, s1, signed) or
/// `leverageCaps()` (long, short, unsigned).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    pub first: [u8; 32],
    pub second: [u8; 32],
}

/// `previewRelease(trader, atoms)`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ReleasePreview {
    pub ok: bool,
    pub reason: u8,
}

/// SD-46: the release-search steps one `view_usable_release` call may run. Each step is one release decision; the
/// leveraged worst case is the `view_usable_release (leveraged, max steps)` entry of `snapshots/engine-cu.json`, kept
/// under the 1,260,000 CU the read adapters simulate views with.
pub const MAX_RELEASE_STEPS: u32 = 16;

/// The bracket of `previewAccount.usableReleaseAtoms`'s search after one `view_usable_release` call (SD-46); the
/// search is done when `lo == hi`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct UsableRelease {
    pub lo: u64,
    pub hi: u64,
}

/// `warmupIndex()`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct WarmupIndex {
    pub available: bool,
    pub point_wad: [u8; 32],
}

pub fn account_risk(ctx: Context<Read>, trader: u32) -> Result<g::AccountRiskView> {
    read(&ctx, |e| e.account_risk_view(trader)).map(|v| (&v).into())
}

pub fn accounting_ready(ctx: Context<Read>) -> Result<bool> {
    read(&ctx, |e| Ok(e.accounting_ready()))
}

pub fn active_profile(ctx: Context<Read>) -> Result<ProfileVersion> {
    read(&ctx, |e| {
        let c = &e.m.cfg;
        Ok(ProfileVersion {
            version: c.active_version,
            profile_hash: c.active_hash,
            effective_at: c.active_effective_at,
        })
    })
}

pub fn all_trader_claims_paid(ctx: Context<Read>) -> Result<bool> {
    read(&ctx, |e| Ok(e.all_trader_claims_paid()))
}

/// `indexTwap300` / `perpTwap60` / `basisTwap900`: the series' configured window ending at `end`.
fn series_twap(ctx: Context<Read>, series: usize, end: u64) -> Result<g::Twap> {
    read(&ctx, |e| {
        let p = e.profile();
        let window = match series {
            INDEX => p.index_window(),
            BASIS => p.basis_window(),
            _ => eros_math::pricing::PERP_WINDOW,
        };
        e.window_twap(series, end, window)
    })
    .map(|t| (&t).into())
}

pub fn index_twap(ctx: Context<Read>, end: u64) -> Result<g::Twap> {
    series_twap(ctx, INDEX, end)
}

pub fn perp_twap(ctx: Context<Read>, end: u64) -> Result<g::Twap> {
    series_twap(ctx, PERP, end)
}

pub fn basis_twap(ctx: Context<Read>, end: u64) -> Result<g::Twap> {
    series_twap(ctx, BASIS, end)
}

/// `bookDepth()` at the current pricing context.
pub fn book_depth(ctx: Context<ReadBook>) -> Result<g::DepthQuote> {
    let a = &ctx.accounts;
    let mut bd = a.book.as_ref().try_borrow_mut_data()?;
    let p = book_parts(&mut bd)?;
    let book = eros_book::Book::new(p.hdr, p.levels, p.orders);
    read_core(&a.core, |e| e.book_depth(&book)).map(|q| (&q).into())
}

/// `claimableAtoms(owner)`: 0 until claims are enabled.
pub fn claimable_atoms(ctx: Context<Read>, owner: Pubkey) -> Result<[u8; 32]> {
    read(&ctx, |e| {
        if !e.settlement_status()?.claims_enabled {
            return Ok(U256::ZERO);
        }
        e.claim_atoms(&owner.to_bytes())
    })
    .map(|a| a.to_le_bytes())
}

pub fn claims_status(ctx: Context<Read>) -> Result<u8> {
    read(&ctx, |e| Ok(e.claims_status() as u8))
}

pub fn conversion_eligibility(ctx: Context<Read>) -> Result<u8> {
    read(&ctx, |e| Ok(e.conversion_eligibility()))
}

pub fn coverage_slacks(ctx: Context<Read>) -> Result<Pair> {
    read(&ctx, |e| e.coverage_slacks()).map(|(a, b)| Pair {
        first: a.to_le_bytes(),
        second: b.to_le_bytes(),
    })
}

/// `currentStage()`: derived from time (no keeper needed).
pub fn current_stage(ctx: Context<Read>) -> Result<u8> {
    read(&ctx, |e| Ok(e.pricing_context()?.stage as u8))
}

pub fn floor_progress(ctx: Context<Read>) -> Result<FloorProgress> {
    read(&ctx, |e| {
        let r = &e.m.risk;
        Ok(FloorProgress {
            status: r.floor_status,
            cursor: r.floor_cursor,
            count: r.floor_count,
            generation: r.floor_generation,
            takeovers: r.floor_takeovers,
        })
    })
}

pub fn freshness(ctx: Context<Read>) -> Result<Freshness> {
    read(&ctx, |e| {
        let (fresh_through, epoch_fresh_stop, movement_restricted) = e.freshness();
        Ok(Freshness {
            fresh_through,
            epoch_fresh_stop,
            movement_restricted,
        })
    })
}

pub fn halt_snapshot(ctx: Context<Read>) -> Result<HaltView> {
    read(&ctx, |e| {
        let r = &e.m.res;
        Ok(HaltView {
            halted: r.halted != 0,
            economic_halt_at: r.economic_halt_at,
            halt_recorded_at: r.halt_recorded_at,
            frozen_account_count: r.frozen_account_count,
            frozen_book_epoch: r.frozen_book_epoch,
            oi_halt_lots: r.oi_halt_lots.get().to_le_bytes(),
            funding_index_at_halt: r.funding_index_at_halt.get().to_le_bytes(),
            accounting_epoch_at_halt: r.accounting_epoch_at_halt,
            accrual_cutoff: r.accrual_cutoff,
            premium_tariff_hash: r.premium_tariff_hash,
            snapshot_id: r.snapshot_id,
        })
    })
}

pub fn settlement_status(ctx: Context<Read>) -> Result<g::SettlementView> {
    read(&ctx, |e| e.settlement_status()).map(|v| (&v).into())
}

pub fn grace_state(ctx: Context<Read>, trader: u32) -> Result<g::GraceState> {
    read(&ctx, |e| Ok(e.grace_of(trader))).map(|v| (&v).into())
}

pub fn invalid_window(ctx: Context<Read>) -> Result<InvalidWindow> {
    read(&ctx, |e| {
        let p = &e.m.price;
        Ok(InvalidWindow {
            start: p.invalid_start,
            end: p.invalid_end,
            have_start: p.has_inv_start != 0,
            have_end: p.has_inv_end != 0,
        })
    })
}

pub fn leverage_caps(ctx: Context<Read>) -> Result<Pair> {
    read(&ctx, |e| e.leverage_caps()).map(|(l, s)| Pair {
        first: l.to_le_bytes(),
        second: s.to_le_bytes(),
    })
}

pub fn liquidation_slot_budget(ctx: Context<Read>) -> Result<SlotBudget> {
    read(&ctx, |e| {
        let (cap, remaining) = e.liquidation_slot_budget();
        Ok(SlotBudget { cap, remaining })
    })
}

pub fn market_risk(ctx: Context<Read>) -> Result<g::MarketRiskView> {
    read(&ctx, |e| e.market_risk_view()).map(|v| (&v).into())
}

pub fn preview_account(ctx: Context<Read>, trader: u32) -> Result<g::AccountPreview> {
    read(&ctx, |e| e.preview_account(trader)).map(|v| (&v).into())
}

/// `previewOrder(trader, side, limitTick, lots, reduceOnly)`; side 0 = buy, 1 = sell.
pub fn preview_order(
    ctx: Context<Read>,
    trader: u32,
    side: u8,
    limit_tick: u16,
    lots: u64,
    reduce_only: bool,
) -> Result<g::OrderPreview> {
    let side = match side {
        0 => Side::Buy,
        1 => Side::Sell,
        _ => return err!(crate::generated::EngineError::BadArgument),
    };
    read(&ctx, |e| {
        e.preview_order(trader, side, limit_tick, lots, reduce_only)
    })
    .map(|v| (&v).into())
}

pub fn preview_release(ctx: Context<Read>, trader: u32, atoms: u64) -> Result<ReleasePreview> {
    read(&ctx, |e| e.preview_release(trader, U256::from(atoms))).map(|(ok, r)| ReleasePreview {
        ok,
        reason: r as u8,
    })
}

/// SD-46: up to `MAX_RELEASE_STEPS` steps of `previewAccount`'s usable-release search from the bracket `[lo, hi]`
/// (`(0, u64::MAX)` to start). Atoms are SPL amounts, so the bracket fits in `u64`.
pub fn usable_release(ctx: Context<Read>, trader: u32, lo: u64, hi: u64) -> Result<UsableRelease> {
    read(&ctx, |e| {
        let (lo, hi) =
            e.usable_release_steps(trader, U256::from(lo), U256::from(hi), MAX_RELEASE_STEPS)?;
        Ok(UsableRelease {
            lo: u64::try_from(lo).map_err(|_| RiskError::BadUnits)?,
            hi: u64::try_from(hi).map_err(|_| RiskError::BadUnits)?,
        })
    })
}

/// `PayoutLedger.priceReady`: the settlement price is fixed.
pub fn price_ready(ctx: Context<Read>) -> Result<bool> {
    read(&ctx, |e| Ok(e.m.settle.price_ready != 0))
}

pub fn risk_context(ctx: Context<Read>) -> Result<g::RiskContext> {
    read(&ctx, |e| e.pricing_context()).map(|c| (&c).into())
}

pub fn warmup_index(ctx: Context<Read>) -> Result<WarmupIndex> {
    read(&ctx, |e| {
        let c = e.pricing_context()?;
        let p = e.warmup_index_point(&c)?;
        Ok(WarmupIndex {
            available: p.is_some(),
            point_wad: p.unwrap_or(U256::ZERO).to_le_bytes(),
        })
    })
}

/// `ReserveVault.maxRedeem(owner)`.
pub fn max_redeem(ctx: Context<Read>, owner: Pubkey) -> Result<[u8; 32]> {
    read(&ctx, |e| Ok(e.rv_max_redeem(&owner.to_bytes()))).map(|v| v.to_le_bytes())
}
