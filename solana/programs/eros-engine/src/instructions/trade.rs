//! Trading (`placeOrder`, `cancel`, `cancelAll`, `batch`) and liquidation: the book drives the
//! engine as its risk hooks, exactly as `BookRiskEngine` composes `Book` and the risk adapter.

use super::common::*;
use crate::generated::EngineError;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::*;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::set_return_data;
use eros_book::{OrderKind, Place};
use eros_risk::error::from_book;
use eros_risk::RiskError;

/// `Book.Place`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceArgs {
    /// 0 = Limit, 1 = Ioc, 2 = PostOnly.
    pub kind: u8,
    pub is_buy: bool,
    pub reduce_only: bool,
    pub tick: u16,
    pub size: u64,
    pub max_fills: u8,
    /// 0 = no expiry (SD-01: slots).
    pub expiry_slot: u64,
}

impl PlaceArgs {
    pub fn to_place(&self) -> Result<Place> {
        let kind = match self.kind {
            0 => OrderKind::Limit,
            1 => OrderKind::Ioc,
            2 => OrderKind::PostOnly,
            _ => return err!(EngineError::BadArgument),
        };
        Ok(Place {
            kind,
            is_buy: self.is_buy,
            reduce_only: self.reduce_only,
            tick: self.tick,
            size: self.size,
            max_fills: self.max_fills,
            expiry_slot: self.expiry_slot,
        })
    }
}

/// The largest `batch` one transaction can carry (`maxBatchActions` bounds it further, SD-14).
pub const MAX_BATCH: usize = 16;
/// SD-03e: the places one `batch` may carry. Each place runs its own admission (≈ 86k CU on a
/// leveraged market) and they share the instruction's halving budget (owner, 2026-11-30,
/// option A).
pub const MAX_BATCH_PLACES: usize = 3;
/// SD-03e: the fills all places of one `batch` may examine together (the sum of their
/// `max_fills`; a single `place_order` keeps `maxFills` = 8). 3 places, 6 fills and the whole
/// halving budget measure 1,194,367 CU (owner, 2026-11-30, option A).
pub const MAX_BATCH_FILLS: u32 = 6;

/// A registered trader acting on a market's book.
#[event_cpi]
#[derive(Accounts)]
pub struct Trade<'info> {
    pub owner: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(mut, address = core.market.load()?.book @ EngineError::BadAccount)]
    pub book: AccountLoader<'info, BookAccount>,
    #[account(
        seeds = [TRADER_SEED, core.market.key().as_ref(), owner.key().as_ref()],
        bump = trader_index.bump,
    )]
    pub trader_index: Box<Account<'info, TraderIndex>>,
}

fn trade<T>(
    ctx: &Context<Trade>,
    f: impl FnOnce(
        &mut eros_book::Book<'_>,
        &mut eros_risk::Engine<'_, ProgramHost<'_, '_>>,
        u32,
    ) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    let out = {
        eros_math::prof!(b"run");
        run(
            &a.core,
            Some(a.book.as_ref()),
            &mut host,
            &[(owner, a.trader_index.id)],
            |e, b| {
                let b = b.ok_or(RiskError::BadState)?;
                let id = e.trader_of(&owner.to_bytes())?;
                f(b, e, id)
            },
        )
    }?;
    eros_math::prof!(b"emit");
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &host.events,
    )?;
    Ok(out)
}

/// `placeOrder(Place)`; returns the resting order id (0 when nothing rests).
pub fn run_place_order(ctx: Context<Trade>, args: PlaceArgs) -> Result<()> {
    eros_math::prof!(b"place");
    let p = args.to_place()?;
    let id = trade(&ctx, |b, e, trader| {
        let slot = e.slot();
        b.place_order(trader, &p, slot, e).map_err(from_book)
    })?;
    set_return_data(&id.to_le_bytes());
    Ok(())
}

/// `cancel(orderId)`.
pub fn run_cancel(ctx: Context<Trade>, order_id: u32) -> Result<()> {
    trade(&ctx, |b, e, trader| {
        b.cancel(trader, order_id, e).map_err(from_book)
    })
}

/// `cancelAll()`.
pub fn run_cancel_all(ctx: Context<Trade>) -> Result<()> {
    trade(&ctx, |b, e, trader| {
        b.cancel_all(trader, e).map_err(from_book)
    })
}

/// `batch(cancels, places)`: every cancel first, then the places in order; returns the ids.
pub fn run_batch(ctx: Context<Trade>, cancels: Vec<u32>, places: Vec<PlaceArgs>) -> Result<()> {
    if cancels.len().saturating_add(places.len()) > MAX_BATCH || places.len() > MAX_BATCH_PLACES {
        return err!(EngineError::BadArgument);
    }
    // SD-03e: as the book's `requestedSteps`, post-only places examine nothing.
    let steps: u32 = places
        .iter()
        .filter(|p| p.kind != OrderKind::PostOnly as u8)
        .map(|p| u32::from(p.max_fills))
        .sum();
    if steps > MAX_BATCH_FILLS {
        return err!(EngineError::BadArgument);
    }
    let mut ps = [Place {
        kind: OrderKind::Limit,
        is_buy: false,
        reduce_only: false,
        tick: 0,
        size: 0,
        max_fills: 0,
        expiry_slot: 0,
    }; MAX_BATCH];
    for (d, s) in ps.iter_mut().zip(&places) {
        *d = s.to_place()?;
    }
    let n = places.len();
    let ids = trade(&ctx, |b, e, trader| {
        let mut ids = [0u32; MAX_BATCH];
        let slot = e.slot();
        b.batch(trader, &cancels, &ps[..n], slot, &mut ids[..n], e)
            .map_err(from_book)?;
        Ok(ids)
    })?;
    let mut out = Vec::with_capacity(n.saturating_mul(4));
    for id in &ids[..n] {
        out.extend_from_slice(&id.to_le_bytes());
    }
    set_return_data(&out);
    Ok(())
}

// ------------------------------------------------------------------------- liquidate

#[event_cpi]
#[derive(Accounts)]
pub struct Liquidate<'info> {
    #[account(mut)]
    pub keeper: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(mut, address = core.market.load()?.book @ EngineError::BadAccount)]
    pub book: AccountLoader<'info, BookAccount>,
    /// `keeperQ[keeper]` of this market, created on the keeper's first liquidation.
    #[account(
        init_if_needed,
        payer = keeper,
        space = KEEPER_LEDGER_SPACE,
        seeds = [KEEPER_SEED, core.market.key().as_ref(), keeper.key().as_ref()],
        bump,
    )]
    pub keeper_ledger: AccountLoader<'info, KeeperLedger>,
    pub system_program: Program<'info, System>,
}

/// Open a keeper ledger on first use.
pub fn open_keeper_ledger<'a>(
    acc: &'a AccountLoader<'_, KeeperLedger>,
    market: &Pubkey,
    keeper: &Pubkey,
    bump: u8,
) -> Result<core::cell::RefMut<'a, KeeperLedger>> {
    let fresh = acc.as_ref().try_borrow_data()?[..8] == [0u8; 8];
    if fresh {
        let mut l = acc.load_init()?;
        l.market = *market;
        l.keeper = *keeper;
        l.bump = bump;
        Ok(l)
    } else {
        acc.load_mut()
    }
}

/// `liquidate(trader, maxLots, maxExaminations, partner)`; returns the outcome code and lots.
pub fn run_liquidate(
    ctx: Context<Liquidate>,
    trader: u32,
    max_lots: u64,
    max_examinations: u16,
    partner: u32,
) -> Result<()> {
    eros_math::prof!(b"liqix");
    // SD-03c: the engine accepts 1..=64; the program bounds it to what fits one transaction.
    if max_examinations > MAX_LIQ_EXAMINATIONS {
        return Err(risk(RiskError::BadWorkBudget));
    }
    let a = &ctx.accounts;
    let keeper = a.keeper.key();
    let market = a.core.market.key();
    let mut ledger =
        open_keeper_ledger(&a.keeper_ledger, &market, &keeper, ctx.bumps.keeper_ledger)?;
    let q: &mut eros_risk::pod::U256s = bytemuck::cast_mut(&mut ledger.keeper_q);
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_keeper(keeper.to_bytes(), q);
    let r = run(&a.core, Some(a.book.as_ref()), &mut host, &[], |e, b| {
        let b = b.ok_or(RiskError::BadState)?;
        e.liquidate(
            b,
            &keeper.to_bytes(),
            trader,
            max_lots,
            max_examinations,
            partner,
        )
    })?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    drop(ledger);
    let mut out = [0u8; 18];
    out[0] = r.result as u8;
    out[1] = r.mode as u8;
    out[2..10].copy_from_slice(&r.paired_lots.to_le_bytes());
    out[10..18].copy_from_slice(&r.book_lots.to_le_bytes());
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        market,
        &events,
    )?;
    set_return_data(&out);
    Ok(())
}
