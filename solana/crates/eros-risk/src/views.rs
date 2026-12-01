//! `RiskView` (contracts/src/risk/RiskView.sol): the risk, stage, progress and rejection read
//! model. Views recompute from accounting's values and the current context; an unavailable
//! price is flagged, never 0; pending work is reported explicitly.

use crate::engine::Engine;
use crate::error::R;
use crate::hooks::GRACE_SECS;
use crate::host::Host;
use crate::liquidation::FLOOR_RECONCILED;
use crate::pod::on;
use eros_math::admission::OrderSums;
use eros_math::liquidation::Mode;
use eros_math::margin::Status;
use eros_math::types::{AccountingState, PricingMode, Stage};
use eros_math::{I256, U256};

pub const PENDING_FLOOR_SWEEP: u8 = 1;
pub const PENDING_ROLLOVER_SWEEP: u8 = 2;
pub const PENDING_HALT_SWEEP: u8 = 4;
pub const PENDING_EPOCH_OPENING: u8 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountRiskView {
    pub trader: u32,
    pub as_of_time: u64,
    pub stage: Stage,
    pub cash_q: I256,
    pub position_lots: I256,
    pub e0_q: I256,
    pub e1_q: I256,
    pub mark_available: bool,
    /// Meaningful only when `mark_available`.
    pub mark_equity_q: I256,
    pub mm_q: U256,
    pub im_q: U256,
    pub status: Status,
    pub grace_active: bool,
    pub grace_ends_at: u64,
    pub liquidation_mode: Mode,
    pub takeover_predicate: u8,
    pub orders: OrderSums,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketRiskView {
    pub as_of_time: u64,
    pub stage: Stage,
    pub pricing_mode: PricingMode,
    pub accounting_state: AccountingState,
    pub index_available: bool,
    pub index_wad: U256,
    pub mark_available: bool,
    pub mark_wad: U256,
    pub risk_version: u64,
    pub profile_hash: [u8; 32],
    pub secs_to_t: u64,
    pub monitor_restricted: bool,
    pub funding_fresh_through: u64,
    pub floor_status: u8,
    pub floor_cursor: u64,
    pub floor_count: u64,
    pub liquidation_cap_lots: u64,
    pub liquidation_remaining_lots: u64,
    /// Bitmask of `PENDING_*`.
    pub pending_work: u8,
}

impl<H: Host> Engine<'_, H> {
    /// `accountRiskView(trader)`.
    pub fn account_risk_view(&self, trader: u32) -> R<AccountRiskView> {
        let c = self.pricing_context()?;
        let a = self.acct_account(trader);
        let el = self.eligibility(trader, &c)?;
        let mut v = AccountRiskView {
            trader,
            as_of_time: c.economic_time,
            stage: c.stage,
            cash_q: a.cash_q,
            position_lots: a.lots,
            e0_q: el.e0_q,
            e1_q: el.e1_q,
            mark_available: c.mark_ok,
            mark_equity_q: I256::ZERO,
            mm_q: U256::ZERO,
            im_q: U256::ZERO,
            status: Status::Flat,
            grace_active: false,
            grace_ends_at: 0,
            liquidation_mode: el.mode,
            takeover_predicate: el.takeover_predicate,
            orders: self.res_sums(trader),
        };
        if c.mark_ok {
            let h = self.health(trader, &c)?.unwrap_or_default();
            (v.mark_equity_q, v.mm_q, v.im_q, v.status) =
                (h.mark_equity_q, h.mm_q, h.im_q, h.status);
        }
        let g = self.grace(self.row_of_id(trader)?);
        v.grace_active = g.active;
        if g.active {
            let end = g.anchor.saturating_add(GRACE_SECS);
            let floor_at = c.scheduled_t.saturating_sub(43_200);
            v.grace_ends_at = end.min(floor_at);
        }
        Ok(v)
    }

    /// `marketRiskView()`.
    pub fn market_risk_view(&self) -> R<MarketRiskView> {
        let c = self.pricing_context()?;
        let state = self.acct_accounting_state();
        let r = &self.m.risk;
        let mut pending = 0u8;
        if c.funding_frozen && !c.halted && r.floor_status != FLOOR_RECONCILED {
            pending |= PENDING_FLOOR_SWEEP;
        }
        if state == AccountingState::RolloverSweep {
            pending |= PENDING_ROLLOVER_SWEEP;
        }
        if state == AccountingState::HaltSweep {
            pending |= PENDING_HALT_SWEEP;
        }
        if on(r.has_staged_profile) {
            pending |= PENDING_EPOCH_OPENING;
        }
        let (cap, remaining) = self.liquidation_slot_budget();
        Ok(MarketRiskView {
            as_of_time: c.economic_time,
            stage: c.stage,
            pricing_mode: c.pricing_mode,
            accounting_state: state,
            index_available: c.index_ok,
            index_wad: c.index_wad,
            mark_available: c.mark_ok,
            mark_wad: c.mark_wad,
            risk_version: c.risk_version,
            profile_hash: c.profile_hash,
            secs_to_t: c.secs_to_t,
            monitor_restricted: c.monitor_restricted,
            funding_fresh_through: c.funding_fresh_through,
            floor_status: r.floor_status,
            floor_cursor: r.floor_cursor,
            floor_count: r.floor_count,
            liquidation_cap_lots: cap,
            liquidation_remaining_lots: remaining,
            pending_work: pending,
        })
    }
}
