//! The engine over borrowed storage: one `Engine` per instruction.

use crate::error::{RiskError, R};
use crate::host::Host;
use crate::pod::{Addr, ZERO_ADDR};
use crate::state::{AccountS, Market, ObsStore, ReserveVaultS, TraderRow};
use eros_math::num::Ck;

/// Seconds a market must be listed for at least (`end >= block.timestamp + 1 days`).
pub const MIN_HORIZON: u64 = 86_400;
/// Upper bound on the scheduled end at deployment (`end <= block.timestamp + 2588400`).
pub const MAX_HORIZON: u64 = 2_588_400;

pub struct Engine<'a, H: Host> {
    pub m: &'a mut Market,
    /// The trader table; rows `0..participant_count` are registered participants.
    pub rows: &'a mut [TraderRow],
    /// This market's `ReserveVault`.
    pub rv: &'a mut ReserveVaultS,
    /// This market's observation rings.
    pub obs: &'a mut ObsStore,
    pub host: &'a mut H,
    /// The economic time of this instruction (SD-02), fixed for its whole duration like
    /// `block.timestamp`.
    now: u64,
    /// The bridge's per-call posting authorization (EVM transient storage).
    pub(crate) auth: Auth,
    /// BookRiskAdapter `_actionCtx`: the frozen context of the running action.
    pub(crate) ctx: Option<crate::context::RiskContext>,
    /// CU optimisation (technique 1): `_pricingContext` memo, filled at the end of
    /// `risk_begin_action` and emptied by every method that writes one of its inputs (risk,
    /// price, sample and config state, the observation rings). `_pricingContext` is a pure view
    /// of those inputs and of the instruction's fixed clock, so a memo hit equals a fresh
    /// computation; debug builds (every host test) recompute and assert it on each hit.
    pub(crate) pmemo: core::cell::Cell<Option<crate::context::RiskContext>>,
    /// SD-03e: taker-cap halvings already spent in this instruction (a batch's places share
    /// `max_halvings`).
    pub(crate) halvings_used: core::cell::Cell<u64>,
    /// LiquidationBookAdapter `_liqActive/_liqKeeper/_liqTarget` (reset after every close).
    pub(crate) liq: LiqCtx,
    /// Owner -> row hints supplied by the program from its `TraderIndex` accounts, so a lookup
    /// needs no scan of the table. A hint is used only after it is verified against the row.
    hints: [(Addr, u32); MAX_HINTS],
    hint_len: usize,
}

/// Owner -> row hints per instruction.
pub const MAX_HINTS: usize = 4;

/// The forced-reduction grant of one liquidation book close.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiqCtx {
    pub active: bool,
    pub keeper: Addr,
    pub target: u32,
}

pub(crate) const AUTH_NONE: u8 = 0;
pub(crate) const AUTH_TRADE: u8 = 1;
pub(crate) const AUTH_TAKEOVER: u8 = 2;
pub(crate) const AUTH_LIQUIDATION: u8 = 3;

/// `RiskAccountingBridge` `_authKind/_authA/_authB/_authFeeA/_authFeeB`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Auth {
    pub kind: u8,
    pub a: Addr,
    pub b: Addr,
    pub fee_a: eros_math::U256,
    pub fee_b: eros_math::U256,
}

impl<'a, H: Host> Engine<'a, H> {
    /// Opens an instruction. SD-02: `now = max(clock, last_economic_time)`, written back, so a
    /// clock that moves backwards can never reopen a stage or reverse accrual.
    pub fn new(
        m: &'a mut Market,
        rows: &'a mut [TraderRow],
        rv: &'a mut ReserveVaultS,
        obs: &'a mut ObsStore,
        host: &'a mut H,
    ) -> Self {
        let engine = Self::new_view(m, rows, rv, obs, host);
        engine.m.acct.last_economic_time = engine.now;
        engine
    }

    /// Opens a view at the same monotonic economic time without writing it to storage.
    pub fn new_view(
        m: &'a mut Market,
        rows: &'a mut [TraderRow],
        rv: &'a mut ReserveVaultS,
        obs: &'a mut ObsStore,
        host: &'a mut H,
    ) -> Self {
        let now = host.now().max(m.acct.last_economic_time);
        Self {
            m,
            rows,
            rv,
            obs,
            host,
            now,
            auth: Auth::default(),
            ctx: None,
            pmemo: core::cell::Cell::new(None),
            halvings_used: core::cell::Cell::new(0),
            liq: LiqCtx::default(),
            hints: [(ZERO_ADDR, 0); MAX_HINTS],
            hint_len: 0,
        }
    }

    /// Record that `owner` is registered at `row`. Ignored when the hint table is full; a wrong
    /// hint is never used (lookups verify it and fall back to the scan).
    pub fn hint_row(&mut self, owner: &Addr, row: u32) {
        if self.hint_len < MAX_HINTS {
            self.hints[self.hint_len] = (*owner, row);
            self.hint_len = self.hint_len.saturating_add(1);
        }
    }

    /// `_clock()`.
    #[inline]
    pub fn clock(&self) -> u64 {
        self.now
    }

    #[inline]
    pub fn slot(&self) -> u64 {
        self.host.slot()
    }

    /// `RiskStorage` constructor. `end` is the scheduled resolution time T.
    pub fn init_storage(
        &mut self,
        treasury: &Addr,
        end: u64,
        recovery: bool,
        funding: bool,
    ) -> R<()> {
        let now = self.clock();
        if *treasury == ZERO_ADDR
            || end < now.ck_add(MIN_HORIZON)?
            || end > now.ck_add(MAX_HORIZON)?
        {
            return Err(RiskError::BadUnits);
        }
        let a = &mut self.m.acct;
        a.treasury = *treasury;
        a.scheduled_t = end;
        a.recovery_enabled = u8::from(recovery);
        a.funding_feature_enabled = u8::from(funding);
        a.market_order_epoch = 1;
        Ok(())
    }

    /// Number of registered participants (`participants.length`).
    pub fn participant_count(&self) -> usize {
        usize::try_from(self.m.acct.participant_count).unwrap_or(usize::MAX)
    }

    /// `participantId[owner] - 1`: the row of a registered owner. On-chain the `TraderIndex`
    /// PDA supplies the id; this scan is the reference behaviour used by tests.
    pub fn row_of(&self, owner: &Addr) -> Option<usize> {
        let n = self.participant_count();
        for (who, row) in &self.hints[..self.hint_len] {
            let row = *row as usize;
            if who == owner && row < n {
                let a = &self.rows[row].acct;
                if a.registered != 0 && a.owner == *owner {
                    return Some(row);
                }
            }
        }
        self.rows[..n]
            .iter()
            .position(|r| r.acct.registered != 0 && r.acct.owner == *owner)
    }

    #[inline]
    pub fn acct(&self, i: usize) -> &AccountS {
        &self.rows[i].acct
    }

    #[inline]
    pub fn acct_mut(&mut self, i: usize) -> &mut AccountS {
        &mut self.rows[i].acct
    }

    /// `_bumpMarketOrderEpoch`.
    pub fn bump_market_order_epoch(&mut self) -> R<u64> {
        let e = self.m.acct.market_order_epoch.ck_add(1)?;
        self.m.acct.market_order_epoch = e;
        Ok(e)
    }
}
