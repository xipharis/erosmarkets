//! `FloorLifecycle`, `LiquidationEligibility`, `LiquidationBookAdapter` and `RiskLiquidation`
//! (contracts/src/risk/): the bounded backing-floor sweep, liquidation modes from synchronized
//! health, single-partner pair reduction, the bounded book close through a forced IOC (with
//! per-slot lot pacing, SD-01) and the permissionless `liquidate`.
//!
//! Order: derive the stage, touch at the legal cutoff, judge eligibility, and only then cancel
//! commitments; takeover, optional pair reduction, then a bounded book close. Thin liquidity
//! alone never authorizes a takeover.

use crate::bridge::FillDelta;
use crate::context::RiskContext;
use crate::engine::Engine;
use crate::error::{from_book, RiskError, R};
use crate::event::Event;
use crate::hooks::{RiskSnapshot, MAX_EXAMINED};
use crate::host::Host;
use crate::pod::Addr;
use eros_book::{Book, OrderKind, OrderRequest, OrderView, TakerPermit};
use eros_math::admission::OrderSums;
use eros_math::liquidation::{self as lm, LiqResult, Mode, Snap};
use eros_math::margin::{self, Health, Status};
use eros_math::num::{abs, signed, Ck, Q};
use eros_math::types::{AccountingState, RejectCode, Side};
use eros_math::{I256, U256};

pub const PRED_FRESH_NONPOSITIVE: u8 = 1;
pub const PRED_FLOOR_DEFICIT: u8 = 2;
pub const PRED_BOTH_ENDPOINTS: u8 = 3;
/// `MAX_FLOOR_BATCH`.
pub const MAX_FLOOR_BATCH: u64 = 32;

pub const FLOOR_NOT_STARTED: u8 = 0;
pub const FLOOR_SWEEPING: u8 = 1;
pub const FLOOR_RECONCILED: u8 = 2;
pub const FLOOR_ABANDONED_BY_HALT: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eligibility {
    pub mode: Mode,
    pub takeover_predicate: u8,
    pub price_fresh: bool,
    pub grace_expired: bool,
    pub e0_q: I256,
    pub e1_q: I256,
    pub em_q: I256,
    pub mm_q: U256,
    pub im_q: U256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairResult {
    pub executed: bool,
    pub reason: RejectCode,
    pub lots: u64,
    pub tick: u16,
    pub fee_target_q: U256,
    pub fee_partner_q: U256,
}

/// One side of a pair (or a book close) after `n` lots, with the waived fee.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leg {
    pub before: Snap,
    pub after_fee: Snap,
    pub fee: U256,
    pub d_cash: I256,
    pub d_lots: I256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseOutcome {
    pub result: LiqResult,
    pub requested_lots: u64,
    pub closed_lots: u64,
    pub worst_tick: u16,
    pub examined: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiquidationResult {
    pub result: LiqResult,
    pub mode: Mode,
    pub takeover_predicate: u8,
    pub paired_lots: u64,
    pub book_lots: u64,
    pub lots_after: I256,
    pub cutoff: u64,
    pub reason: RejectCode,
}

fn u64_of(v: U256) -> R<u64> {
    u64::try_from(v).map_err(|_| RiskError::Arith)
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ FloorLifecycle

    /// `floorSweep(maxAccounts)` (permissionless): begins at T - 12h, visits at most
    /// `max_accounts` frozen participants per call, and is abandoned by the halt.
    pub fn floor_sweep(&mut self, max_accounts: u64) -> R<u8> {
        if max_accounts == 0 || max_accounts > MAX_FLOOR_BATCH {
            return Err(RiskError::BadWorkBudget);
        }
        let c = self.pricing_context()?;
        if c.halted {
            if self.m.risk.floor_status == FLOOR_SWEEPING {
                self.m.risk.floor_status = FLOOR_ABANDONED_BY_HALT;
            }
            return Ok(self.emit_floor_progress());
        }
        if !c.funding_frozen {
            return Err(RiskError::FloorNotActive);
        }
        if self.m.risk.floor_status == FLOOR_RECONCILED {
            return Ok(FLOOR_RECONCILED);
        }
        self.risk_begin_action()?; // also invalidates orders once at the floor
        if self.m.risk.floor_status == FLOOR_NOT_STARTED {
            let count = self.acct_floor_begin()?;
            let r = &mut self.m.risk;
            r.floor_count = count;
            r.floor_generation = r.floor_generation.ck_add(1)?;
            r.floor_status = FLOOR_SWEEPING;
        }
        let (jp, taken) = self.acct_floor_page(max_accounts)?;
        let r = &mut self.m.risk;
        r.floor_cursor = jp.cursor;
        r.floor_takeovers = r.floor_takeovers.ck_add(taken)?;
        if jp.done {
            r.floor_status = FLOOR_RECONCILED;
        }
        Ok(self.emit_floor_progress())
    }

    fn emit_floor_progress(&mut self) -> u8 {
        let r = &self.m.risk;
        let status = r.floor_status;
        let e = Event::FloorSweepProgress {
            generation: r.floor_generation,
            cursor: r.floor_cursor,
            count: r.floor_count,
            takeovers: r.floor_takeovers,
            status,
        };
        self.host.emit(e);
        status
    }

    /// `floorReconciled()`.
    pub fn floor_reconciled(&self) -> bool {
        self.m.risk.floor_status == FLOOR_RECONCILED
    }

    // ------------------------------------------------------------------ LiquidationEligibility

    /// `_eligibility` of an already-touched account at the frozen context.
    pub fn eligibility(&self, trader: u32, c: &RiskContext) -> R<Eligibility> {
        let a = self.acct_account(trader);
        let (e0, e1) = margin::endpoints(a.cash_q, a.lots)?;
        let price_fresh = Self::mark_liquidation_allowed(c);
        let (mut em, mut mm, mut im, mut below_mm) = (I256::ZERO, U256::ZERO, U256::ZERO, false);
        if price_fresh && a.lots != I256::ZERO {
            let h = self.health(trader, c)?.unwrap_or_default();
            (em, mm, im) = (h.mark_equity_q, h.mm_q, h.im_q);
            below_mm = matches!(h.status, Status::BelowMm | Status::Nonpositive);
        } else if price_fresh {
            em = a.cash_q;
        }
        let grace_expired = self.grace_expired(trader, c, below_mm)?;
        let mut mode = lm::eligibility(
            price_fresh,
            c.legacy_takeover_window,
            grace_expired,
            e0,
            e1,
            em,
            mm,
            im,
        );
        let mut predicate = 0;
        if mode == Mode::Takeover {
            predicate = if c.legacy_takeover_window && (e0 < I256::ZERO || e1 < I256::ZERO) {
                PRED_FLOOR_DEFICIT
            } else if e0 <= I256::ZERO && e1 <= I256::ZERO {
                PRED_BOTH_ENDPOINTS
            } else {
                PRED_FRESH_NONPOSITIVE
            };
        }
        if a.lots == I256::ZERO && mode == Mode::Reduce {
            mode = Mode::None; // nothing to reduce
        }
        Ok(Eligibility {
            mode,
            takeover_predicate: predicate,
            price_fresh,
            grace_expired,
            e0_q: e0,
            e1_q: e1,
            em_q: em,
            mm_q: mm,
            im_q: im,
        })
    }

    /// `_reduced`: one side after closing `n` lots at `tick`, with the fee the predicate allows.
    pub fn reduced(&self, cash_q: I256, lots: I256, n: u64, tick: u16, c: &RiskContext) -> R<Leg> {
        let before = self.snap_at(cash_q, lots, c)?;
        let nn = I256::from(n);
        let d_lots = if lots > I256::ZERO {
            I256::ZERO.ck_sub(nn)?
        } else {
            nn
        };
        let notional = signed(U256::from(n).ck_mul(U256::from(tick))?.ck_mul(Q)?)?;
        let cash_no_fee = if lots > I256::ZERO {
            cash_q.ck_add(notional)?
        } else {
            cash_q.ck_sub(notional)?
        };
        let after_lots = lots.ck_add(d_lots)?;
        let no_fee = self.snap_at(cash_no_fee, after_lots, c)?;
        let threshold = lm::threshold_q(no_fee.mm_q, before.em_q, before.mm_q)?;
        let fee = lm::fee_allowed_q(U256::from(n), &before, &no_fee, threshold)?;
        let cash_after = cash_no_fee.ck_sub(signed(fee)?)?;
        Ok(Leg {
            before,
            after_fee: self.snap_at(cash_after, after_lots, c)?,
            fee,
            d_cash: cash_after.ck_sub(cash_q)?,
            d_lots,
        })
    }

    /// `_pairReduce`: one explicitly supplied opposite partner; both rechecked; posted once or
    /// skipped with a reason.
    pub fn pair_reduce(
        &mut self,
        target: u32,
        partner: u32,
        max_lots: u64,
        c: &RiskContext,
        keeper: &Addr,
    ) -> R<PairResult> {
        let mut r = PairResult {
            executed: false,
            reason: RejectCode::None,
            lots: 0,
            tick: lm::pair_tick(c.mark_wad)?,
            fee_target_q: U256::ZERO,
            fee_partner_q: U256::ZERO,
        };
        if partner == 0 || partner == target || !Self::mark_liquidation_allowed(c) {
            return Ok(self.skip(target, partner, r, RejectCode::BadStage));
        }
        self.touch(partner)?;
        let ta = self.acct_account(target);
        let pa = self.acct_account(partner);
        if ta.lots == I256::ZERO
            || pa.lots == I256::ZERO
            || (ta.lots > I256::ZERO) == (pa.lots > I256::ZERO)
        {
            return Ok(self.skip(target, partner, r, RejectCode::NoReduciblePosition));
        }
        if self.eligibility(partner, c)?.mode != Mode::Reduce {
            return Ok(self.skip(target, partner, r, RejectCode::MakerBelowMm));
        }
        let n = U256::from(max_lots).min(abs(ta.lots)).min(abs(pa.lots));
        let n = u64_of(n)?;
        if n == 0 {
            return Ok(self.skip(target, partner, r, RejectCode::BelowMinSize));
        }
        let t = self.reduced(ta.cash_q, ta.lots, n, r.tick, c)?;
        let p = self.reduced(pa.cash_q, pa.lots, n, r.tick, c)?;
        (r.fee_target_q, r.fee_partner_q) = (t.fee, p.fee);
        if !self.pair_checks(target, partner, &t, &p)? {
            return Ok(self.skip(target, partner, r, RejectCode::TakerCapacity));
        }
        self.res_cancel_all(partner)?;
        // The target is the taker: it sells when long and buys when short.
        let charged = self.acct_post_pair_liquidation(
            &FillDelta {
                maker: partner,
                taker: target,
                taker_buys: ta.lots < I256::ZERO,
                lots: n,
                tick: r.tick,
                maker_fee_q: r.fee_partner_q,
                taker_fee_q: r.fee_target_q,
            },
            keeper,
        )?;
        // Accounting charges both sides or neither; report what was actually charged.
        if charged == U256::ZERO {
            (r.fee_target_q, r.fee_partner_q) = (U256::ZERO, U256::ZERO);
        } else {
            let half = charged.ck_div(U256::new(2))?;
            (r.fee_target_q, r.fee_partner_q) = (half, charged.ck_sub(half)?);
        }
        r.executed = true;
        r.lots = n;
        self.host.emit(Event::PairReduction {
            target,
            partner,
            lots: n,
            tick: r.tick,
            fee_target_q: r.fee_target_q,
            fee_partner_q: r.fee_partner_q,
        });
        Ok(r)
    }

    /// `_pairChecks`.
    fn pair_checks(&self, target: u32, partner: u32, t: &Leg, p: &Leg) -> R<bool> {
        if !lm::allowed_reduction(&t.before, &t.after_fee)?
            || !lm::allowed_reduction(&p.before, &p.after_fee)?
        {
            return Ok(false);
        }
        let none = OrderSums::default();
        Ok(self
            .acct_coverage(target, &none, t.d_cash, t.d_lots)?
            .market_ok
            && self
                .acct_coverage(partner, &none, p.d_cash, p.d_lots)?
                .market_ok)
    }

    fn skip(
        &mut self,
        target: u32,
        partner: u32,
        mut r: PairResult,
        why: RejectCode,
    ) -> PairResult {
        r.reason = why;
        self.host.emit(Event::PairSkipped {
            target,
            partner,
            reason: why as u8,
        });
        r
    }

    // ------------------------------------------------------------------ LiquidationBookAdapter

    /// `_forcedFillFee`: only for the target inside its own close, while it still needs more
    /// work; each fill is checked against the allowed-reduction predicate with its fee.
    pub(crate) fn forced_fill_fee(
        &self,
        permit: &TakerPermit,
        maker: &OrderView,
        lots: u64,
    ) -> R<(bool, U256)> {
        if !self.liq.active || permit.trader != self.liq.target {
            return Ok((false, U256::ZERO));
        }
        let c = self.action_ctx()?;
        if self.continuation(permit.trader, &c)? != LiqResult::NeedsMoreWork {
            return Ok((false, U256::ZERO));
        }
        let a = self.acct_account(permit.trader);
        let g = self.reduced(a.cash_q, a.lots, lots, maker.tick, &c)?;
        Ok((lm::allowed_reduction(&g.before, &g.after_fee)?, g.fee))
    }

    /// `_blockRemaining`: this slot's remaining liquidation lots.
    pub fn slot_remaining(&self) -> u64 {
        let cap = self.m.cfg.listing.max_liq_lots_per_slot;
        if self.m.risk.liq_slot != self.slot() {
            return cap;
        }
        cap.saturating_sub(self.m.risk.liq_used_in_slot)
    }

    /// `_bookClose`: one bounded close attempt for an eligible (REDUCE) account whose
    /// commitments were already cancelled.
    pub fn book_close(
        &mut self,
        book: &mut Book<'_>,
        trader: u32,
        max_lots: u64,
        max_examinations: u16,
        c: &RiskContext,
        keeper: &Addr,
    ) -> R<CloseOutcome> {
        eros_math::prof!(b"bookcls");
        let mut o = CloseOutcome {
            result: LiqResult::NotEligible,
            requested_lots: 0,
            closed_lots: 0,
            worst_tick: 0,
            examined: 0,
        };
        let cap = self.m.cfg.listing.max_liq_lots_per_slot;
        let (allowed, disabled) = lm::pacing(
            U256::from(max_lots),
            U256::from(max_examinations),
            cap != 0,
            U256::from(self.slot_remaining()),
        )?;
        if disabled {
            return Ok(self.close_result(trader, o, LiqResult::Disabled));
        }
        let a = self.acct_account(trader);
        if a.lots == I256::ZERO {
            return Ok(self.close_result(trader, o, LiqResult::Done));
        }
        if allowed == U256::ZERO {
            return Ok(self.close_result(trader, o, LiqResult::NeedsMoreWork));
        }
        let n = self.close_size(a.cash_q, a.lots, u64_of(allowed)?, c)?;
        o.worst_tick = self.worst_tick(a.cash_q, a.lots, n, c)?;
        if o.worst_tick == 0 {
            return Ok(self.close_result(trader, o, LiqResult::NeedsMoreWork));
        }
        o.requested_lots = n;
        let req = OrderRequest {
            trader,
            side: if a.lots > I256::ZERO {
                Side::Sell
            } else {
                Side::Buy
            },
            kind: OrderKind::Ioc,
            limit_tick: o.worst_tick,
            requested_lots: n,
            expiry_slot: 0,
            reduce_only: true,
            max_steps: max_examinations,
        };
        self.liq = crate::engine::LiqCtx {
            active: true,
            keeper: *keeper,
            target: trader,
        };
        let slot = self.slot();
        let (closed, examined) = book.place_forced(&req, slot, self).map_err(from_book)?;
        self.liq = crate::engine::LiqCtx::default();
        (o.closed_lots, o.examined) = (closed, examined);
        if self.m.risk.liq_slot != slot {
            self.m.risk.liq_slot = slot;
            self.m.risk.liq_used_in_slot = 0;
        }
        self.m.risk.liq_used_in_slot = self.m.risk.liq_used_in_slot.ck_add(closed)?;
        let next = self.continuation(trader, c)?;
        Ok(self.close_result(trader, o, next))
    }

    /// `_closeSize`: the estimate rounded up, clamped to the budget and |x|.
    #[inline(never)]
    fn close_size(&self, cash_q: I256, lots: I256, allowed: u64, c: &RiskContext) -> R<u64> {
        let m = self.side_margin_at(
            c.economic_time,
            abs(lots),
            lots > I256::ZERO,
            c.mark_wad,
            U256::from(c.secs_to_t),
            U256::from(c.economic_time),
        )?;
        let em = margin::mark_equity_q(cash_q, lots, c.mark_wad)?;
        let (est, _) = lm::size_estimate_lots(
            m.im_q,
            em,
            lots,
            self.m.cfg.params.s_wad.get(),
            self.m.cfg.params.lambda_wad_per_claim.get(),
        )?;
        let size = if est == U256::ZERO { U256::ONE } else { est };
        u64_of(size.min(U256::from(allowed)).min(abs(lots)))
    }

    /// `_worstTick`: the fee-aware bankruptcy tick for closing `n`; 0 if none is feasible.
    fn worst_tick(&self, cash_q: I256, lots: I256, n: u64, c: &RiskContext) -> R<u16> {
        let b = self.snap_at(cash_q, lots, c)?;
        let nn = I256::from(n);
        let remaining = if lots > I256::ZERO {
            lots.ck_sub(nn)?
        } else {
            lots.ck_add(nn)?
        };
        let th = lm::threshold_q(self.snap_at(I256::ZERO, remaining, c)?.mm_q, b.em_q, b.mm_q)?;
        let fee = U256::from(n).ck_mul(lm::FEE_Q_PER_LOT)?;
        Ok(lm::bankruptcy_tick(lots, U256::from(n), cash_q, c.mark_wad, fee, th)?.unwrap_or(0))
    }

    /// `_continuation`: recomputed from accounting's post-fill state.
    pub fn continuation(&self, trader: u32, c: &RiskContext) -> R<LiqResult> {
        let a = self.acct_account(trader);
        if a.lots == I256::ZERO {
            return Ok(LiqResult::Done);
        }
        let h: Health = self.health(trader, c)?.unwrap_or_default();
        Ok(lm::continuation(
            h.status == Status::Healthy,
            a.lots,
            h.mark_equity_q,
        ))
    }

    fn close_result(&mut self, trader: u32, mut o: CloseOutcome, r: LiqResult) -> CloseOutcome {
        o.result = r;
        self.host.emit(Event::BookCloseAttempt {
            trader,
            requested_lots: o.requested_lots,
            closed_lots: o.closed_lots,
            worst_tick: o.worst_tick,
            result: r as u8,
        });
        o
    }

    /// `liquidationBlockBudget()`: (cap, remaining this slot).
    pub fn liquidation_slot_budget(&self) -> (u64, u64) {
        (
            self.m.cfg.listing.max_liq_lots_per_slot,
            self.slot_remaining(),
        )
    }

    // ------------------------------------------------------------------ RiskLiquidation

    /// `liquidate(trader, maxLots, maxExaminations, partner)` by `keeper` (msg.sender).
    pub fn liquidate(
        &mut self,
        book: &mut Book<'_>,
        keeper: &Addr,
        trader: u32,
        max_lots: u64,
        max_examinations: u16,
        partner: u32,
    ) -> R<LiquidationResult> {
        eros_math::prof!(b"liq");
        if max_lots == 0 || max_examinations == 0 || max_examinations > MAX_EXAMINED {
            return Err(RiskError::BadWorkBudget);
        }
        let snap = self.risk_begin_action()?;
        let c = self.action_ctx()?;
        let mut r = LiquidationResult {
            result: LiqResult::NotEligible,
            mode: Mode::None,
            takeover_predicate: 0,
            paired_lots: 0,
            book_lots: 0,
            lots_after: I256::ZERO,
            cutoff: snap.premium_cutoff,
            reason: RejectCode::None,
        };
        if c.halted {
            return Ok(self.out(trader, keeper, r, RejectCode::Halted));
        }
        if self.acct_accounting_state() != AccountingState::Ready {
            return Ok(self.out(trader, keeper, r, RejectCode::BadStage));
        }
        self.touch(trader)?;
        let el = self.eligibility(trader, &c)?;
        r.mode = el.mode;
        if el.mode == Mode::None {
            return Ok(self.out(trader, keeper, r, RejectCode::None)); // no cancel, no reward
        }
        self.res_cancel_all(trader)?; // commitments first, only once eligible
        if el.mode == Mode::Takeover {
            self.liq_takeover(trader, el.takeover_predicate, &snap, &mut r)?;
            return Ok(self.out(trader, keeper, r, RejectCode::None));
        }
        let mut budget = max_lots;
        if partner != 0 {
            let pr = self.pair_reduce(trader, partner, budget, &c, keeper)?;
            r.paired_lots = pr.lots;
            budget = budget.ck_sub(pr.lots)?;
        }
        // A pair that restored health (or flattened the account) ends the call.
        r.result = if r.paired_lots != 0 {
            self.continuation(trader, &c)?
        } else {
            LiqResult::NeedsMoreWork
        };
        if budget != 0 && r.result == LiqResult::NeedsMoreWork {
            let o = self.book_close(book, trader, budget, max_examinations, &c, keeper)?;
            r.book_lots = o.closed_lots;
            r.result = o.result;
        }
        if r.result == LiqResult::TakeoverAuthorized {
            // Fresh mark equity reached <= 0 during the reduction: the terminal takeover.
            self.liq_takeover(trader, PRED_FRESH_NONPOSITIVE, &snap, &mut r)?;
        }
        Ok(self.out(trader, keeper, r, RejectCode::None))
    }

    fn liq_takeover(
        &mut self,
        trader: u32,
        predicate: u8,
        _snap: &RiskSnapshot,
        r: &mut LiquidationResult,
    ) -> R<()> {
        self.acct_takeover(trader)?;
        r.takeover_predicate = predicate;
        r.result = LiqResult::TakeoverAuthorized;
        r.mode = Mode::Takeover;
        Ok(())
    }

    fn out(
        &mut self,
        trader: u32,
        keeper: &Addr,
        mut r: LiquidationResult,
        reason: RejectCode,
    ) -> LiquidationResult {
        r.reason = reason;
        r.lots_after = self.acct_account(trader).lots;
        self.host.emit(Event::LiquidationOutcome {
            trader,
            keeper: *keeper,
            mode: r.mode as u8,
            result: r.result as u8,
            takeover_predicate: r.takeover_predicate,
            paired_lots: r.paired_lots,
            book_lots: r.book_lots,
            cutoff: r.cutoff,
        });
        r
    }
}
