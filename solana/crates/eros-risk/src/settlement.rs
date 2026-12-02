//! `ResolutionIngress`, `InvalidPrice`, `SettlementController` and `ConversionGate`
//! (contracts/src/settlement/), with the bridge's halt and settlement ports. The oracle callbacks
//! are constant work (no account loop, no transfer); all account work is in bounded chunks, and
//! claims open only through `finish_preparation` with reconciled liabilities.

use crate::bridge::JobProgress;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr};
use bytemuck::bytes_of;
use eros_math::ledger;
use eros_math::lifecycle::{self, ClaimsStatus, InvalidReadiness};
use eros_math::num::{abs, positive, Ck, Q, WAD};
use eros_math::pricing::Twap;
use eros_math::types::{ClearingPhase, FinalOutcome};
use eros_math::{I256, U256};

pub const REASON_TWAP: u8 = 1;
pub const REASON_FALLBACK_MISSING_INDEX: u8 = 2;
/// `MAX_CHUNK`.
pub const MAX_CHUNK: u64 = 32;

pub const ELIGIBLE: u8 = 0;
pub const R_DISABLED: u8 = 1;
pub const R_SNAPSHOT_INCOMPLETE: u8 = 2;
pub const R_CASH_CLAIM_STARTED: u8 = 3;
pub const R_UNDERBACKED: u8 = 4;
pub const R_MODE_SELECTED: u8 = 5;

/// `IAccountingPort.FinishResult`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FinishResult {
    pub claims_enabled: bool,
    pub recovery_required: bool,
    pub total_trader_payout_atoms: U256,
    pub reserve_contribution_atoms: U256,
}

/// `SettlementView` (spec §8.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementView {
    pub phase: ClearingPhase,
    pub halted: bool,
    pub final_outcome: FinalOutcome,
    pub oracle_finality_accepted: bool,
    pub invalid_price_ready: bool,
    pub settlement_price_e18: U256,
    pub snapshot_id: [u8; 32],
    pub snapshot_cursor: u64,
    pub payout_cursor: u64,
    pub account_count: u64,
    pub total_trader_payout_atoms: U256,
    pub total_deficit_q: U256,
    pub claims_enabled: bool,
    pub accounting_complete: bool,
    pub recovery_required: bool,
}

pub fn outcome_of(b: u8) -> FinalOutcome {
    match b {
        1 => FinalOutcome::No,
        2 => FinalOutcome::Yes,
        3 => FinalOutcome::Invalid,
        _ => FinalOutcome::Unset,
    }
}

impl<H: Host> Engine<'_, H> {
    pub fn final_outcome(&self) -> FinalOutcome {
        outcome_of(self.m.res.final_outcome)
    }

    // ------------------------------------------------------------------ ResolutionIngress

    /// `halt()` (resolution authority): an early halt before T.
    pub fn halt(&mut self, caller: &Addr) -> R<()> {
        self.thaw_pricing();
        self.only_resolution_authority(caller)?;
        self.materialize_halt(true)
    }

    /// `materializeScheduledHalt()` (permissionless, at or after T).
    pub fn materialize_scheduled_halt(&mut self) -> R<()> {
        self.thaw_pricing();
        if self.clock() < self.m.acct.scheduled_t {
            return Err(RiskError::ScheduledHaltNotYet);
        }
        self.materialize_halt(false)
    }

    /// `settle(Y)` (resolution authority): Y = 0 NO, 1 YES.
    pub fn settle(&mut self, caller: &Addr, y: u8) -> R<bool> {
        self.thaw_pricing();
        self.only_resolution_authority(caller)?;
        let o = lifecycle::outcome_from_y(y)?;
        self.accept_finality(o)
    }

    /// `settleInvalid()` (resolution authority; also used for Voided).
    pub fn settle_invalid(&mut self, caller: &Addr) -> R<bool> {
        self.thaw_pricing();
        self.only_resolution_authority(caller)?;
        self.accept_finality(FinalOutcome::Invalid)
    }

    /// `_acceptFinality`: halts first (a no-op if already halted); a conflicting outcome errors.
    fn accept_finality(&mut self, o: FinalOutcome) -> R<bool> {
        self.thaw_pricing();
        self.materialize_halt(true)?;
        let (stored, newly) = lifecycle::accept_finality(self.final_outcome(), o)?;
        self.m.res.final_outcome = stored as u8;
        if newly {
            self.m.res.finality_accepted_at = self.clock();
            let e = Event::OracleFinalityAccepted {
                market_id: self.m.cfg.listing.market_id,
                snapshot_id: self.m.res.snapshot_id,
                outcome: o as u8,
            };
            self.host.emit(e);
        }
        Ok(newly)
    }

    /// `_materializeHalt`: idempotent, constant-size freeze.
    fn materialize_halt(&mut self, by_oracle: bool) -> R<()> {
        self.thaw_pricing();
        if on(self.m.res.halted) {
            return Ok(());
        }
        let now = self.clock();
        let t = self.m.acct.scheduled_t;
        if by_oracle && now < t {
            self.m.risk.early_halt = now;
        }
        let halt_at = lifecycle::economic_halt_at(t, self.m.risk.early_halt);
        let (epoch_end, frozen_roll) = self.acct_epoch_bounds();
        let cutoff = lifecycle::accrual_cutoff(halt_at, epoch_end, frozen_roll);
        self.invalidate_market_orders()?;
        // `_acctFreeze`.
        let before = self.m.acct.work;
        let fresh = self.pricing_context()?.funding_fresh_through;
        self.freeze(halt_at, fresh)?;
        let s = &self.m.acct;
        let frozen_state = self.host.hash(&[
            b"eros.risk.frozen.v1",
            &[before],
            &s.sweep_count.to_le_bytes(),
            &s.generation.to_le_bytes(),
        ]);
        let tariff_hash = self
            .host
            .hash(&[b"eros.risk.tariff.v1", bytes_of(&s.tariff)]);
        let book_epoch = s.market_order_epoch;
        let count = s.sweep_count;
        let oi = s.oi_halt_lots;
        let market_id = self.m.cfg.listing.market_id;
        let snapshot_id = self.host.hash(&[
            b"eros.risk.snapshot.v1",
            &market_id,
            &halt_at.to_le_bytes(),
            &cutoff.to_le_bytes(),
            &count.to_le_bytes(),
            &book_epoch.to_le_bytes(),
            &frozen_state,
            bytes_of(&oi),
        ]);
        let (funding, epoch_id) = (s.funding_f_q, s.epoch.id);
        let h = &mut self.m.res;
        h.halted = 1;
        h.economic_halt_at = halt_at;
        h.halt_recorded_at = now;
        h.frozen_account_count = count;
        h.frozen_book_epoch = book_epoch;
        h.oi_halt_lots = oi;
        h.funding_index_at_halt = funding;
        h.accounting_epoch_at_halt = epoch_id;
        h.accrual_cutoff = cutoff;
        h.premium_tariff_hash = tariff_hash;
        h.snapshot_id = snapshot_id;
        self.host.emit(Event::MarketHalted {
            market_id,
            snapshot_id,
            economic_halt_at: halt_at,
            halt_recorded_at: now,
            oi_halt_lots: oi.get(),
            frozen_account_count: count,
            frozen_book_epoch: book_epoch,
        });
        Ok(())
    }

    // ------------------------------------------------------------------ InvalidPrice

    /// `captureInvalidPrice()` (permissionless): the listed window's TWAP, else the disclosed
    /// fallback after T + grace; captured once, never revised.
    pub fn capture_invalid_price(&mut self) -> R<(InvalidReadiness, bool)> {
        self.thaw_pricing();
        if on(self.m.res.invalid_captured) {
            return Ok((self.captured_status(), true));
        }
        let tw = self.invalid_window_twap()?;
        let status = self.invalid_status(tw.available)?;
        if status == InvalidReadiness::CaptureTwap {
            self.capture(tw.twap_wad.as_u256(), REASON_TWAP, &tw)?;
            return Ok((status, true));
        }
        if status == InvalidReadiness::CaptureFallback {
            let p = self.m.cfg.listing.fallback_price_wad.get();
            self.capture(p, REASON_FALLBACK_MISSING_INDEX, &tw)?;
            return Ok((status, true));
        }
        Ok((status, false))
    }

    fn invalid_status(&self, complete: bool) -> R<InvalidReadiness> {
        let l = &self.m.cfg.listing;
        Ok(lifecycle::invalid_readiness(
            self.clock(),
            self.m.acct.scheduled_t,
            complete,
            on(l.fallback_listed),
            l.capture_grace_secs,
        )?)
    }

    fn captured_status(&self) -> InvalidReadiness {
        if self.m.res.invalid_reason == REASON_FALLBACK_MISSING_INDEX {
            InvalidReadiness::CaptureFallback
        } else {
            InvalidReadiness::CaptureTwap
        }
    }

    fn capture(&mut self, price: U256, reason: u8, tw: &Twap) -> R<()> {
        self.thaw_pricing();
        if price > WAD {
            return Err(RiskError::BadUnits);
        }
        let market_id = self.m.cfg.listing.market_id;
        let (start, end) = (self.m.price.invalid_start, self.m.price.invalid_end);
        let provenance = self.host.hash(&[
            b"eros.risk.invalid.v1",
            &market_id,
            &start.to_le_bytes(),
            &end.to_le_bytes(),
            &tw.integral.to_le_bytes(),
            &tw.covered_secs.to_le_bytes(),
            &[reason],
            &price.to_le_bytes(),
        ]);
        let r = &mut self.m.res;
        r.invalid_captured = 1;
        r.invalid_price_wad.set(price);
        r.invalid_reason = reason;
        r.invalid_provenance = provenance;
        self.host.emit(Event::InvalidPriceCaptured {
            market_id,
            price_e18: price,
            window_start: start,
            window_end: end,
            provenance_hash: provenance,
            reason,
        });
        Ok(())
    }

    /// `invalidPrice()`: (ready, price, reason, provenance, status); never a guessed 0.
    pub fn invalid_price(&self) -> R<(bool, U256, u8, [u8; 32], InvalidReadiness)> {
        let r = &self.m.res;
        if on(r.invalid_captured) {
            return Ok((
                true,
                r.invalid_price_wad.get(),
                r.invalid_reason,
                r.invalid_provenance,
                self.captured_status(),
            ));
        }
        let status = self.invalid_status(self.invalid_window_twap()?.available)?;
        Ok((false, U256::ZERO, 0, [0; 32], status))
    }

    // ------------------------------------------------------------------ SettlementController

    /// `_settlementPrice`: YES 1e18, NO 0, INVALID the captured price.
    pub fn settlement_price(&self) -> Option<U256> {
        match self.final_outcome() {
            FinalOutcome::Yes => Some(WAD),
            FinalOutcome::No => Some(U256::ZERO),
            FinalOutcome::Invalid if on(self.m.res.invalid_captured) => {
                Some(self.m.res.invalid_price_wad.get())
            }
            _ => None,
        }
    }

    /// `prepareSnapshotChunk(maxAccounts)`: may run before finality and before the price.
    pub fn prepare_snapshot_chunk(&mut self, max_accounts: u64) -> R<JobProgress> {
        self.thaw_pricing();
        if max_accounts == 0 || max_accounts > MAX_CHUNK {
            return Err(RiskError::BadChunk);
        }
        if !on(self.m.res.halted) {
            return Err(RiskError::NotHalted);
        }
        if on(self.m.res.snap_done) {
            return Ok(self.snap_job());
        }
        let done = self.snapshot_page(u8::try_from(max_accounts).map_err(|_| RiskError::Arith)?)?;
        let r = &mut self.m.res;
        (r.snap_cursor, r.snap_count, r.snap_done) =
            (self.m.acct.cursor, self.m.acct.sweep_count, u8::from(done));
        let p = self.snap_job();
        self.host.emit(Event::SnapshotPreparationProgress {
            market_id: self.m.cfg.listing.market_id,
            cursor: p.cursor,
            account_count: p.count,
        });
        Ok(p)
    }

    fn snap_job(&self) -> JobProgress {
        let r = &self.m.res;
        JobProgress {
            cursor: r.snap_cursor,
            count: r.snap_count,
            done: on(r.snap_done),
        }
    }

    fn pay_job(&self) -> JobProgress {
        let r = &self.m.res;
        JobProgress {
            cursor: r.pay_cursor,
            count: r.pay_count,
            done: on(r.pay_done),
        }
    }

    /// `preparePayoutChunk(maxAccounts)`: only after finality and the required price.
    pub fn prepare_payout_chunk(&mut self, max_accounts: u64) -> R<JobProgress> {
        self.thaw_pricing();
        if max_accounts == 0 || max_accounts > MAX_CHUNK {
            return Err(RiskError::BadChunk);
        }
        let price = self
            .settlement_price()
            .ok_or(RiskError::OutcomeOrPricePending)?;
        if !on(self.m.res.snap_done) {
            return Err(RiskError::PreparationIncomplete);
        }
        if on(self.m.res.pay_done) {
            return Ok(self.pay_job());
        }
        // `_acctPreparePayoutChunk`.
        let outcome = self.m.res.final_outcome;
        let id = self.host.hash(&[
            b"eros.risk.finality.v1",
            &self.m.res.snapshot_id,
            &[outcome],
            &price.to_le_bytes(),
        ]);
        self.accept_settlement_price(price, id)?;
        let page = u8::try_from(max_accounts).map_err(|_| RiskError::Arith)?;
        if !on(self.m.settle.payout_scan_complete) {
            self.scan_payout_page(page)?;
        } else if !on(self.m.settle.recovery_required) {
            self.allocate_payout_page(page)?;
        }
        let st = &self.m.settle;
        let done =
            on(st.payouts_allocated) || (on(st.payout_scan_complete) && on(st.recovery_required));
        let cursor = st.payout_cursor.ck_add(st.allocation_cursor)?;
        let count = self.m.acct.sweep_count.ck_mul(2)?;
        let r = &mut self.m.res;
        (r.pay_cursor, r.pay_count, r.pay_done) = (cursor, count, u8::from(done));
        self.host.emit(Event::PayoutPreparationProgress {
            market_id: self.m.cfg.listing.market_id,
            cursor,
            account_count: count,
        });
        Ok(self.pay_job())
    }

    /// `finishPreparation()`: enable claims atomically, or report RECOVERY_REQUIRED.
    pub fn finish_preparation(&mut self) -> R<bool> {
        self.thaw_pricing();
        if on(self.m.risk.claims_enabled) {
            return Ok(true);
        }
        if !on(self.m.res.snap_done) || !on(self.m.res.pay_done) {
            return Err(RiskError::PreparationIncomplete);
        }
        let r = self.acct_finish_preparation()?;
        let res = &mut self.m.res;
        res.recovery_required = u8::from(r.recovery_required);
        res.total_payout_atoms.set(r.total_trader_payout_atoms);
        res.reserve_contribution_atoms
            .set(r.reserve_contribution_atoms);
        let (market_id, snapshot_id) = (self.m.cfg.listing.market_id, self.m.res.snapshot_id);
        if r.recovery_required || !r.claims_enabled {
            self.host.emit(Event::RecoveryRequired {
                market_id,
                snapshot_id,
            });
            return Ok(false);
        }
        self.m.risk.claims_enabled = 1;
        let price = self.settlement_price().unwrap_or(U256::ZERO);
        self.host.emit(Event::ClaimsEnabled {
            market_id,
            snapshot_id,
            outcome: self.m.res.final_outcome,
            price_e18: price,
            total_trader_payout_atoms: r.total_trader_payout_atoms,
            reserve_contribution_atoms: r.reserve_contribution_atoms,
        });
        Ok(true)
    }

    /// `_acctFinishPreparation`: the reserve pages (at most 256 holders = 8 pages of 32).
    fn acct_finish_preparation(&mut self) -> R<FinishResult> {
        self.thaw_pricing();
        let st = &self.m.settle;
        if on(st.recovery_required) && !on(st.use_recovery) {
            return Ok(FinishResult {
                recovery_required: true,
                ..FinishResult::default()
            });
        }
        while !on(self.m.acct.claims_enabled) {
            self.prepare_reserve_page(32)?;
        }
        let st = &self.m.settle;
        // The reserve's frozen settlement equity, not its seed; payout dust belongs to it.
        let equity = positive(ledger::equity(
            &st.frozen_reserve.get(),
            st.settlement_price_wad.get(),
        )?);
        let residual = st.reserve_residual_q.get();
        let contribution = if equity > residual {
            equity.ck_sub(residual)?.ck_div(Q)?
        } else {
            U256::ZERO
        };
        Ok(FinishResult {
            claims_enabled: true,
            recovery_required: false,
            total_trader_payout_atoms: st.total_trader_atoms.get(),
            reserve_contribution_atoms: contribution,
        })
    }

    /// `_acctTotalDeficitQ`: exact negative trader equity at the final price, after the scan.
    pub fn total_deficit_q(&self) -> R<U256> {
        let st = &self.m.settle;
        if !on(st.payout_scan_complete) {
            return Ok(U256::ZERO);
        }
        let equity = st.snapshot_cash_q.get().ck_add(
            st.snapshot_lots
                .get()
                .ck_mul(I256::new(1000))?
                .ck_mul(st.settlement_price_wad.get().as_i256())?,
        )?;
        let raw = st.total_raw_claim_q.get();
        Ok(if equity < I256::ZERO {
            raw.ck_add(abs(equity))?
        } else {
            raw.ck_sub(equity.as_u256())?
        })
    }

    /// `_phase`.
    pub fn phase(&self) -> ClearingPhase {
        if !on(self.m.res.halted) {
            return ClearingPhase::Live;
        }
        if on(self.m.risk.claims_enabled) {
            return if self.all_trader_claims_paid() {
                ClearingPhase::Complete
            } else {
                ClearingPhase::Ready
            };
        }
        if self.final_outcome() == FinalOutcome::Unset {
            return ClearingPhase::Halted;
        }
        ClearingPhase::Preparing
    }

    /// `getSettlementStatus()`.
    pub fn settlement_status(&self) -> R<SettlementView> {
        let r = &self.m.res;
        Ok(SettlementView {
            phase: self.phase(),
            halted: on(r.halted),
            final_outcome: self.final_outcome(),
            oracle_finality_accepted: self.final_outcome() != FinalOutcome::Unset,
            invalid_price_ready: on(r.invalid_captured),
            settlement_price_e18: self.settlement_price().unwrap_or(U256::ZERO),
            snapshot_id: r.snapshot_id,
            snapshot_cursor: r.snap_cursor,
            payout_cursor: r.pay_cursor,
            account_count: r.frozen_account_count,
            total_trader_payout_atoms: r.total_payout_atoms.get(),
            total_deficit_q: self.total_deficit_q()?,
            claims_enabled: on(self.m.risk.claims_enabled),
            accounting_complete: on(r.snap_done) && on(r.pay_done),
            recovery_required: on(r.recovery_required),
        })
    }

    /// `claimsStatus()`: CLAIMABLE only once claims are actually enabled.
    pub fn claims_status(&self) -> ClaimsStatus {
        let r = &self.m.res;
        let s = lifecycle::claims_status(
            self.final_outcome(),
            self.settlement_price().is_some(),
            on(r.snap_done),
            on(r.pay_done),
            !on(r.recovery_required),
        );
        if s == ClaimsStatus::Claimable && !on(self.m.risk.claims_enabled) {
            return ClaimsStatus::OracleFinalPreparing;
        }
        s
    }

    // ------------------------------------------------------------------ ConversionGate

    /// `conversionEligibility()`: conversion is disabled in v1.
    pub fn conversion_eligibility(&self) -> u8 {
        R_DISABLED
    }

    /// `selectConversionMode()`: always `ConversionDisabled` in v1.
    pub fn select_conversion_mode(&mut self) -> R<()> {
        self.thaw_pricing();
        Err(RiskError::ConversionDisabled)
    }
}

impl<H: Host> Engine<'_, H> {
    /// (clearing phase, derived stage): a convenience read for monitors and tests.
    pub fn phase_and_stage(&self) -> R<(ClearingPhase, eros_math::types::Stage)> {
        Ok((self.phase(), self.pricing_context()?.stage))
    }
}
