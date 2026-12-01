//! Person A's settlement ledgers: `PayoutLedger`, `ClaimEscrow`, `ReserveClaims`
//! (contracts/src/settlement/) and the cash-claim latch of `ConversionGate`.
//!
//! Not ported: `RecoveryAccounting._bindBackstop`, `_applyBackstop` and `_enableListedRecovery`.
//! Nothing in the EVM engine calls them, so `useRecovery` is always false there; the
//! `useRecovery` branch below is kept for fidelity and stays unreachable.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::halt::MAX_PAGE;
use crate::host::Host;
use crate::pod::{on, Addr};
use eros_math::ledger;
use eros_math::num::{Ck, Q, WAD};
use eros_math::U256;

pub const CLAIM_UNSELECTED: u8 = 0;
pub const CLAIM_CASH: u8 = 1;
pub const CLAIM_CONVERSION: u8 = 2;

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ PayoutLedger

    /// `_acceptSettlementPrice`: once; an identical repeat is a no-op, a different one reverts.
    pub fn accept_settlement_price(&mut self, price: U256, id: [u8; 32]) -> R<bool> {
        if !on(self.m.acct.halted) || price > WAD || id == [0; 32] {
            return Err(RiskError::BadState);
        }
        let st = &mut self.m.settle;
        if on(st.price_ready) {
            if price != st.settlement_price_wad.get() || id != st.finality_id {
                return Err(RiskError::BadState);
            }
            return Ok(false);
        }
        st.settlement_price_wad.set(price);
        st.finality_id = id;
        st.price_ready = 1;
        Ok(true)
    }

    /// `_scanPayoutPage`: raw claims at the settlement price; the last page reclassifies fees.
    pub fn scan_payout_page(&mut self, maximum: u8) -> R<bool> {
        let st = &self.m.settle;
        if !on(st.snapshot_complete) || !on(st.price_ready) || maximum == 0 || maximum > MAX_PAGE {
            return Err(RiskError::BadState);
        }
        if on(st.payout_scan_complete) {
            return Ok(true);
        }
        let count = self.m.acct.sweep_count;
        let end = st.payout_cursor.ck_add(u64::from(maximum))?.min(count);
        let price = st.settlement_price_wad.get();
        while self.m.settle.payout_cursor < end {
            let i = usize::try_from(self.m.settle.payout_cursor).map_err(|_| RiskError::Arith)?;
            self.m.settle.payout_cursor = self.m.settle.payout_cursor.ck_add(1)?;
            let raw = ledger::raw_claim_q(&self.rows[i].settle.frozen.get(), price)?;
            self.rows[i].settle.raw_claim_q.set(raw);
            let st = &mut self.m.settle;
            st.total_raw_claim_q
                .set(st.total_raw_claim_q.get().ck_add(raw)?);
            st.ordinary_trader_atoms
                .set(st.ordinary_trader_atoms.get().ck_add(raw.ck_div(Q)?)?);
        }
        let complete = self.m.settle.payout_cursor == count;
        if complete {
            self.m.settle.payout_scan_complete = 1;
            // A-I01: frozen fees leave the market for vault escrows before any residual exists.
            self.reclassify_fees()?;
            let s = &self.m.acct;
            let moved = s
                .reclassified_protocol_fee_q
                .get()
                .ck_add(s.reclassified_keeper_q.get())?;
            if moved != self.m.settle.frozen_fee_q.get() {
                return Err(RiskError::BadState);
            }
            self.assess_available()?;
        }
        Ok(complete)
    }

    /// `_assessAvailable`.
    pub fn assess_available(&mut self) -> R<()> {
        let st = &mut self.m.settle;
        let available = st.frozen_allocation_q.get().ck_sub(st.frozen_fee_q.get())?;
        st.available_trader_q.set(available);
        st.recovery_required = u8::from(st.ordinary_trader_atoms.get().ck_mul(Q)? > available);
        Ok(())
    }

    /// `_allocatePayoutPage`: whole-atom payouts into the vault's claim escrow.
    pub fn allocate_payout_page(&mut self, maximum: u8) -> R<bool> {
        let st = &self.m.settle;
        if !on(st.payout_scan_complete)
            || maximum == 0
            || maximum > MAX_PAGE
            || (on(st.recovery_required) && !on(st.use_recovery))
        {
            return Err(RiskError::BadState);
        }
        if on(st.payouts_allocated) {
            return Ok(true);
        }
        let count = self.m.acct.sweep_count;
        let end = st.allocation_cursor.ck_add(u64::from(maximum))?.min(count);
        while self.m.settle.allocation_cursor < end {
            let i =
                usize::try_from(self.m.settle.allocation_cursor).map_err(|_| RiskError::Arith)?;
            self.m.settle.allocation_cursor = self.m.settle.allocation_cursor.ck_add(1)?;
            let raw = self.rows[i].settle.raw_claim_q.get();
            let st = &self.m.settle;
            let atoms = if on(st.use_recovery) {
                ledger::recovery_atoms(
                    raw,
                    st.total_raw_claim_q.get(),
                    st.available_trader_q.get(),
                )?
            } else {
                raw.ck_div(Q)?
            };
            self.rows[i].settle.trader_atoms.set(atoms);
            let st = &mut self.m.settle;
            if atoms != U256::ZERO {
                st.unpaid_trader_claims = st.unpaid_trader_claims.ck_add(1)?;
            }
            st.total_trader_atoms
                .set(st.total_trader_atoms.get().ck_add(atoms)?);
            let s = &mut self.m.acct;
            s.allocation_q
                .set(s.allocation_q.get().ck_sub(atoms.ck_mul(Q)?)?);
            if atoms != U256::ZERO {
                let owner = self.acct(i).owner;
                self.host.vault_escrow(&owner, atoms)?;
            }
        }
        let complete = self.m.settle.allocation_cursor == count;
        if complete {
            let st = &mut self.m.settle;
            st.payouts_allocated = 1;
            let residual = st
                .available_trader_q
                .get()
                .ck_sub(st.total_trader_atoms.get().ck_mul(Q)?)?;
            st.reserve_residual_q.set(residual);
            let total = st.total_trader_atoms.get();
            self.host.emit(Event::ClaimsPrepared {
                trader_atoms: total,
                reserve_residual_q: residual,
            });
        }
        Ok(complete)
    }

    // ------------------------------------------------------------------ ClaimEscrow

    /// `onCashClaim` (from the vault's `claim`): the first claim fixes CASH mode; a trader's
    /// entitlement counts as paid once.
    pub fn on_cash_claim(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        if !on(self.m.acct.claims_enabled) || atoms == U256::ZERO {
            return Err(RiskError::BadState);
        }
        self.before_cash_claim()?;
        self.m.settle.any_cash_claim = 1;
        if let Some(i) = self.row_of(owner) {
            let r = &mut self.rows[i].settle;
            let due = r.trader_atoms.get();
            if !on(r.trader_claimed) && due != U256::ZERO {
                if atoms < due {
                    return Err(RiskError::BadState);
                }
                r.trader_claimed = 1;
                let st = &mut self.m.settle;
                st.unpaid_trader_claims = st.unpaid_trader_claims.ck_sub(1)?;
            }
        }
        Ok(())
    }

    /// `allTraderClaimsPaid()`.
    pub fn all_trader_claims_paid(&self) -> bool {
        on(self.m.acct.claims_enabled) && self.m.settle.unpaid_trader_claims == 0
    }

    /// `claimTrader(owner)`: deliver the owner's whole vault entitlement (anyone may call; the
    /// recipient is always the owner). Same steps as the vault's `claim`.
    pub fn claim_trader(&mut self, owner: &Addr) -> R<U256> {
        if !on(self.m.acct.claims_enabled) {
            return Err(RiskError::BadState);
        }
        let atoms = self.host.vault_take_claim(owner)?;
        self.on_cash_claim(owner, atoms)?;
        self.host.vault_pay_claim(owner, atoms)?;
        Ok(atoms)
    }

    // ------------------------------------------------------------------ ConversionGate

    /// `_riskBeforeCashClaim`: conversion is disabled in v1, so the first cash claim fixes CASH.
    pub fn before_cash_claim(&mut self) -> R<()> {
        if self.m.settle.claim_mode == CLAIM_CONVERSION {
            return Err(RiskError::CashClaimsClosedByConversion);
        }
        if self.m.settle.claim_mode == CLAIM_UNSELECTED {
            self.m.settle.claim_mode = CLAIM_CASH;
            self.host
                .emit(Event::ClaimModeSelected { mode: CLAIM_CASH });
        }
        Ok(())
    }

    // ------------------------------------------------------------------ ReserveClaims

    /// `_prepareReservePage`: split the reserve residual over shareholders; the last page opens
    /// claims and checks that LP atoms plus treasury dust equal the remaining allocation.
    pub fn prepare_reserve_page(&mut self, maximum: u8) -> R<bool> {
        if !on(self.m.settle.payouts_allocated) || maximum == 0 || maximum > MAX_PAGE {
            return Err(RiskError::BadState);
        }
        if on(self.m.acct.claims_enabled) {
            return Ok(true);
        }
        let count = self.rv.holder_count;
        let end = self
            .m
            .settle
            .reserve_cursor
            .ck_add(u64::from(maximum))?
            .min(count);
        let residual_atoms = self.m.settle.reserve_residual_q.get().ck_div(Q)?;
        let total = self.rv.total_shares.get();
        while self.m.settle.reserve_cursor < end {
            let k = usize::try_from(self.m.settle.reserve_cursor).map_err(|_| RiskError::Arith)?;
            self.m.settle.reserve_cursor = self.m.settle.reserve_cursor.ck_add(1)?;
            let atoms =
                ledger::share_atoms(residual_atoms, self.rv.holders[k].shares.get(), total)?;
            let st = &mut self.m.settle;
            st.lp_atoms_allocated
                .set(st.lp_atoms_allocated.get().ck_add(atoms)?);
            self.rv_prepare(k, atoms)?;
        }
        let complete = self.m.settle.reserve_cursor == count;
        if complete {
            let st = &mut self.m.settle;
            let lp = st.lp_atoms_allocated.get();
            st.treasury_q
                .set(st.reserve_residual_q.get().ck_sub(lp.ck_mul(Q)?)?);
            st.outstanding_reserve_atoms.set(lp);
            self.rv_finish()?;
            self.m.acct.claims_enabled = 1;
            let st = &self.m.settle;
            let held = st
                .outstanding_reserve_atoms
                .get()
                .ck_mul(Q)?
                .ck_add(st.treasury_q.get())?;
            if held != self.m.acct.allocation_q.get() {
                return Err(RiskError::BadState);
            }
        }
        Ok(complete)
    }

    /// `redeemReserve(owner)`.
    pub fn redeem_reserve(&mut self, owner: &Addr) -> R<U256> {
        if !on(self.m.acct.claims_enabled) {
            return Err(RiskError::BadState);
        }
        let atoms = self.rv_consume(owner)?;
        let st = &mut self.m.settle;
        st.outstanding_reserve_atoms
            .set(st.outstanding_reserve_atoms.get().ck_sub(atoms)?);
        let s = &mut self.m.acct;
        s.allocation_q
            .set(s.allocation_q.get().ck_sub(atoms.ck_mul(Q)?)?);
        if atoms != U256::ZERO {
            self.host.vault_escrow(owner, atoms)?;
        }
        Ok(atoms)
    }

    /// `withdrawTreasury()`: whole atoms of the reserve dust to the treasury's claim escrow.
    pub fn withdraw_treasury(&mut self) -> R<U256> {
        if !on(self.m.acct.claims_enabled) {
            return Err(RiskError::BadState);
        }
        let st = &mut self.m.settle;
        let atoms = st.treasury_q.get().ck_div(Q)?;
        st.treasury_q
            .set(st.treasury_q.get().ck_sub(atoms.ck_mul(Q)?)?);
        let s = &mut self.m.acct;
        s.allocation_q
            .set(s.allocation_q.get().ck_sub(atoms.ck_mul(Q)?)?);
        if atoms != U256::ZERO {
            let treasury = self.m.acct.treasury;
            self.host.vault_escrow(&treasury, atoms)?;
        }
        Ok(atoms)
    }
}
