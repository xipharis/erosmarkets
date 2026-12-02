//! The CP-BOOK seam: `BookRiskAdapter` (spec §7.5 hook set), with the overrides the composed
//! engine layers on it: `OrderLifecycle` (expiry re-check, market-wide invalidation),
//! `RiskLifecycle` (stage sync at the backing floor, grace on touch) and `BookRiskEngine`
//! (book revision). `Engine` implements `eros_book::BookRiskHooks` with these.
//!
//! One frozen context per action; every maker is touched and re-admitted before its fill; each
//! fill is preflighted, posted once through accounting and rechecked. Expected skips are return
//! codes before mutation; anything unexpected is an error that rolls the whole action back.

use crate::admission::{FillPlan, MakerInput, TakerInput};
use crate::bridge::FillDelta;
use crate::context::RiskContext;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{flag, on};
use eros_book::{
    BookEvent, BookRiskHooks, EpochTag, OrderKind, OrderRequest, OrderView, StepResult, TakerPermit,
};
use eros_math::admission as oa;
use eros_math::lifecycle::{self, Admission, GraceState};
use eros_math::margin::{self, Health, Status};
use eros_math::num::{abs, Ck, Q};
use eros_math::types::{AccountingState, AdmissionMode, RejectCode, Side, Stage, StepStatus};
use eros_math::{I256, U256};

/// `MAX_EXAMINED`: the most makers one taker may examine.
pub const MAX_EXAMINED: u16 = 64;
/// RiskLifecycle `GRACE_SECS` (assumption M-5).
pub const GRACE_SECS: u64 = 3600;

/// `IBookRiskHooks.RiskSnapshot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RiskSnapshot {
    pub market_order_epoch: u64,
    pub risk_version: u64,
    pub economic_time: u64,
    pub stage: Stage,
    pub index_wad: U256,
    pub mark_wad: U256,
    pub funding_index: I256,
    pub accounting_epoch_id: u64,
    pub premium_cutoff: u64,
    pub premium_tariff_hash: [u8; 32],
    pub parameter_version: u64,
}

fn is_buy(s: Side) -> bool {
    s == Side::Buy
}

fn stop(reason: RejectCode) -> StepResult {
    StepResult {
        reason,
        ..StepResult::status_only(StepStatus::StopTaker)
    }
}

/// Fee cap used by a fill of `lots` out of `remaining`, pro rata (assumption M-11).
fn fee_used(cap: U256, remaining: u64, lots: u64) -> R<U256> {
    let left = U256::from(remaining.ck_sub(lots)?);
    Ok(cap.ck_sub(cap.ck_mul(left)?.ck_div(U256::from(remaining))?)?)
}

impl<H: Host> Engine<'_, H> {
    /// `_actionCtx`.
    pub fn action_ctx(&self) -> R<RiskContext> {
        self.ctx.ok_or(RiskError::BadState)
    }

    // ------------------------------------------------------------------ action / touch

    /// `_riskBeginAction` (BookRiskEngine → RiskLifecycle → BookRiskAdapter).
    pub fn risk_begin_action(&mut self) -> R<RiskSnapshot> {
        eros_math::prof!(b"begin");
        self.sync_stage()?;
        let av = self.acct_begin_action()?;
        let c = self.pricing_context()?;
        self.ctx = Some(c);
        let r = &mut self.m.risk;
        r.action_id = r.action_id.ck_add(1)?;
        r.book_revision = r.book_revision.ck_add(1)?;
        // `action_id` and `book_revision` are not pricing inputs.
        self.memo_pricing(c);
        Ok(RiskSnapshot {
            market_order_epoch: av.market_order_epoch,
            risk_version: c.risk_version,
            economic_time: c.economic_time,
            stage: c.stage,
            index_wad: c.index_wad,
            mark_wad: c.mark_wad,
            funding_index: av.funding_index,
            accounting_epoch_id: av.accounting_epoch_id,
            premium_cutoff: av.cutoff,
            premium_tariff_hash: av.premium_tariff_hash,
            parameter_version: c.risk_version,
        })
    }

    /// `_syncStage`: the first action at or after the backing floor invalidates every resting
    /// order epoch once.
    pub fn sync_stage(&mut self) -> R<()> {
        let c = self.pricing_context()?;
        if c.funding_frozen && !on(self.m.risk.floor_orders_invalidated) {
            self.m.risk.floor_orders_invalidated = 1;
            let e = self.invalidate_market_orders()?;
            self.host.emit(Event::FloorOrdersInvalidated {
                at: c.economic_time,
                new_market_epoch: e,
            });
        }
        Ok(())
    }

    /// `_invalidateMarketOrders` (OrderLifecycle): market-wide, without visiting accounts.
    pub fn invalidate_market_orders(&mut self) -> R<u64> {
        let old = self.m.acct.market_order_epoch;
        let new = self.bump_market_order_epoch()?;
        let risk_version = self.m.risk.risk_version;
        self.host.emit(Event::MarketOrdersInvalidated {
            old_epoch: old,
            new_epoch: new,
            risk_version,
        });
        Ok(new)
    }

    /// `_touch(trader)`: once per action.
    pub fn touch(&mut self, trader: u32) -> R<()> {
        let row = self.row_of_id(trader)?;
        let action = self.m.risk.action_id;
        if self.rows[row].risk.touched_in == action {
            return Ok(()); // a same-cutoff repeat is a no-op
        }
        self.rows[row].risk.touched_in = action;
        self.acct_touch(trader)?;
        self.res_sync_epoch(trader)?;
        self.after_touch(trader)
    }

    /// `_afterTouch` (RiskLifecycle): grace on the frozen context.
    fn after_touch(&mut self, trader: u32) -> R<()> {
        let c = self.action_ctx()?;
        self.update_grace(trader, &c)
    }

    /// `_checkSnap`.
    pub fn check_snap(&self, s: &RiskSnapshot) -> R<()> {
        if s.market_order_epoch != self.m.acct.market_order_epoch
            || s.risk_version != self.action_ctx()?.risk_version
        {
            return Err(RiskError::SnapshotMismatch);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ RiskLifecycle

    /// `_health`: `None` without a normal mark.
    pub fn health(&self, trader: u32, c: &RiskContext) -> R<Option<Health>> {
        eros_math::prof!(b"health");
        if !c.mark_ok {
            return Ok(None);
        }
        let a = self.acct_account(trader);
        let m = self.side_margin_at(
            c.economic_time,
            abs(a.lots),
            a.lots > I256::ZERO,
            c.mark_wad,
            U256::from(c.secs_to_t),
            U256::from(c.economic_time),
        )?;
        Ok(Some(margin::health(a.cash_q, a.lots, c.mark_wad, &m)?))
    }

    /// `_updateGrace`: a nonrenewable grace anchored to the risk epoch first seen below IM.
    pub fn update_grace(&mut self, trader: u32, c: &RiskContext) -> R<()> {
        let Some(h) = self.health(trader, c)? else {
            return Ok(());
        };
        let below_im = matches!(
            h.status,
            Status::BelowIm | Status::BelowMm | Status::Nonpositive
        );
        let row = self.row_of_id(trader)?;
        let g = self.grace(row);
        let n = lifecycle::grace_on_touch(g, below_im, self.m.cfg.active_effective_at);
        if n.active && !g.active {
            self.host.emit(Event::GraceStarted {
                trader,
                anchor: n.anchor,
                risk_version: c.risk_version,
            });
        }
        if !n.active && g.active {
            self.host.emit(Event::GraceCleared { trader });
        }
        let r = &mut self.rows[row].risk;
        r.grace_active = flag(n.active);
        r.grace_anchor = n.anchor;
        Ok(())
    }

    pub fn grace(&self, row: usize) -> GraceState {
        let r = &self.rows[row].risk;
        GraceState {
            active: on(r.grace_active),
            anchor: r.grace_anchor,
        }
    }

    /// `_grace[trader]`: zero (inactive) for an id that has no row, as an unwritten mapping.
    pub fn grace_of(&self, trader: u32) -> GraceState {
        match self.row_of_id(trader) {
            Ok(row) => self.grace(row),
            Err(_) => GraceState::default(),
        }
    }

    /// `_graceExpired`.
    pub fn grace_expired(&self, trader: u32, c: &RiskContext, below_mm: bool) -> R<bool> {
        Ok(lifecycle::grace_expired(
            self.grace_of(trader),
            GRACE_SECS,
            c.economic_time,
            c.scheduled_t,
            below_mm,
        )?)
    }

    // ------------------------------------------------------------------ taker

    fn new_permit(
        &mut self,
        req: &OrderRequest,
        reduce_only: bool,
        mode: AdmissionMode,
    ) -> R<TakerPermit> {
        let r = &mut self.m.risk;
        r.permit_seq = r.permit_seq.ck_add(1)?;
        let mut p = TakerPermit::empty(req.trader, req.side, req.limit_tick, reduce_only, mode);
        p.local_permit_id = r.permit_seq;
        Ok(p)
    }

    /// `_riskPrepareTaker`.
    pub fn risk_prepare_taker(
        &mut self,
        req: &OrderRequest,
        snap: &RiskSnapshot,
        mode: AdmissionMode,
    ) -> R<(TakerPermit, RejectCode)> {
        eros_math::prof!(b"prepare");
        if req.max_steps > MAX_EXAMINED {
            return Err(RiskError::TooManySteps);
        }
        if mode == AdmissionMode::ForcedReduction {
            if !self.forced_reduction_authorized() {
                return Err(RiskError::ForcedReductionNotUserSelectable);
            }
            return self.forced_permit(req, snap);
        }
        self.check_snap(snap)?;
        self.touch(req.trader)?;
        let input = TakerInput {
            trader: req.trader,
            is_bid: is_buy(req.side),
            limit_tick: req.limit_tick,
            requested_lots: req.requested_lots,
            reduce_only: req.reduce_only,
        };
        // Only a POST_ONLY order may use the warm-up path: it never matches as a taker.
        let c = self.action_ctx()?;
        let d = if req.kind == OrderKind::PostOnly {
            self.warmup_rest_decision(&c, &input)?
        } else {
            self.taker_decision(&c, &input)?
        };
        let mode = if req.reduce_only {
            AdmissionMode::VoluntaryReduction
        } else {
            AdmissionMode::Normal
        };
        let mut p = self.new_permit(req, req.reduce_only, mode)?;
        p.reduce_version = d.reduce_version;
        if d.cap_lots == 0 {
            return Ok((p, d.reason));
        }
        p.remaining_lots = d.cap_lots;
        p.remaining_fee_cap_q = d.fee_cap_q;
        self.permit_reserve(
            req.trader,
            is_buy(req.side),
            req.limit_tick,
            d.cap_lots,
            d.fee_cap_q,
        )?;
        Ok((p, RejectCode::None))
    }

    // ------------------------------------------------------------------ forced reduction

    /// `_forcedReductionAuthorized` (LiquidationBookAdapter): only inside its own close.
    pub fn forced_reduction_authorized(&self) -> bool {
        self.liq.active
    }

    /// `_postFillDelta`: ordinary fills post via `_acctPostFill`; forced fills through the
    /// liquidation route with the keeper (LiquidationBookAdapter).
    fn post_fill_delta(&mut self, d: &FillDelta, forced: bool) -> R<U256> {
        eros_math::prof!(b"postfill");
        if forced {
            let keeper = self.liq.keeper;
            return self.acct_post_liquidation_fill(d, d.taker_fee_q, &keeper);
        }
        self.acct_post_fill(d)?;
        Ok(d.taker_fee_q)
    }

    /// `_forcedPermit`: reduce-only, clipped to |x|, opposite side, no IM test.
    fn forced_permit(
        &mut self,
        req: &OrderRequest,
        snap: &RiskSnapshot,
    ) -> R<(TakerPermit, RejectCode)> {
        self.check_snap(snap)?;
        self.touch(req.trader)?;
        let mut p = self.new_permit(req, true, AdmissionMode::ForcedReduction)?;
        if self.action_ctx()?.halted {
            return Ok((p, RejectCode::Halted));
        }
        if self.acct_accounting_state() != AccountingState::Ready {
            return Ok((p, RejectCode::BadStage));
        }
        let a = self.acct_account(req.trader);
        p.reduce_version = a.position_version;
        let cap = u64::try_from(oa::reduce_only_cap(
            a.lots,
            is_buy(req.side),
            U256::from(req.requested_lots),
        ))
        .map_err(|_| RiskError::Arith)?;
        if cap == 0 {
            return Ok((p, RejectCode::NoReduciblePosition));
        }
        p.remaining_lots = cap;
        self.permit_reserve(
            req.trader,
            is_buy(req.side),
            req.limit_tick,
            cap,
            U256::ZERO,
        )?;
        Ok((p, RejectCode::None))
    }

    // ------------------------------------------------------------------ fill

    /// `OrderLifecycle._riskTryMatchedFill` → `BookRiskAdapter._riskTryMatchedFill`.
    pub fn risk_try_matched_fill(
        &mut self,
        snap: &RiskSnapshot,
        permit: &mut TakerPermit,
        maker: &OrderView,
        proposed: u64,
    ) -> R<StepResult> {
        eros_math::prof!(b"fill");
        // Inclusive good-til-slot (SD-01): an expired order never executes.
        if maker.expiry_slot != 0 && self.slot() > maker.expiry_slot {
            self.touch(maker.owner)?;
            return self.prune(maker, false, RejectCode::StaleOrder);
        }
        self.check_snap(snap)?;
        if proposed == 0 || proposed > maker.remaining_lots || proposed > permit.remaining_lots {
            return Err(RiskError::BadProposal);
        }
        let c = self.action_ctx()?;
        // A warm-up quote never trades before the INDEX window is valid.
        if !c.index_ok && permit.mode != AdmissionMode::ForcedReduction {
            return Ok(stop(RejectCode::InvalidPriceOrSize));
        }
        self.touch(maker.owner)?;
        if !c.mark_ok && c.admission == Admission::BackedOnly && !self.in_band(&c, maker.tick)? {
            return self.prune(maker, false, RejectCode::OutsideBand);
        }
        let md = self.maker_decision(
            &c,
            &MakerInput {
                owner: maker.owner,
                is_bid: is_buy(maker.side),
                market_epoch: maker.admitted_at.market_order_epoch,
                account_epoch: maker.admitted_at.account_order_epoch,
                reduce_only: maker.reduce_only,
                reduce_version: maker.reduce_version,
                proposed,
            },
        )?;
        if md.prune {
            return self.prune(maker, md.cancel_all, md.reason);
        }
        let mut lots = md.allowed_lots;
        if permit.reduce_only {
            let ta = self.acct_account(permit.trader);
            if ta.position_version != permit.reduce_version {
                return Ok(stop(RejectCode::NoReduciblePosition));
            }
            let clip = u64::try_from(oa::reduce_only_cap(
                ta.lots,
                is_buy(permit.side),
                U256::from(lots),
            ))
            .map_err(|_| RiskError::Arith)?;
            if clip == 0 {
                return Ok(stop(RejectCode::NoReduciblePosition));
            }
            lots = clip;
        }
        let mut f = self.plan(permit, maker, lots)?;
        if permit.mode == AdmissionMode::ForcedReduction {
            let (ok, fee) = self.forced_fill_fee(permit, maker, lots)?;
            if !ok {
                return Ok(stop(RejectCode::TakerCapacity));
            }
            f.taker_fee_q = fee;
        }
        if maker.reduce_only
            && !self.voluntary_reduction_allowed(
                f.maker,
                !f.taker_buys,
                f.lots,
                f.maker_tick,
                f.maker_fee_q,
                &c,
            )?
        {
            return self.prune(maker, false, RejectCode::MakerBelowMm);
        }
        if permit.mode == AdmissionMode::VoluntaryReduction
            && !self.voluntary_reduction_allowed(
                f.taker,
                f.taker_buys,
                f.lots,
                f.maker_tick,
                f.taker_fee_q,
                &c,
            )?
        {
            return Ok(stop(RejectCode::TakerCapacity));
        }
        let (taker_ok, maker_ok, market_ok) =
            self.preflight(&f, permit.reduce_only, maker.reduce_only)?;
        if !maker_ok {
            return self.prune(maker, true, RejectCode::AccountDeficitCap);
        }
        if !taker_ok {
            return Ok(stop(RejectCode::TakerCapacity));
        }
        if !market_ok {
            return Ok(stop(RejectCode::MarketCoverage)); // conservative stop, maker kept
        }
        self.commit_fill(&mut f, permit, maker)?;
        let remaining = maker.remaining_lots.ck_sub(lots)?;
        let post_version = if maker.reduce_only {
            self.acct_account(maker.owner).position_version
        } else {
            0
        };
        Ok(StepResult {
            status: StepStatus::Filled,
            reason: RejectCode::None,
            filled_lots: lots,
            notional_q: U256::from(lots).ck_mul(U256::from(maker.tick))?.ck_mul(Q)?,
            maker_fee_q: f.maker_fee_q,
            taker_fee_q: f.taker_fee_q,
            maker_remaining_lots: remaining,
            maker_post_fill_version: post_version,
            remove_maker_remainder: md.remove_remainder && remaining != 0,
        })
    }

    /// `_plan`.
    fn plan(&self, permit: &TakerPermit, maker: &OrderView, lots: u64) -> R<FillPlan> {
        Ok(FillPlan {
            taker: permit.trader,
            maker: maker.owner,
            taker_buys: is_buy(permit.side),
            maker_tick: maker.tick,
            lots,
            permit_tick: permit.limit_tick,
            taker_fee_q: self.trade_fee_q(lots, maker.tick, false)?,
            maker_fee_q: self.trade_fee_q(lots, maker.tick, true)?,
            taker_permit_fee_used_q: fee_used(
                permit.remaining_fee_cap_q,
                permit.remaining_lots,
                lots,
            )?,
            maker_fee_cap_used_q: fee_used(maker.remaining_fee_cap_q, maker.remaining_lots, lots)?,
        })
    }

    /// `_commitFill`: reservations first, so accounting's paired posting sees both accounts'
    /// exact post-fill order aggregates (R-05).
    fn commit_fill(
        &mut self,
        f: &mut FillPlan,
        permit: &mut TakerPermit,
        maker: &OrderView,
    ) -> R<()> {
        eros_math::prof!(b"commit");
        self.res_consume_fill(
            f.maker,
            is_buy(maker.side),
            maker.tick,
            f.lots,
            f.maker_fee_cap_used_q,
        )?;
        self.permit_consume(
            f.taker,
            f.taker_buys,
            permit.limit_tick,
            f.lots,
            f.taker_permit_fee_used_q,
        )?;
        let s = self.combined(f.taker)?;
        self.acct_replace_contribution(f.taker, &s)?;
        f.taker_fee_q = self.post_fill_delta(
            &FillDelta {
                maker: f.maker,
                taker: f.taker,
                taker_buys: f.taker_buys,
                lots: f.lots,
                tick: f.maker_tick,
                maker_fee_q: f.maker_fee_q,
                taker_fee_q: f.taker_fee_q,
            },
            permit.mode == AdmissionMode::ForcedReduction,
        )?;
        permit.remaining_lots = permit.remaining_lots.ck_sub(f.lots)?;
        permit.remaining_fee_cap_q = permit
            .remaining_fee_cap_q
            .ck_sub(f.taker_permit_fee_used_q)?;
        let s = self.combined(f.taker)?;
        self.recheck(f.taker, &s)?;
        let s = self.res_sums(f.maker);
        self.recheck(f.maker, &s)?;
        if permit.reduce_only {
            permit.reduce_version = self.acct_account(f.taker).position_version;
        }
        Ok(())
    }

    /// `_recheck`: a failure after a proven preflight is an implementation defect.
    fn recheck(&self, account: u32, sums: &oa::OrderSums) -> R<()> {
        eros_math::prof!(b"recheck");
        if !self
            .acct_coverage(account, sums, I256::ZERO, I256::ZERO)?
            .market_ok
        {
            return Err(RiskError::UnexpectedCoverageFailure(account));
        }
        Ok(())
    }

    /// `_prune`.
    fn prune(&mut self, maker: &OrderView, cancel_all: bool, reason: RejectCode) -> R<StepResult> {
        if cancel_all {
            self.res_cancel_all(maker.owner)?;
        }
        self.host.emit(Event::MakerPruned {
            maker: maker.owner,
            slot: maker.slot,
            reason: reason as u8,
        });
        Ok(StepResult {
            reason,
            maker_remaining_lots: maker.remaining_lots,
            ..StepResult::status_only(StepStatus::PruneMaker)
        })
    }

    // ------------------------------------------------------------------ rests / unrest

    /// `_riskConvertPermitToRest`: a LIMIT remainder converts the permit; never reserved twice.
    pub fn risk_convert_permit_to_rest(
        &mut self,
        snap: &RiskSnapshot,
        permit: &mut TakerPermit,
        lots_to_rest: u64,
    ) -> R<(EpochTag, u64, U256)> {
        self.check_snap(snap)?;
        if lots_to_rest == 0 || lots_to_rest > permit.remaining_lots {
            return Err(RiskError::RestRejected(RejectCode::InvalidPriceOrSize));
        }
        let is_bid = is_buy(permit.side);
        if permit.reduce_only {
            let a = self.acct_account(permit.trader);
            if a.position_version != permit.reduce_version
                || oa::reduce_only_cap(a.lots, is_bid, U256::from(lots_to_rest))
                    != U256::from(lots_to_rest)
            {
                return Err(RiskError::RestRejected(RejectCode::NoReduciblePosition));
            }
        }
        let fee = permit
            .remaining_fee_cap_q
            .ck_mul(U256::from(lots_to_rest))?
            .ck_div(U256::from(permit.remaining_lots))?;
        self.permit_consume(permit.trader, is_bid, permit.limit_tick, lots_to_rest, fee)?;
        let (m, a) = self.res_add(permit.trader, is_bid, permit.limit_tick, lots_to_rest, fee)?;
        permit.remaining_lots = permit.remaining_lots.ck_sub(lots_to_rest)?;
        permit.remaining_fee_cap_q = permit.remaining_fee_cap_q.ck_sub(fee)?;
        let s = self.combined(permit.trader)?;
        self.acct_replace_contribution(permit.trader, &s)?;
        Ok((
            EpochTag {
                market_order_epoch: m,
                account_order_epoch: a,
            },
            permit.reduce_version,
            fee,
        ))
    }

    /// `_riskOnUnrest`.
    #[allow(clippy::too_many_arguments)] // mirrors `_riskOnUnrest`
    pub fn risk_on_unrest(
        &mut self,
        owner: u32,
        admitted_at: EpochTag,
        side: Side,
        tick: u16,
        removed_lots: u64,
        released_fee_cap_q: U256,
    ) -> R<()> {
        self.touch(owner)?;
        self.res_remove(
            owner,
            admitted_at.market_order_epoch,
            admitted_at.account_order_epoch,
            is_buy(side),
            tick,
            removed_lots,
            released_fee_cap_q,
        )?;
        Ok(())
    }

    /// `_riskCancelAll`.
    pub fn risk_cancel_all(&mut self, trader: u32) -> R<EpochTag> {
        self.touch(trader)?;
        let (m, a) = self.res_cancel_all(trader)?;
        Ok(EpochTag {
            market_order_epoch: m,
            account_order_epoch: a,
        })
    }

    /// `_riskFinishTaker`.
    pub fn risk_finish_taker(&mut self, permit: &TakerPermit) -> R<()> {
        eros_math::prof!(b"finish");
        if permit.trader == 0 {
            return Ok(());
        }
        self.permit_release(permit.trader)?;
        let s = self.res_sums(permit.trader);
        self.recheck(permit.trader, &s)
    }

    /// `accountingReady()`.
    pub fn accounting_ready(&self) -> bool {
        self.acct_accounting_state() == AccountingState::Ready
    }
}

impl<H: Host> BookRiskHooks for Engine<'_, H> {
    type Snap = RiskSnapshot;
    type Error = RiskError;

    fn begin_action(&mut self) -> R<RiskSnapshot> {
        self.risk_begin_action()
    }

    fn prepare_taker(
        &mut self,
        req: &OrderRequest,
        snap: &RiskSnapshot,
        mode: AdmissionMode,
    ) -> R<(TakerPermit, RejectCode)> {
        self.risk_prepare_taker(req, snap, mode)
    }

    fn try_matched_fill(
        &mut self,
        snap: &RiskSnapshot,
        permit: &mut TakerPermit,
        maker: &OrderView,
        proposed_lots: u64,
    ) -> R<StepResult> {
        self.risk_try_matched_fill(snap, permit, maker, proposed_lots)
    }

    fn convert_permit_to_rest(
        &mut self,
        snap: &RiskSnapshot,
        permit: &mut TakerPermit,
        lots: u64,
        _expiry_slot: u64,
    ) -> R<(EpochTag, u64, U256)> {
        self.risk_convert_permit_to_rest(snap, permit, lots)
    }

    fn on_unrest(
        &mut self,
        _snap: &RiskSnapshot,
        owner: u32,
        admitted_at: EpochTag,
        side: Side,
        tick: u16,
        removed_lots: u64,
        released_fee_cap_q: U256,
    ) -> R<()> {
        self.risk_on_unrest(
            owner,
            admitted_at,
            side,
            tick,
            removed_lots,
            released_fee_cap_q,
        )
    }

    fn cancel_all(&mut self, trader: u32) -> R<EpochTag> {
        self.risk_cancel_all(trader)
    }

    fn finish_taker(&mut self, _snap: &RiskSnapshot, permit: &TakerPermit) -> R<()> {
        self.risk_finish_taker(permit)
    }

    fn emit(&mut self, event: BookEvent) {
        self.host.emit(Event::Book(event));
    }
}
