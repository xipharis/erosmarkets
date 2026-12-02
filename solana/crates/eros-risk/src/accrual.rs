//! Person A's posting layer, part 2: `FundingAccounting`, `PremiumAccounting`, `AccountSync` and
//! the port-free half of `EpochRollover` (contracts/src/risk/). `_beginRollover` needs the
//! context port and lives with `ClearingCore` in `clearing`.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{flag, on, OrdersS};
use eros_math::funding::{self, Delta, Segment, Tariff};
use eros_math::ledger::{self, Orders, Value};
use eros_math::num::{abs, cash, min_u, positive, signed, Ck, WAD};
use eros_math::types::AccountingState;
use eros_math::{I256, U256};

/// `scheduledT - 12 hours`: funding never accrues past the backing floor.
pub const FLOOR_SECS: u64 = 43_200;
/// Premium surcharge window after a segment restart that raised a principal deficit.
pub const SURCHARGE_SECS: u64 = 6 * 3600;
const HOUR: u64 = 3600;

/// `FundingAccounting.FundingStep`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FundingStep {
    pub delta: Delta,
    pub stops: bool,
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ FundingAccounting

    /// `_fundingStep`: the next advance from the current state (previews read it unposted).
    pub fn funding_step(&self, until: u64, fresh_through: u64) -> R<FundingStep> {
        let s = &self.m.acct;
        let mut cutoff = until;
        if cutoff > s.epoch.end {
            cutoff = s.epoch.end;
        }
        if cutoff > fresh_through {
            cutoff = fresh_through;
        }
        let floor_time = s.scheduled_t.ck_sub(FLOOR_SECS)?;
        if cutoff > floor_time {
            cutoff = floor_time;
        }
        if cutoff < s.epoch.last {
            cutoff = s.epoch.last;
        }
        let delta = funding::advance(
            cutoff.ck_sub(s.epoch.last)?,
            s.epoch.rate.get(),
            s.oi_all_lots.get(),
            s.reserve.lots.get(),
            s.funding_budget_q.get(),
        )?;
        let stops =
            delta.stopped || cutoff < until || cutoff == s.epoch.end || cutoff == floor_time;
        Ok(FundingStep { delta, stops })
    }

    /// `_advanceFunding`.
    pub fn advance_funding(&mut self, until: u64, fresh_through: u64) -> R<()> {
        eros_math::prof!(b"advfund");
        if on(self.m.acct.epoch.stopped) {
            return Ok(());
        }
        let FundingStep { delta: d, stops } = self.funding_step(until, fresh_through)?;
        let s = &mut self.m.acct;
        s.epoch.last = s.epoch.last.ck_add(d.seconds_accrued)?;
        s.funding_f_q.set(s.funding_f_q.get().ck_add(d.index_q)?);
        s.funding_budget_q
            .set(s.funding_budget_q.get().ck_sub(d.flow_q)?);
        s.funding_cushion_q
            .set(s.funding_cushion_q.get().ck_add(d.trader_payer_q)?);
        s.reserve
            .cash_q
            .set(cash(s.reserve.cash_q.get().ck_sub(d.reserve_payment_q)?)?);
        s.funding_clearing_q
            .set(s.funding_clearing_q.get().ck_add(d.reserve_payment_q)?);
        if stops {
            s.epoch.stopped = 1;
            s.epoch.stop = s.epoch.last;
        }
        self.assert_coverage()?;
        let s = &self.m.acct;
        let e = Event::FundingAdvanced {
            funding_f_q: s.funding_f_q.get(),
            flow_q: d.flow_q,
            reserve_payment_q: d.reserve_payment_q,
            cutoff: s.epoch.last,
            stopped: on(s.epoch.stopped),
        };
        self.host.emit(e);
        Ok(())
    }

    // ------------------------------------------------------------------ PremiumAccounting

    /// `_segmentStartOf`.
    pub fn segment_start_of(&self, i: usize) -> u64 {
        let start = self.acct(i).segment_start;
        let epoch_start = self.m.acct.epoch.start;
        if start < epoch_start {
            epoch_start
        } else {
            start
        }
    }

    /// `_premiumTotal`.
    pub fn premium_total(&self, i: usize, until: u64) -> R<U256> {
        self.premium_total_at(i, until, self.m.acct.epoch.stop)
    }

    /// `_premiumTotalAt`: cumulative segment premium with an explicit funding stop.
    pub fn premium_total_at(&self, i: usize, until: u64, funding_stop: u64) -> R<U256> {
        let start = self.segment_start_of(i);
        if until <= start {
            return Ok(U256::ZERO);
        }
        let a = self.acct(i);
        let seg = Segment {
            principal_cash_q: a.segment_cash.get(),
            lots: a.value.lots.get(),
            rate_q_per_lot_sec: self.m.acct.epoch.rate.get(),
            start,
            funding_stop,
            surcharge_until: a.surcharge_until,
        };
        let tariff: Tariff = self.m.acct.tariff.get();
        Ok(funding::cumulative(&seg, &tariff, until)?)
    }

    /// `_postPremium`: charge the premium accrued since the last posting to the reserve.
    pub fn post_premium(&mut self, i: usize, until: u64) -> R<U256> {
        let total = self.premium_total(i, until)?;
        let a = self.acct_mut(i);
        let charge = total.ck_sub(a.segment_posted.get())?;
        a.segment_posted.set(total);
        a.premium_paid.set(a.premium_paid.get().ck_add(charge)?);
        a.value
            .cash_q
            .set(cash(a.value.cash_q.get().ck_sub(signed(charge)?)?)?);
        let r = &mut self.m.acct.reserve;
        r.cash_q.set(cash(r.cash_q.get().ck_add(signed(charge)?)?)?);
        Ok(charge)
    }

    /// `_principalDeficits`: endpoint deficits of cash before this segment's premium, no orders.
    pub fn principal_deficits(&self, i: usize) -> R<(U256, U256)> {
        eros_math::prof!(b"prindef");
        let a = self.acct(i);
        let v = Value {
            lots: a.value.lots.get(),
            cash_q: a.value.cash_q.get().ck_add(signed(a.premium_paid.get())?)?,
        };
        Ok(ledger::deficits(&v, &Orders::default())?)
    }

    /// `_restartSegment`: a change that raised a principal deficit earns a 6 h surcharge.
    pub fn restart_segment(&mut self, i: usize, at: u64, before0: U256, before1: U256) -> R<()> {
        eros_math::prof!(b"restart");
        let (after0, after1) = self.principal_deficits(i)?;
        let a = self.acct_mut(i);
        if after0 > before0 || after1 > before1 {
            a.surcharge_until = at.ck_add(SURCHARGE_SECS)?;
        }
        a.segment_cash.set(cash(
            a.value.cash_q.get().ck_add(signed(a.premium_paid.get())?)?,
        )?);
        a.segment_start = at;
        a.segment_posted.set(U256::ZERO);
        Ok(())
    }

    // ------------------------------------------------------------------ AccountSync

    /// `_fundingPayment`: x * (F - checkpoint); positive means the account pays.
    pub fn funding_payment(&self, i: usize, funding_index: I256) -> R<I256> {
        let a = self.acct(i);
        Ok(I256::from(a.value.lots.get())
            .ck_mul(funding_index.ck_sub(a.funding_checkpoint.get())?)?)
    }

    /// `_projectedTouch`: the funding and premium a touch at `until` would post (views only).
    pub fn projected_touch(
        &self,
        i: usize,
        funding_index: I256,
        funding_stop: u64,
        until: u64,
    ) -> R<(I256, U256)> {
        let funding_q = self.funding_payment(i, funding_index)?;
        if until <= self.acct(i).last_touched_at || until <= self.segment_start_of(i) {
            return Ok((funding_q, U256::ZERO));
        }
        let premium = self
            .premium_total_at(i, until, funding_stop)?
            .ck_sub(self.acct(i).segment_posted.get())?;
        Ok((funding_q, premium))
    }

    /// `_touch`: settle funding and premium at `until`, and drop reservations of an old market
    /// order epoch.
    pub fn touch_acct(&mut self, i: usize, until: u64) -> R<()> {
        eros_math::prof!(b"touchac");
        if !on(self.acct(i).registered) {
            return Err(RiskError::BadState);
        }
        let funding_f = self.m.acct.funding_f_q.get();
        let payment = self.funding_payment(i, funding_f)?;
        let a = self.acct_mut(i);
        a.value
            .cash_q
            .set(cash(a.value.cash_q.get().ck_sub(payment)?)?);
        a.funding_checkpoint.set(funding_f);
        let s = &mut self.m.acct;
        s.funding_clearing_q
            .set(s.funding_clearing_q.get().ck_add(payment)?);
        s.funding_cushion_q
            .set(s.funding_cushion_q.get().ck_sub(positive(payment))?);
        let last = self.acct(i).last_touched_at;
        if until < last {
            return Err(RiskError::Stale);
        }
        let premium = if until == last {
            U256::ZERO
        } else {
            self.post_premium(i, until)?
        };
        let market_epoch = self.m.acct.market_order_epoch;
        let a = self.acct_mut(i);
        a.last_touched_at = until;
        if a.reservation_market_epoch != market_epoch {
            a.orders = OrdersS::default();
            a.reservation_market_epoch = market_epoch;
            a.order_epoch = a.order_epoch.ck_add(1)?;
        }
        self.replace_deficits(i)?;
        self.publish_account(i);
        let owner = self.acct(i).owner;
        self.host.emit(Event::AccountSynced {
            owner,
            funding_payment_q: payment,
            premium_q: premium,
            cutoff: until,
        });
        Ok(())
    }

    // ------------------------------------------------------------------ EpochRollover

    /// `_openEpoch`: hourly epochs ending on the hour (or at T), with a funding budget only when
    /// funding can run for the whole epoch.
    pub fn open_epoch(&mut self, rate: I256, next: Tariff, fresh_through: u64) -> R<()> {
        let s = &self.m.acct;
        if s.funding_clearing_q.get() != I256::ZERO
            || s.funding_cushion_q.get() != U256::ZERO
            || on(s.halted)
            || s.work() != AccountingState::Ready
        {
            return Err(RiskError::BadState);
        }
        if rate != I256::ZERO && !on(s.funding_feature_enabled) {
            return Err(RiskError::Rejected);
        }
        if abs(rate) > WAD
            || next.hazard0_wad_per_day > WAD
            || next.hazard1_wad_per_day > WAD
            || next.load_wad > WAD
        {
            return Err(RiskError::BadUnits);
        }
        let now = self.clock();
        let t = s.scheduled_t;
        if now >= t {
            return Err(RiskError::BadState);
        }
        let mut end = (now / HOUR).ck_add(1)?.ck_mul(HOUR)?;
        if end > t {
            end = t;
        }
        self.m.acct.funding_budget_q.set(U256::ZERO);
        let (s0, s1) = self.coverage_slacks()?;
        let slack = min_u(positive(s0), positive(s1));
        let s = &mut self.m.acct;
        let oi = s.oi_all_lots.get();
        let disabled = oi == U256::ZERO
            || rate == I256::ZERO
            || now >= t.ck_sub(FLOOR_SECS)?
            || fresh_through < now;
        if !disabled {
            s.funding_budget_q
                .set(funding::authorization(oi, rate, end.ck_sub(now)?, slack)?);
        }
        let id = s.epoch.id.ck_add(1)?;
        s.epoch.id = id;
        s.epoch.start = now;
        s.epoch.end = end;
        s.epoch.last = now;
        s.epoch.stop = if disabled { now } else { end };
        s.epoch.rate.set(rate);
        s.epoch.stopped = flag(disabled);
        s.tariff.set(next);
        let budget = s.funding_budget_q.get();
        self.host.emit(Event::EpochOpened {
            epoch: id,
            start: now,
            end,
            rate_q_per_lot_sec: rate,
            budget_q: budget,
        });
        self.assert_coverage()
    }

    /// `_rollPage`: touch up to `maximum` frozen participants at the rollover cutoff and restart
    /// their premium segments.
    pub fn roll_page(&mut self, maximum: u8) -> R<bool> {
        if self.m.acct.work() != AccountingState::RolloverSweep || maximum == 0 || maximum > 32 {
            return Err(RiskError::BadState);
        }
        let s = &self.m.acct;
        let end = s.cursor.ck_add(u64::from(maximum))?.min(s.sweep_count);
        while self.m.acct.cursor < end {
            let i = usize::try_from(self.m.acct.cursor).map_err(|_| RiskError::Arith)?;
            self.m.acct.cursor = self.m.acct.cursor.ck_add(1)?;
            let cutoff = self.m.acct.sweep_cutoff;
            self.touch_acct(i, cutoff)?;
            let a = self.acct_mut(i);
            a.premium_paid.set(U256::ZERO);
            a.segment_posted.set(U256::ZERO);
            a.segment_cash = a.value.cash_q;
            a.segment_start = 0;
        }
        let s = &self.m.acct;
        let complete = s.cursor == s.sweep_count;
        if complete
            && (s.funding_clearing_q.get() != I256::ZERO || s.funding_cushion_q.get() != U256::ZERO)
        {
            return Err(RiskError::BadState);
        }
        self.assert_coverage()?;
        let s = &self.m.acct;
        let e = Event::SweepProgress {
            kind: s.work,
            generation: s.generation,
            cursor: s.cursor,
            count: s.sweep_count,
        };
        self.host.emit(e);
        Ok(complete)
    }

    /// `_finishRollover`.
    pub fn finish_rollover_acct(&mut self, rate: I256, next: Tariff, fresh_through: u64) -> R<()> {
        let s = &self.m.acct;
        if s.work() != AccountingState::RolloverSweep || s.cursor != s.sweep_count {
            return Err(RiskError::BadState);
        }
        self.m.acct.set_work(AccountingState::Ready);
        self.open_epoch(rate, next, fresh_through)
    }
}
