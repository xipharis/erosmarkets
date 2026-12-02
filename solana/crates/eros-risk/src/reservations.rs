//! `OrderRisk` (contracts/src/risk/OrderRisk.sol): generation-scoped order reservations tagged
//! with the full (market, account) order epoch. A stale tag reads as empty and can never subtract
//! a newer reservation; every change replaces the account's contribution through accounting.
//!
//! Not ported: the per-slot `Sidecar` helpers (`_sidecarWrite/_sidecarRead/_sidecarUpdateFee`);
//! nothing in the EVM engine calls them (the book keeps the same fields per order).

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::SumsS;
use eros_math::admission::{self, OrderSums};
use eros_math::U256;

impl<H: Host> Engine<'_, H> {
    /// `_currentTag`: (market order epoch, account order epoch).
    pub fn current_tag(&self, trader: u32) -> (u64, u64) {
        (
            self.m.acct.market_order_epoch,
            self.acct_account(trader).order_epoch,
        )
    }

    /// `_isCurrent`.
    pub fn is_current(&self, trader: u32, m: u64, a: u64) -> bool {
        self.current_tag(trader) == (m, a)
    }

    fn res_row(&self, trader: u32) -> R<usize> {
        self.row_of_id(trader)
    }

    /// `_resSums`: current-epoch reservation sums; a stale stored epoch reads as empty.
    pub fn res_sums(&self, trader: u32) -> OrderSums {
        let Ok(row) = self.res_row(trader) else {
            return OrderSums::default();
        };
        let r = &self.rows[row].risk;
        if !self.is_current(trader, r.res_market_epoch, r.res_account_epoch) {
            return OrderSums::default();
        }
        r.res.get()
    }

    /// `_resSyncEpoch`: clear a stale stored epoch once and replace the contribution.
    pub fn res_sync_epoch(&mut self, trader: u32) -> R<bool> {
        let row = self.res_row(trader)?;
        let (m, a) = self.current_tag(trader);
        let r = &mut self.rows[row].risk;
        if r.res_market_epoch == m && r.res_account_epoch == a {
            return Ok(false);
        }
        r.res = SumsS::default();
        r.res_market_epoch = m;
        r.res_account_epoch = a;
        self.commit(trader, row)?;
        Ok(true)
    }

    /// `_resAdd`: returns the epoch tag the order is admitted under.
    pub fn res_add(
        &mut self,
        trader: u32,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee_cap_q: U256,
    ) -> R<(u64, u64)> {
        self.res_sync_epoch(trader)?;
        let row = self.res_row(trader)?;
        let r = &mut self.rows[row].risk;
        r.res.set(admission::add_order(
            r.res.get(),
            is_bid,
            U256::from(lots),
            tick,
            fee_cap_q,
        )?);
        self.commit(trader, row)?;
        let r = &self.rows[row].risk;
        Ok((r.res_market_epoch, r.res_account_epoch))
    }

    /// `_resRemove`: a no-op (false) when the order's epoch is no longer current.
    #[allow(clippy::too_many_arguments)] // mirrors `_resRemove`
    pub fn res_remove(
        &mut self,
        trader: u32,
        m: u64,
        a: u64,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee_cap_q: U256,
    ) -> R<bool> {
        let row = self.res_row(trader)?;
        let r = &self.rows[row].risk;
        if !self.is_current(trader, m, a) || r.res_market_epoch != m || r.res_account_epoch != a {
            return Ok(false);
        }
        let r = &mut self.rows[row].risk;
        r.res.set(admission::remove_order(
            r.res.get(),
            is_bid,
            U256::from(lots),
            tick,
            fee_cap_q,
        )?);
        self.commit(trader, row)?;
        Ok(true)
    }

    /// `_resConsumeFill`: the filled part of a current-epoch maker reservation.
    pub fn res_consume_fill(
        &mut self,
        trader: u32,
        is_bid: bool,
        tick: u16,
        lots: u64,
        fee_cap_q: U256,
    ) -> R<()> {
        eros_math::prof!(b"rescons");
        let row = self.res_row(trader)?;
        let r = &self.rows[row].risk;
        if !self.is_current(trader, r.res_market_epoch, r.res_account_epoch) {
            return Err(RiskError::StaleEpochMutation);
        }
        let r = &mut self.rows[row].risk;
        r.res.set(admission::remove_order(
            r.res.get(),
            is_bid,
            U256::from(lots),
            tick,
            fee_cap_q,
        )?);
        self.commit(trader, row)
    }

    /// `_resCancelAll`: bump the account order epoch, clear the sums, replace once.
    pub fn res_cancel_all(&mut self, trader: u32) -> R<(u64, u64)> {
        self.acct_bump_account_order_epoch(trader)?;
        self.res_sync_epoch(trader)?;
        let r = &self.rows[self.res_row(trader)?].risk;
        Ok((r.res_market_epoch, r.res_account_epoch))
    }

    /// `_commit`.
    fn commit(&mut self, trader: u32, row: usize) -> R<()> {
        let sums = self.rows[row].risk.res.get();
        self.acct_replace_contribution(trader, &sums)?;
        let r = &self.rows[row].risk;
        let e = Event::ReservationChanged {
            trader,
            bid_lots: sums.bid_lots,
            bid_value_q: sums.bid_value_q,
            ask_lots: sums.ask_lots,
            ask_value_q: sums.ask_value_q,
            fee_cap_q: sums.fee_cap_q,
            market_epoch: r.res_market_epoch,
            account_epoch: r.res_account_epoch,
        };
        self.host.emit(e);
        Ok(())
    }
}
