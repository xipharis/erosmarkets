//! Person A's posting layer, part 3: the port-free halves of `TakeoverAccounting`
//! (`_takeoverPosted`), `ClearingCore._cancelReservations`, `FreezeAccounting`,
//! `FloorAccounting._floorPage` and `SnapshotLedger`. The halt itself is constant work; every
//! account visit happens in a bounded page with a cursor.

use crate::accrual::FLOOR_SECS;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, OrdersS, ValueS};
use crate::state::EpochS;
use eros_math::ledger;
use eros_math::num::{positive, signed, Ck};
use eros_math::types::AccountingState;
use eros_math::{I256, U256};

fn positive_lots(n: i128) -> U256 {
    positive(I256::from(n))
}

/// Largest page any sweep accepts (`maximum > 32` reverts).
pub const MAX_PAGE: u8 = 32;

impl<H: Host> Engine<'_, H> {
    /// `_cancelReservations`: drop the account's order aggregates and move it to a new order epoch.
    pub fn cancel_reservations(&mut self, i: usize) -> R<()> {
        let a = self.acct_mut(i);
        a.orders = OrdersS::default();
        a.order_epoch = a.order_epoch.ck_add(1)?;
        self.replace_deficits(i)
    }

    /// `_takeoverPosted`: the reserve absorbs the whole account (position and cash).
    pub fn takeover_posted(&mut self, i: usize, cutoff: u64) -> R<()> {
        let value = self.acct(i).value.get();
        self.cancel_reservations(i)?;
        let s = &self.m.acct;
        let reserve = s.reserve.get();
        let oi = s
            .oi_all_lots
            .get()
            .ck_sub(positive_lots(value.lots).ck_add(positive_lots(reserve.lots))?)?;
        let next = ledger::takeover(&value, &reserve)?;
        let s = &mut self.m.acct;
        s.reserve.set(next);
        s.oi_all_lots.set(oi.ck_add(positive_lots(next.lots))?);
        let a = self.acct_mut(i);
        a.value = ValueS::default();
        a.premium_paid.set(U256::ZERO);
        a.segment_posted.set(U256::ZERO);
        a.segment_cash.set(I256::ZERO);
        a.segment_start = cutoff;
        a.surcharge_until = 0;
        a.position_version = a.position_version.ck_add(1)?;
        self.replace_deficits(i)?;
        self.assert_coverage()?;
        self.publish_account(i);
        let owner = self.acct(i).owner;
        self.host.emit(Event::AccountTakenOver {
            owner,
            lots: value.lots,
            cash_q: value.cash_q,
            cutoff,
        });
        Ok(())
    }

    /// `_freeze`: the one-time economic halt. Only called after the risk layer authenticated it;
    /// no balances can be supplied. Returns false if already halted.
    pub fn freeze(&mut self, halt_at: u64, fresh_through: u64) -> R<bool> {
        let now = self.clock();
        let s = &self.m.acct;
        if on(s.halted) {
            return Ok(false);
        }
        let active = on(s.active);
        if halt_at > now || halt_at > s.scheduled_t || (active && halt_at < s.epoch.start) {
            return Err(RiskError::BadState);
        }
        let cutoff = if active && s.epoch.end < halt_at {
            s.epoch.end
        } else {
            halt_at
        };
        if !active {
            self.m.acct.epoch = EpochS {
                id: 0,
                start: halt_at,
                end: halt_at,
                last: halt_at,
                stop: halt_at,
                stopped: 1,
                ..EpochS::default()
            };
        }
        if cutoff < self.m.acct.epoch.last {
            return Err(RiskError::Stale);
        }
        self.advance_funding(cutoff, fresh_through)?;
        let s = &mut self.m.acct;
        s.halted = 1;
        s.economic_halt_at = halt_at;
        s.halt_recorded_at = now;
        s.accrual_cutoff = cutoff;
        s.oi_halt_lots = s.oi_all_lots;
        s.epoch.stopped = 1;
        if s.epoch.stop > s.epoch.last {
            s.epoch.stop = s.epoch.last;
        }
        s.set_work(AccountingState::HaltSweep);
        s.generation = s.generation.ck_add(1)?;
        self.bump_market_order_epoch()?;
        let s = &mut self.m.acct;
        s.sweep_cutoff = cutoff;
        s.cursor = 0;
        s.sweep_count = s.participant_count;
        let e = Event::EconomicHalt {
            economic_halt_at: halt_at,
            recorded_at: now,
            accrual_cutoff: cutoff,
            oi_halt_lots: s.oi_halt_lots.get(),
        };
        self.host.emit(e);
        Ok(true)
    }

    /// Next participant row of a sweep page, advancing the cursor.
    fn next_in_page(&mut self) -> R<usize> {
        let i = usize::try_from(self.m.acct.cursor).map_err(|_| RiskError::Arith)?;
        self.m.acct.cursor = self.m.acct.cursor.ck_add(1)?;
        Ok(i)
    }

    fn page_end(&self, maximum: u8) -> R<u64> {
        let s = &self.m.acct;
        Ok(s.cursor.ck_add(u64::from(maximum))?.min(s.sweep_count))
    }

    fn emit_sweep(&mut self, kind: AccountingState) {
        let s = &self.m.acct;
        let e = Event::SweepProgress {
            kind: kind as u8,
            generation: s.generation,
            cursor: s.cursor,
            count: s.sweep_count,
        };
        self.host.emit(e);
    }

    /// `_floorPage`: touch at the floor cutoff; any account with a negative endpoint is taken
    /// over (price-free). The last page marks the market reconciled and READY.
    pub fn floor_page(&mut self, maximum: u8) -> R<bool> {
        if self.m.acct.work() != AccountingState::FloorSweep || maximum == 0 || maximum > MAX_PAGE {
            return Err(RiskError::BadState);
        }
        if self.clock() >= self.m.acct.scheduled_t {
            return Err(RiskError::BadState); // the risk layer must materialize the halt instead
        }
        let end = self.page_end(maximum)?;
        while self.m.acct.cursor < end {
            let i = self.next_in_page()?;
            let cutoff = self.m.acct.sweep_cutoff;
            self.touch_acct(i, cutoff)?;
            let (e0, e1) = ledger::endpoints(&self.acct(i).value.get())?;
            if e0 < I256::ZERO || e1 < I256::ZERO {
                self.takeover_posted(i, cutoff)?;
            }
        }
        let s = &mut self.m.acct;
        let complete = s.cursor == s.sweep_count;
        if complete {
            if s.funding_clearing_q.get() != I256::ZERO || s.funding_cushion_q.get() != U256::ZERO {
                return Err(RiskError::BadState);
            }
            s.full_backing_reconciled = 1;
            s.set_work(AccountingState::Ready);
        }
        self.assert_coverage()?;
        self.emit_sweep(AccountingState::FloorSweep);
        Ok(complete)
    }

    /// `_snapshotPage`: freeze each account at the accrual cutoff; the last page checks that
    /// positions net to zero and cash + fees equal the allocation exactly.
    pub fn snapshot_page(&mut self, maximum: u8) -> R<bool> {
        if self.m.acct.work() != AccountingState::HaltSweep || maximum == 0 || maximum > MAX_PAGE {
            return Err(RiskError::BadState);
        }
        if on(self.m.settle.snapshot_complete) {
            return Ok(true);
        }
        let end = self.page_end(maximum)?;
        while self.m.acct.cursor < end {
            let i = self.next_in_page()?;
            let cutoff = self.m.acct.accrual_cutoff;
            self.touch_acct(i, cutoff)?;
            let value = self.acct(i).value;
            self.rows[i].settle.frozen = value;
            let st = &mut self.m.settle;
            st.snapshot_cash_q
                .set(st.snapshot_cash_q.get().ck_add(value.cash_q.get())?);
            st.snapshot_lots.set(
                st.snapshot_lots
                    .get()
                    .ck_add(I256::from(value.lots.get()))?,
            );
        }
        let complete = self.m.acct.cursor == self.m.acct.sweep_count;
        if complete {
            let (s, st) = (&self.m.acct, &self.m.settle);
            if s.funding_clearing_q.get() != I256::ZERO
                || s.funding_cushion_q.get() != U256::ZERO
                || st
                    .snapshot_lots
                    .get()
                    .ck_add(I256::from(s.reserve.lots.get()))?
                    != I256::ZERO
            {
                return Err(RiskError::BadState);
            }
            let fees = s.protocol_fee_q.get().ck_add(s.keeper_payable_q.get())?;
            let total = st
                .snapshot_cash_q
                .get()
                .ck_add(s.reserve.cash_q.get())?
                .ck_add(signed(fees)?)?;
            if total != signed(s.allocation_q.get())? {
                return Err(RiskError::BadState);
            }
            self.assert_coverage()?;
            let s = &self.m.acct;
            let (reserve, alloc) = (s.reserve, s.allocation_q);
            let st = &mut self.m.settle;
            st.frozen_reserve = reserve;
            st.frozen_allocation_q = alloc;
            st.frozen_fee_q.set(fees);
            st.snapshot_complete = 1;
        }
        self.emit_sweep(AccountingState::HaltSweep);
        Ok(complete)
    }
}

/// `scheduledT - 12 hours`.
pub fn floor_time(scheduled_t: u64) -> R<u64> {
    Ok(scheduled_t.ck_sub(FLOOR_SECS)?)
}
