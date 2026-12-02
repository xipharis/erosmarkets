//! `OrderAdmission` (contracts/src/risk/OrderAdmission.sol): all-prefix taker permits with a
//! bounded halving search (SD-03a), maker readmission at the current mark, voluntary-reduction
//! checks and the two-sided fill preflight. Decisions are views over the frozen context and the
//! accounting port, so previews run the same code as execution.

use crate::context::RiskContext;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::host::Host;
use eros_math::admission::{self as oa, Account, CoverageInput, OrderSums, Pricing};
use eros_math::lifecycle::Admission;
use eros_math::liquidation::{self as lm, Snap};
use eros_math::margin::{self, Status};
use eros_math::num::{abs, signed, Ck, Q};
use eros_math::types::{AccountingState, AdmissionMode, RejectCode, Stage};
use eros_math::{I256, U256};

const WAD_PER_TICK: U256 = U256::new(1_000_000_000_000_000);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakerInput {
    pub trader: u32,
    pub is_bid: bool,
    pub limit_tick: u16,
    pub requested_lots: u64,
    pub reduce_only: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakerDecision {
    pub cap_lots: u64,
    pub fee_cap_q: U256,
    pub mode: AdmissionMode,
    pub reason: RejectCode,
    pub reduce_version: u64,
    pub steps: u64,
}

impl Default for TakerDecision {
    fn default() -> Self {
        Self {
            cap_lots: 0,
            fee_cap_q: U256::ZERO,
            mode: AdmissionMode::Normal,
            reason: RejectCode::None,
            reduce_version: 0,
            steps: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakerDecision {
    pub prune: bool,
    /// Account-specific risk failure: invalidate every resting commitment.
    pub cancel_all: bool,
    /// Reduce-only exhausted after this fill.
    pub remove_remainder: bool,
    pub reason: RejectCode,
    pub allowed_lots: u64,
}

impl MakerDecision {
    fn prune(reason: RejectCode, cancel_all: bool) -> Self {
        Self {
            prune: true,
            cancel_all,
            remove_remainder: false,
            reason,
            allowed_lots: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MakerInput {
    pub owner: u32,
    pub is_bid: bool,
    pub market_epoch: u64,
    pub account_epoch: u64,
    pub reduce_only: bool,
    pub reduce_version: u64,
    pub proposed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillPlan {
    pub taker: u32,
    pub maker: u32,
    pub taker_buys: bool,
    pub maker_tick: u16,
    pub lots: u64,
    pub taker_fee_q: U256,
    pub maker_fee_q: U256,
    /// Taker worst limit (the permit's reservation tick).
    pub permit_tick: u16,
    pub taker_permit_fee_used_q: U256,
    pub maker_fee_cap_used_q: U256,
}

/// `_pricing(c)`.
pub fn pricing_of(c: &RiskContext) -> Pricing {
    Pricing {
        q_wad: c.mark_wad,
        secs_to_t: U256::from(c.secs_to_t),
        now_ts: U256::from(c.economic_time),
    }
}

/// `_backedOnly`: only exactly backed commitments may be admitted now.
pub fn backed_only(c: &RiskContext) -> bool {
    c.admission != Admission::Leveraged || c.full_backing_by_time
}

fn notional_q(lots: u64, tick: u16) -> R<U256> {
    Ok(U256::from(lots).ck_mul(U256::from(tick))?.ck_mul(Q)?)
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ fee hooks

    /// `_feeCapQ(lots, tick)`: zero in the initial profile.
    pub fn fee_cap_q(&self, lots: u64, tick: u16) -> R<U256> {
        Ok(notional_q(lots, tick)?
            .ck_div(Q)?
            .ck_mul(self.m.cfg.taker_fee_wad.get())?)
    }

    /// `_tradeFeeQ(lots, tick, isMaker)`: zero in the initial profile; makers never pay.
    pub fn trade_fee_q(&self, lots: u64, tick: u16, is_maker: bool) -> R<U256> {
        if is_maker {
            return Ok(U256::ZERO);
        }
        self.fee_cap_q(lots, tick)
    }

    // ------------------------------------------------------------------ helpers

    /// `_account(trader, at)`: cash and position as a touch at `at` would leave them.
    pub fn oa_account(&self, trader: u32, at: u64) -> R<Account> {
        let a = self.acct_preview_account(trader, at)?;
        Ok(Account {
            cash_q: a.cash_q,
            lots: a.lots,
        })
    }

    /// `_withExtra`: resting + permit + a candidate.
    pub fn with_extra(
        &self,
        trader: u32,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee: U256,
    ) -> R<OrderSums> {
        eros_math::prof!(b"withx");
        let s = self.combined(trader)?;
        if lots == 0 {
            return Ok(s);
        }
        Ok(oa::add_order(s, is_bid, U256::from(lots), tick, fee)?)
    }

    fn permit_of(&self, trader: u32) -> R<OrderSums> {
        Ok(self.rows[self.row_of_id(trader)?].risk.permit.get())
    }

    /// `_combined`: current-epoch resting sums plus the running taker permit.
    pub fn combined(&self, trader: u32) -> R<OrderSums> {
        eros_math::prof!(b"combined");
        let mut s = self.res_sums(trader);
        let p = self.permit_of(trader)?;
        if p.bid_lots != 0 {
            s.bid_lots = s.bid_lots.ck_add(p.bid_lots)?;
            s.bid_value_q = s.bid_value_q.ck_add(p.bid_value_q)?;
            if p.max_bid_tick > s.max_bid_tick {
                s.max_bid_tick = p.max_bid_tick;
            }
        }
        if p.ask_lots != 0 {
            s.ask_lots = s.ask_lots.ck_add(p.ask_lots)?;
            s.ask_value_q = s.ask_value_q.ck_add(p.ask_value_q)?;
            if p.min_ask_tick < s.min_ask_tick {
                s.min_ask_tick = p.min_ask_tick;
            }
        }
        s.fee_cap_q = s.fee_cap_q.ck_add(p.fee_cap_q)?;
        Ok(s)
    }

    // ------------------------------------------------------------------ gates

    /// `_gate`: checks shared by takers and rests.
    pub fn gate(&self, c: &RiskContext, t: &TakerInput) -> RejectCode {
        let l = &self.m.cfg.listing;
        if c.halted || c.stage == Stage::Halted || c.stage == Stage::ClaimsReady {
            return RejectCode::Halted;
        }
        if self.acct_accounting_state() != AccountingState::Ready {
            return RejectCode::BadStage;
        }
        if c.stage == Stage::ReduceOnly && !t.reduce_only {
            return RejectCode::BadStage;
        }
        if !(1..=999).contains(&t.limit_tick) {
            return RejectCode::InvalidPriceOrSize;
        }
        if t.requested_lots < l.min_order_lots {
            return RejectCode::BelowMinSize;
        }
        if t.requested_lots > l.max_order_lots {
            return RejectCode::InvalidPriceOrSize;
        }
        if c.admission == Admission::None {
            return RejectCode::InvalidPriceOrSize;
        }
        RejectCode::None
    }

    // ------------------------------------------------------------------ taker

    /// `_takerDecision`.
    pub fn taker_decision(&self, c: &RiskContext, t: &TakerInput) -> R<TakerDecision> {
        eros_math::prof!(b"tkdec");
        let mut d = TakerDecision {
            reason: self.gate(c, t),
            ..TakerDecision::default()
        };
        if d.reason != RejectCode::None {
            return Ok(d);
        }
        let acct = self.acct_preview_account(t.trader, c.economic_time)?;
        let mut want = t.requested_lots;
        if t.reduce_only {
            want = u64::try_from(oa::reduce_only_cap(acct.lots, t.is_bid, U256::from(want)))
                .map_err(|_| RiskError::Arith)?;
            if want == 0 {
                d.reason = RejectCode::NoReduciblePosition;
                return Ok(d);
            }
            d.reduce_version = acct.position_version;
            d.mode = AdmissionMode::VoluntaryReduction;
        }
        if backed_only(c)
            && c.admission == Admission::BackedOnly
            && !t.reduce_only
            && !self.in_band(c, t.limit_tick)?
        {
            d.reason = RejectCode::OutsideBand;
            return Ok(d);
        }
        let (cap, steps, reason) = self.halve(c, t, want)?;
        (d.cap_lots, d.steps, d.reason) = (cap, steps, reason);
        if d.cap_lots != 0 {
            d.fee_cap_q = self.fee_cap_q(d.cap_lots, t.limit_tick)?;
        }
        Ok(d)
    }

    /// `_warmupRestDecision`: FastTestnet BOOTSTRAP before the first INDEX window, the exactly
    /// backed path banded around the warm-up point (POST_ONLY only; it never matches).
    pub fn warmup_rest_decision(&self, c: &RiskContext, t: &TakerInput) -> R<TakerDecision> {
        let warmup = self.warmup_index_point(c)?.is_some();
        if !warmup || t.reduce_only || c.admission != Admission::None {
            return self.taker_decision(c, t);
        }
        let banded = RiskContext {
            admission: Admission::BackedOnly,
            ..*c
        };
        self.taker_decision(&banded, t)
    }

    /// `_inBand`: inside [centre - band, centre + band] around the band reference.
    pub fn in_band(&self, c: &RiskContext, tick: u16) -> R<bool> {
        let Some(centre) = self.band_reference(c)? else {
            return Ok(false);
        };
        let p = U256::from(tick).ck_mul(WAD_PER_TICK)?;
        let band = self.m.risk.bootstrap_band_wad.get();
        Ok(p.ck_add(band)? >= centre && p <= centre.ck_add(band)?)
    }

    /// `_halve`: every returned cap passes the all-prefix predicate with the whole commitment
    /// included. SD-03a/SD-03e: at most `max_halvings` halvings per instruction, shared by every
    /// place of a batch (a single order gets all of them, as before).
    pub fn halve(&self, c: &RiskContext, t: &TakerInput, want: u64) -> R<(u64, u64, RejectCode)> {
        eros_math::prof!(b"halve");
        let min = self.m.cfg.listing.min_order_lots;
        let used = self.halvings_used.get();
        let max_halvings = self.m.cfg.max_halvings.saturating_sub(used);
        let out = self.halve_within(c, t, want, min, max_halvings)?;
        self.halvings_used.set(used.ck_add(out.1)?);
        Ok(out)
    }

    fn halve_within(
        &self,
        c: &RiskContext,
        t: &TakerInput,
        want: u64,
        min: u64,
        max_halvings: u64,
    ) -> R<(u64, u64, RejectCode)> {
        let (mut cap, mut steps) = (want, 0u64);
        let mut reason = RejectCode::BelowMinSize;
        while cap != 0 && cap >= min {
            let (ok, why) = self.admit_with(c, t, cap)?;
            reason = why;
            if ok {
                return Ok((cap, steps, RejectCode::None));
            }
            if steps == max_halvings {
                break;
            }
            cap /= 2;
            steps = steps.ck_add(1)?;
        }
        if reason == RejectCode::None {
            reason = RejectCode::BelowMinSize;
        }
        Ok((0, steps, reason))
    }

    /// `_admitWith`.
    pub fn admit_with(&self, c: &RiskContext, t: &TakerInput, lots: u64) -> R<(bool, RejectCode)> {
        eros_math::prof!(b"admitw");
        let fee = self.fee_cap_q(lots, t.limit_tick)?;
        let trial = self.with_extra(t.trader, t.is_bid, t.limit_tick, lots, fee)?;
        let at = c.economic_time;
        let cov = self.acct_preview_coverage(t.trader, &trial, I256::ZERO, I256::ZERO, at)?;
        if !cov.market_ok {
            return Ok((false, RejectCode::MarketCoverage));
        }
        if t.reduce_only {
            // A reduction never raises either endpoint deficit versus the current commitments.
            let base_sums = self.combined(t.trader)?;
            let base =
                self.acct_preview_coverage(t.trader, &base_sums, I256::ZERO, I256::ZERO, at)?;
            if cov.d0_q <= base.d0_q && cov.d1_q <= base.d1_q {
                return Ok((true, RejectCode::None));
            }
            return Ok((false, RejectCode::TakerCapacity));
        }
        if cov.d0_q > cov.deficit_cap_q || cov.d1_q > cov.deficit_cap_q {
            return Ok((false, RejectCode::AccountDeficitCap));
        }
        if backed_only(c) {
            if cov.d0_q == U256::ZERO && cov.d1_q == U256::ZERO {
                return Ok((true, RejectCode::None));
            }
            return Ok((false, RejectCode::TakerCapacity));
        }
        let p = self.effective_params(at);
        Ok(oa::admit(
            &self.oa_account(t.trader, at)?,
            &trial,
            &pricing_of(c),
            &p.get(),
            &cov,
        )?)
    }

    // ------------------------------------------------------------------ permit bookkeeping

    /// `_permitReserve`.
    pub fn permit_reserve(
        &mut self,
        trader: u32,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee: U256,
    ) -> R<()> {
        let row = self.row_of_id(trader)?;
        let p = &mut self.rows[row].risk.permit;
        p.set(oa::add_order(p.get(), is_bid, U256::from(lots), tick, fee)?);
        let s = self.combined(trader)?;
        self.acct_replace_contribution(trader, &s)
    }

    /// `_permitConsume`.
    pub fn permit_consume(
        &mut self,
        trader: u32,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee: U256,
    ) -> R<()> {
        eros_math::prof!(b"pcons");
        let row = self.row_of_id(trader)?;
        let p = &mut self.rows[row].risk.permit;
        p.set(oa::remove_order(
            p.get(),
            is_bid,
            U256::from(lots),
            tick,
            fee,
        )?);
        Ok(())
    }

    /// `_permitRelease`: `delete _permit[trader]` (all zero), then resting sums only.
    pub fn permit_release(&mut self, trader: u32) -> R<()> {
        let row = self.row_of_id(trader)?;
        self.rows[row].risk.permit = bytemuck::Zeroable::zeroed();
        let s = self.res_sums(trader);
        self.acct_replace_contribution(trader, &s)
    }

    // ------------------------------------------------------------------ maker readmission

    /// `_makerDecision`: re-admit a maker at the current mark after it was touched.
    pub fn maker_decision(&self, c: &RiskContext, mi: &MakerInput) -> R<MakerDecision> {
        eros_math::prof!(b"mkdec");
        if !self.is_current(mi.owner, mi.market_epoch, mi.account_epoch) {
            return Ok(MakerDecision::prune(RejectCode::StaleOrder, false));
        }
        if c.stage == Stage::ReduceOnly && !mi.reduce_only {
            return Ok(MakerDecision::prune(RejectCode::BadStage, false));
        }
        let acct = self.acct_preview_account(mi.owner, c.economic_time)?;
        if mi.reduce_only {
            return reduce_only_maker(acct.lots, acct.position_version, mi);
        }
        let ok = MakerDecision {
            prune: false,
            cancel_all: false,
            remove_remainder: false,
            reason: RejectCode::None,
            allowed_lots: mi.proposed,
        };
        let rest = self.res_sums(mi.owner);
        let mut cov =
            self.acct_preview_coverage(mi.owner, &rest, I256::ZERO, I256::ZERO, c.economic_time)?;
        if backed_only(c) {
            if cov.d0_q != U256::ZERO || cov.d1_q != U256::ZERO {
                return Ok(MakerDecision::prune(RejectCode::MakerBelowIm, true));
            }
            return Ok(ok);
        }
        if self.below_mm(c, acct.cash_q, acct.lots)? {
            return Ok(MakerDecision::prune(RejectCode::MakerBelowMm, true));
        }
        // Only the maker's own margin and per-account cap: a global reserve shortfall is not
        // the maker's fault (the fill preflight stops the taker instead).
        if cov.d0_q > cov.deficit_cap_q || cov.d1_q > cov.deficit_cap_q {
            return Ok(MakerDecision::prune(RejectCode::AccountDeficitCap, true));
        }
        cov.market_ok = true;
        let p = self.effective_params(c.economic_time);
        let (admitted, _) = oa::admit(
            &Account {
                cash_q: acct.cash_q,
                lots: acct.lots,
            },
            &rest,
            &pricing_of(c),
            &p.get(),
            &cov,
        )?;
        if !admitted {
            return Ok(MakerDecision::prune(RejectCode::MakerBelowIm, true));
        }
        Ok(ok)
    }

    /// `_belowMm`.
    pub fn below_mm(&self, c: &RiskContext, cash_q: I256, lots: I256) -> R<bool> {
        if lots == I256::ZERO {
            return Ok(false);
        }
        let m = self.side_margin_at(
            c.economic_time,
            abs(lots),
            lots > I256::ZERO,
            c.mark_wad,
            U256::from(c.secs_to_t),
            U256::from(c.economic_time),
        )?;
        let st = margin::health(cash_q, lots, c.mark_wad, &m)?.status;
        Ok(st == Status::BelowMm || st == Status::Nonpositive)
    }

    /// `_voluntaryReductionAllowed`: smaller, same sign; price-free endpoints without a mark,
    /// otherwise the allowed-reduction predicate.
    pub fn voluntary_reduction_allowed(
        &self,
        trader: u32,
        buys: bool,
        lots: u64,
        tick: u16,
        fee_q: U256,
        c: &RiskContext,
    ) -> R<bool> {
        let before = self.acct_account(trader);
        let n = I256::from(lots);
        let cash_change = signed(notional_q(lots, tick)?)?;
        let cash_after = if buys {
            before.cash_q.ck_sub(cash_change)?
        } else {
            before.cash_q.ck_add(cash_change)?
        }
        .ck_sub(signed(fee_q)?)?;
        let lots_after = if buys {
            before.lots.ck_add(n)?
        } else {
            before.lots.ck_sub(n)?
        };
        if abs(lots_after) >= abs(before.lots) {
            return Ok(false);
        }
        if lots_after != I256::ZERO && (lots_after > I256::ZERO) != (before.lots > I256::ZERO) {
            return Ok(false);
        }
        if !c.mark_ok {
            let (e0, e1) = margin::endpoints(cash_after, lots_after)?;
            return Ok(e0 >= I256::ZERO && e1 >= I256::ZERO);
        }
        Ok(lm::allowed_reduction(
            &self.snap_at(before.cash_q, before.lots, c)?,
            &self.snap_at(cash_after, lots_after, c)?,
        )?)
    }

    /// `_snapAt`.
    pub fn snap_at(&self, cash_q: I256, lots: I256, c: &RiskContext) -> R<Snap> {
        let (e0_q, e1_q) = margin::endpoints(cash_q, lots)?;
        let mut s = Snap {
            x_lots: lots,
            e0_q,
            e1_q,
            em_q: margin::mark_equity_q(cash_q, lots, c.mark_wad)?,
            mm_q: U256::ZERO,
        };
        if lots != I256::ZERO {
            s.mm_q = self
                .side_margin_at(
                    c.economic_time,
                    abs(lots),
                    lots > I256::ZERO,
                    c.mark_wad,
                    U256::from(c.secs_to_t),
                    U256::from(c.economic_time),
                )?
                .mm_q;
        }
        Ok(s)
    }

    // ------------------------------------------------------------------ fill preflight

    /// `_preflight(f, takerReduces, makerReduces)`: (taker within cap, maker within cap, both
    /// reserve inequalities hold) after the candidate fill.
    pub fn preflight(
        &self,
        f: &FillPlan,
        taker_reduces: bool,
        maker_reduces: bool,
    ) -> R<(bool, bool, bool)> {
        eros_math::prof!(b"preflt");
        let notional = signed(notional_q(f.lots, f.maker_tick)?)?;
        let n = I256::from(f.lots);
        let dx = if f.taker_buys {
            n
        } else {
            I256::ZERO.ck_sub(n)?
        };
        let ts = oa::remove_order(
            self.combined(f.taker)?,
            f.taker_buys,
            U256::from(f.lots),
            f.permit_tick,
            f.taker_permit_fee_used_q,
        )?;
        let t_cash = if f.taker_buys {
            I256::ZERO.ck_sub(notional)?
        } else {
            notional
        }
        .ck_sub(signed(f.taker_fee_q)?)?;
        let tc = self.acct_coverage(f.taker, &ts, t_cash, dx)?;
        let ms = oa::remove_order(
            self.res_sums(f.maker),
            !f.taker_buys,
            U256::from(f.lots),
            f.maker_tick,
            f.maker_fee_cap_used_q,
        )?;
        let m_cash = if f.taker_buys {
            notional
        } else {
            I256::ZERO.ck_sub(notional)?
        }
        .ck_sub(signed(f.maker_fee_q)?)?;
        let mc = self.acct_coverage(f.maker, &ms, m_cash, I256::ZERO.ck_sub(dx)?)?;
        let taker_ok =
            self.within_cap_or_reducing(f.taker, &self.combined(f.taker)?, &tc, taker_reduces)?;
        let maker_ok =
            self.within_cap_or_reducing(f.maker, &self.res_sums(f.maker), &mc, maker_reduces)?;
        Ok((taker_ok, maker_ok, tc.market_ok && mc.market_ok))
    }

    fn within_cap_or_reducing(
        &self,
        trader: u32,
        sums: &OrderSums,
        after: &CoverageInput,
        reduces: bool,
    ) -> R<bool> {
        if !reduces {
            return Ok(after.d0_q <= after.deficit_cap_q && after.d1_q <= after.deficit_cap_q);
        }
        let before = self.acct_coverage(trader, sums, I256::ZERO, I256::ZERO)?;
        Ok(after.d0_q <= before.d0_q && after.d1_q <= before.d1_q)
    }
}

/// `_reduceOnlyMaker`.
fn reduce_only_maker(lots: I256, position_version: u64, mi: &MakerInput) -> R<MakerDecision> {
    if mi.reduce_version != position_version {
        return Ok(MakerDecision::prune(RejectCode::StaleOrder, false));
    }
    let cap = u64::try_from(oa::reduce_only_cap(
        lots,
        mi.is_bid,
        U256::from(mi.proposed),
    ))
    .map_err(|_| RiskError::Arith)?;
    if cap == 0 {
        return Ok(MakerDecision::prune(RejectCode::NoReduciblePosition, false));
    }
    Ok(MakerDecision {
        prune: false,
        cancel_all: false,
        remove_remainder: U256::from(cap) == abs(lots),
        reason: RejectCode::None,
        allowed_lots: cap,
    })
}
