//! Person A's posting layer, part 4: `AccountingPort`, the `ClearingCore` entry points,
//! `_beginRollover`, `_beginFloor`, `TakeoverAccounting._takeover` and `LiquidationFees`
//! (contracts/src/risk/). Each asks the risk layer (through the bridge's `risk_context` and
//! `risk_accept` ports) before it posts.
//!
//! Not ported (no caller anywhere in the EVM engine): `_setReservations`,
//! `_releaseOldReservation` and `_reserveFill` (the RESERVE_UNWIND path).

use crate::accrual::FLOOR_SECS;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr, ZERO_ADDR};
use eros_math::funding::Tariff;
use eros_math::ledger::{self, Orders, Value};
use eros_math::num::{abs, cash, signed, Ck, Q, WAD};
use eros_math::types::AccountingState;
use eros_math::{I256, U256};

/// `RiskStorage.Context`: A's per-action view of B's context.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub at: u64,
    pub fresh_through: u64,
    pub version: u64,
    pub mark_wad: U256,
    pub mark_available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Trade,
    Release,
    Takeover,
    Liquidation,
    Reservation,
    ReserveUnwind,
}

/// `RiskStorage.Decision`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub kind: ActionKind,
    pub owner: Addr,
    pub counterparty: Addr,
    pub before: Value,
    pub after: Value,
    pub after_orders: Orders,
    pub cutoff: u64,
    pub version: u64,
    pub fees_q: U256,
}

/// `RiskStorage.PairInput` (rows instead of addresses).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairInput {
    pub buyer: usize,
    pub seller: usize,
    pub lots: u64,
    pub tick: u16,
    pub buyer_fee: U256,
    pub seller_fee: U256,
    pub buyer_orders: Orders,
    pub seller_orders: Orders,
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ AccountingPort

    /// `_checkedContext`.
    pub fn checked_context(&self) -> R<Context> {
        let c = self.risk_context()?;
        if c.at != self.clock() || c.version == 0 {
            return Err(RiskError::Stale);
        }
        Ok(c)
    }

    /// `_requireDecision`.
    pub fn require_decision(&self, d: &Decision) -> R<()> {
        eros_math::prof!(b"reqdec");
        if !self.risk_accept(d)? {
            return Err(RiskError::Rejected);
        }
        Ok(())
    }

    /// `_validateContext`: the supplied context must be exactly the current one.
    pub fn validate_context(&self, c: &Context) -> R<()> {
        if *c != self.checked_context()? {
            return Err(RiskError::Stale);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ ClearingCore

    /// `_live`.
    pub fn live(&self) -> R<()> {
        let now = self.clock();
        let s = &self.m.acct;
        if !on(s.active)
            || on(s.halted)
            || s.work() != AccountingState::Ready
            || now >= s.epoch.end
            || now >= s.scheduled_t
        {
            return Err(RiskError::BadState);
        }
        if now >= s.scheduled_t.ck_sub(FLOOR_SECS)? && !on(s.full_backing_reconciled) {
            return Err(RiskError::BadState);
        }
        Ok(())
    }

    /// `_activate`.
    pub fn activate_acct(&mut self, rate: I256, next: Tariff) -> R<()> {
        let s = &mut self.m.acct;
        if on(s.active) || on(s.halted) {
            return Err(RiskError::BadState);
        }
        s.active = 1;
        // `uint256(reserve.cashQ)`: the reserve's cash is never negative before activation.
        let base = s.reserve.cash_q.get();
        s.reserve_cap_base_q.set(base.as_u256());
        self.rv_activate()?;
        let fresh = self.checked_context()?.fresh_through;
        self.open_epoch(rate, next, fresh)
    }

    /// Shared guard of the vault callbacks (`msg.sender == collateralVault` is the program's
    /// instruction routing on Solana, SD-09).
    fn allocation_open(&self) -> R<()> {
        let s = &self.m.acct;
        if on(s.halted) || s.work() != AccountingState::Ready || self.clock() >= s.scheduled_t {
            return Err(RiskError::Unauthorized);
        }
        Ok(())
    }

    /// `onReserveAllocate(owner, atoms)`: before activation it also mints seed shares.
    pub fn on_reserve_allocate(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.allocation_open()?;
        if on(self.m.acct.active) {
            self.live()?;
            let c = self.checked_context()?;
            self.advance_funding(c.at, c.fresh_through)?;
        }
        let amount = atoms.ck_mul(Q)?;
        let s = &mut self.m.acct;
        s.allocation_q.set(s.allocation_q.get().ck_add(amount)?);
        s.reserve
            .cash_q
            .set(cash(s.reserve.cash_q.get().ck_add(signed(amount)?)?)?);
        if !on(self.m.acct.active) {
            self.rv_mint_seed(owner, atoms)?;
        }
        self.assert_coverage()
    }

    /// `onAllocate(owner, atoms)`: registers the owner on first use.
    pub fn on_allocate(&mut self, owner: &Addr, atoms: U256) -> R<usize> {
        self.allocation_open()?;
        let now = self.clock();
        let active = on(self.m.acct.active);
        if active {
            self.live()?;
            let c = self.checked_context()?;
            self.advance_funding(now, c.fresh_through)?;
        }
        let i = self.register(owner)?;
        if active {
            self.touch_acct(i, now)?;
        }
        let (d0, d1) = self.principal_deficits(i)?;
        let amount = atoms.ck_mul(Q)?;
        let a = self.acct_mut(i);
        a.value
            .cash_q
            .set(cash(a.value.cash_q.get().ck_add(signed(amount)?)?)?);
        let s = &mut self.m.acct;
        s.allocation_q.set(s.allocation_q.get().ck_add(amount)?);
        self.restart_segment(i, now, d0, d1)?;
        self.replace_deficits(i)?;
        self.assert_coverage()?;
        self.publish_account(i);
        let cash_q = self.acct(i).value.cash_q.get();
        self.host.emit(Event::CashAllocated {
            owner: *owner,
            atoms,
            cash_q,
        });
        Ok(i)
    }

    /// `release(atoms)` by `owner` (msg.sender): guarded by the risk layer's release decision.
    pub fn release(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.live()?;
        let c = self.checked_context()?;
        self.advance_funding(c.at, c.fresh_through)?;
        // `_touch(msg.sender)` reverts BadState for an unregistered caller.
        let i = self.row_of(owner).ok_or(RiskError::BadState)?;
        self.touch_acct(i, c.at)?;
        let a = self.acct(i);
        let before = a.value.get();
        let next = Value {
            lots: before.lots,
            cash_q: cash(before.cash_q.ck_sub(signed(atoms.ck_mul(Q)?)?)?)?,
        };
        self.require_decision(&Decision {
            kind: ActionKind::Release,
            owner: *owner,
            counterparty: ZERO_ADDR,
            before,
            after: next,
            after_orders: a.orders.get(),
            cutoff: c.at,
            version: c.version,
            fees_q: U256::ZERO,
        })?;
        let (d0, d1) = self.principal_deficits(i)?;
        self.acct_mut(i).value.set(next);
        self.restart_segment(i, c.at, d0, d1)?;
        self.replace_deficits(i)?;
        let s = &mut self.m.acct;
        s.allocation_q
            .set(s.allocation_q.get().ck_sub(atoms.ck_mul(Q)?)?);
        self.publish_account(i);
        self.assert_coverage()?;
        self.custody_release(owner, atoms)
    }

    /// `_pairedFill`: one paired trade with both accounts' post-fill order aggregates.
    pub fn paired_fill(&mut self, p: &PairInput, c: &Context) -> R<()> {
        eros_math::prof!(b"pairfill");
        self.live()?;
        self.validate_context(c)?;
        self.advance_funding(c.at, c.fresh_through)?;
        self.touch_acct(p.buyer, c.at)?;
        self.touch_acct(p.seller, c.at)?;
        self.approve_trade_pair(p, c)?;
        let (b0, b1) = self.principal_deficits(p.buyer)?;
        let (s0, s1) = self.principal_deficits(p.seller)?;
        self.acct_mut(p.buyer).orders.set(p.buyer_orders);
        self.acct_mut(p.seller).orders.set(p.seller_orders);
        self.post_pair(p.buyer, p.seller, p.lots, p.tick, p.buyer_fee, p.seller_fee)?;
        self.restart_segment(p.buyer, c.at, b0, b1)?;
        self.restart_segment(p.seller, c.at, s0, s1)?;
        self.assert_coverage()
    }

    fn approve_trade_pair(&self, p: &PairInput, c: &Context) -> R<()> {
        eros_math::prof!(b"apprpair");
        let (bv, sv) = (
            self.acct(p.buyer).value.get(),
            self.acct(p.seller).value.get(),
        );
        let (nb, ns) = ledger::fill(&bv, &sv, p.lots, p.tick, p.buyer_fee, p.seller_fee)?;
        let (bo, so) = (self.acct(p.buyer).owner, self.acct(p.seller).owner);
        self.require_decision(&Decision {
            kind: ActionKind::Trade,
            owner: bo,
            counterparty: so,
            before: bv,
            after: nb,
            after_orders: p.buyer_orders,
            cutoff: c.at,
            version: c.version,
            fees_q: p.buyer_fee,
        })?;
        self.require_decision(&Decision {
            kind: ActionKind::Trade,
            owner: so,
            counterparty: bo,
            before: sv,
            after: ns,
            after_orders: p.seller_orders,
            cutoff: c.at,
            version: c.version,
            fees_q: p.seller_fee,
        })
    }

    /// `_replaceReservations`: touch, check the order epoch, replace the aggregates.
    pub fn replace_reservations(
        &mut self,
        i: usize,
        next: Orders,
        expected_epoch: u64,
        c: &Context,
    ) -> R<()> {
        self.live()?;
        self.validate_context(c)?;
        self.advance_funding(c.at, c.fresh_through)?;
        self.touch_acct(i, c.at)?;
        if self.acct(i).order_epoch != expected_epoch {
            return Err(RiskError::Stale);
        }
        self.acct_mut(i).orders.set(next);
        self.replace_deficits(i)?;
        self.assert_coverage()
    }

    // ------------------------------------------------------------------ EpochRollover / FloorAccounting

    /// `_beginRollover`.
    pub fn begin_rollover_acct(&mut self, c: &Context) -> R<()> {
        self.validate_context(c)?;
        let s = &self.m.acct;
        if !on(s.active) || s.work() != AccountingState::Ready || on(s.halted) || c.at < s.epoch.end
        {
            return Err(RiskError::BadState);
        }
        let end = s.epoch.end;
        self.advance_funding(end, c.fresh_through)?;
        self.m.acct.epoch.stopped = 1;
        self.begin_sweep(AccountingState::RolloverSweep, end)
    }

    /// `_beginFloor`.
    pub fn begin_floor(&mut self, c: &Context) -> R<()> {
        self.validate_context(c)?;
        let s = &self.m.acct;
        if s.work() != AccountingState::Ready
            || on(s.halted)
            || c.at < s.scheduled_t.ck_sub(FLOOR_SECS)?
            || c.at >= s.epoch.end
            || c.at >= s.scheduled_t
        {
            return Err(RiskError::BadState);
        }
        self.advance_funding(c.at, c.fresh_through)?;
        let s = &mut self.m.acct;
        s.epoch.stopped = 1;
        s.epoch.stop = s.epoch.last;
        s.full_backing_reconciled = 0;
        self.begin_sweep(AccountingState::FloorSweep, c.at)
    }

    /// Shared tail of the sweep begins: new generation and market order epoch, frozen count.
    fn begin_sweep(&mut self, work: AccountingState, cutoff: u64) -> R<()> {
        let s = &mut self.m.acct;
        s.set_work(work);
        s.generation = s.generation.ck_add(1)?;
        self.bump_market_order_epoch()?;
        let s = &mut self.m.acct;
        s.sweep_cutoff = cutoff;
        s.cursor = 0;
        s.sweep_count = s.participant_count;
        Ok(())
    }

    // ------------------------------------------------------------------ TakeoverAccounting

    /// `_takeover`: only for a floor deficit, both endpoints nonpositive, or a fresh mark with
    /// nonpositive equity.
    pub fn takeover(&mut self, i: usize, c: &Context) -> R<()> {
        self.live()?;
        self.validate_context(c)?;
        self.advance_funding(c.at, c.fresh_through)?;
        self.touch_acct(i, c.at)?;
        let a = self.acct(i);
        let value = a.value.get();
        let (e0, e1) = ledger::endpoints(&value)?;
        let z = I256::ZERO;
        let floor_deficit =
            c.at >= self.m.acct.scheduled_t.ck_sub(FLOOR_SECS)? && (e0 < z || e1 < z);
        let nonpositive_endpoints = e0 <= z && e1 <= z;
        let nonpositive_mark = c.mark_available
            && c.fresh_through >= c.at
            && c.mark_wad > U256::ZERO
            && c.mark_wad < WAD
            && ledger::equity(&value, c.mark_wad)? <= z;
        if !floor_deficit && !nonpositive_endpoints && !nonpositive_mark {
            return Err(RiskError::Rejected);
        }
        self.require_decision(&Decision {
            kind: ActionKind::Takeover,
            owner: a.owner,
            counterparty: ZERO_ADDR,
            before: value,
            after: Value::default(),
            after_orders: a.orders.get(),
            cutoff: c.at,
            version: c.version,
            fees_q: U256::ZERO,
        })?;
        self.takeover_posted(i, c.at)
    }

    // ------------------------------------------------------------------ LiquidationFees

    /// `_liquidationPair`: a short buyer and a long seller close `lots` at one tick; both pay one
    /// atom per lot (half to the keeper side via the reserve) only if both reductions stay
    /// allowed with it, else neither pays.
    pub fn liquidation_pair(&mut self, p: &PairInput, keeper: &Addr, c: &Context) -> R<U256> {
        eros_math::prof!(b"liqpair");
        self.live()?;
        self.validate_context(c)?;
        if p.lots == 0 || p.buyer == p.seller {
            return Err(RiskError::BadUnits);
        }
        self.advance_funding(c.at, c.fresh_through)?;
        self.touch_acct(p.buyer, c.at)?;
        self.touch_acct(p.seller, c.at)?;
        let (bl, sl) = (
            self.acct(p.buyer).value.lots.get(),
            self.acct(p.seller).value.lots.get(),
        );
        let lots = U256::from(p.lots);
        if bl >= 0 || sl <= 0 || lots > abs(I256::from(bl)) || lots > abs(I256::from(sl)) {
            return Err(RiskError::Rejected);
        }
        let mut fee = lots.ck_mul(Q)?;
        if !self.reductions_allowed(p, c, fee)? {
            fee = U256::ZERO;
            if !self.reductions_allowed(p, c, U256::ZERO)? {
                return Err(RiskError::Rejected);
            }
        }
        self.cancel_reservations(p.buyer)?;
        self.cancel_reservations(p.seller)?;
        let (b0, b1) = self.principal_deficits(p.buyer)?;
        let (s0, s1) = self.principal_deficits(p.seller)?;
        self.post_pair(p.buyer, p.seller, p.lots, p.tick, fee, fee)?;
        // `_postPair` credited both fees as protocol fees; reclassify, never credit twice.
        let charged = fee.ck_mul(U256::new(2))?;
        let s = &mut self.m.acct;
        s.protocol_fee_q
            .set(s.protocol_fee_q.get().ck_sub(charged)?);
        s.reserve
            .cash_q
            .set(cash(s.reserve.cash_q.get().ck_add(signed(fee)?)?)?);
        self.credit_keeper(keeper, fee)?;
        self.restart_segment(p.buyer, c.at, b0, b1)?;
        self.restart_segment(p.seller, c.at, s0, s1)?;
        self.assert_coverage()?;
        Ok(charged)
    }

    fn reductions_allowed(&self, p: &PairInput, c: &Context, fee: U256) -> R<bool> {
        let (b, s) = (
            self.acct(p.buyer).value.get(),
            self.acct(p.seller).value.get(),
        );
        let (nb, ns) = ledger::fill(&b, &s, p.lots, p.tick, fee, fee)?;
        let (bo, so) = (self.acct(p.buyer).owner, self.acct(p.seller).owner);
        Ok(self.allowed_reduction(&b, &nb, c, fee, &bo, &so)?
            && self.allowed_reduction(&s, &ns, c, fee, &so, &bo)?)
    }

    /// `_chargeCloseFee`: charge one executed forced close exactly once (one atom per lot, half
    /// to the keeper), only if the reduction stays allowed with the fee.
    pub fn charge_close_fee(
        &mut self,
        i: usize,
        before: &Value,
        before_version: u64,
        filled: u64,
        keeper: &Addr,
        c: &Context,
    ) -> R<U256> {
        self.live()?;
        self.validate_context(c)?;
        let a = self.acct(i);
        let reduced = abs(I256::from(before.lots)).ck_sub(abs(I256::from(a.value.lots.get())))?;
        if filled == 0
            || a.position_version != before_version.ck_add(1)?
            || a.fee_charged_version == a.position_version
            || reduced != U256::from(filled)
        {
            return Err(RiskError::BadState);
        }
        let fee = U256::from(filled).ck_mul(Q)?;
        let after_fee = Value {
            lots: a.value.lots.get(),
            cash_q: cash(a.value.cash_q.get().ck_sub(signed(fee)?)?)?,
        };
        let owner = a.owner;
        if !self.allowed_reduction(before, &after_fee, c, fee, &owner, &ZERO_ADDR)? {
            return Ok(U256::ZERO);
        }
        let a = self.acct_mut(i);
        a.fee_charged_version = a.position_version;
        let (d0, d1) = self.principal_deficits(i)?;
        self.acct_mut(i).value.set(after_fee);
        let keeper_part = fee.ck_div(U256::new(2))?;
        self.credit_keeper(keeper, keeper_part)?;
        let s = &mut self.m.acct;
        s.reserve.cash_q.set(cash(
            s.reserve
                .cash_q
                .get()
                .ck_add(signed(fee.ck_sub(keeper_part)?)?)?,
        )?);
        self.restart_segment(i, c.at, d0, d1)?;
        self.replace_deficits(i)?;
        self.publish_account(i);
        self.assert_coverage()?;
        Ok(fee)
    }

    /// `_allowedReduction`: smaller, same sign, no deficit raised, nonnegative marked equity,
    /// and authorized by the risk layer.
    pub fn allowed_reduction(
        &self,
        before: &Value,
        after: &Value,
        c: &Context,
        fee: U256,
        owner: &Addr,
        other: &Addr,
    ) -> R<bool> {
        let (bl, al) = (I256::from(before.lots), I256::from(after.lots));
        if !c.mark_available
            || c.fresh_through < c.at
            || abs(al) >= abs(bl)
            || (al != I256::ZERO && (al > I256::ZERO) != (bl > I256::ZERO))
        {
            return Ok(false);
        }
        let none = Orders::default();
        let (b0, b1) = ledger::deficits(before, &none)?;
        let (a0, a1) = ledger::deficits(after, &none)?;
        if a0 > b0 || a1 > b1 || ledger::equity(after, c.mark_wad)? < I256::ZERO {
            return Ok(false);
        }
        self.risk_accept(&Decision {
            kind: ActionKind::Liquidation,
            owner: *owner,
            counterparty: *other,
            before: *before,
            after: *after,
            after_orders: none,
            cutoff: c.at,
            version: c.version,
            fees_q: fee,
        })
    }
}
