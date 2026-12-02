//! Person A's posting layer, part 1: `AccountRegistry`, `ReserveAccounting`, `FeeAccounting` and
//! `Accounting._postPair` (contracts/src/risk/). Every balance movement in the engine goes
//! through these functions or the ones built on them.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr, ZERO_ADDR};
use crate::state::MAX_TRADERS;
use eros_math::ledger::{self, Value};
use eros_math::num::{positive, Ck, Q};
use eros_math::types::AccountingState;
use eros_math::{I256, U256};

/// Open-interest bound (`oiAllLots > 1 << 40` reverts).
const MAX_OI_LOTS: U256 = U256::new(1 << 40);

fn positive_lots(n: i128) -> U256 {
    positive(I256::from(n))
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ AccountRegistry

    /// `_register`: idempotent; returns the owner's row.
    pub fn register(&mut self, owner: &Addr) -> R<usize> {
        if let Some(i) = self.row_of(owner) {
            return Ok(i);
        }
        let n = self.participant_count();
        if *owner == ZERO_ADDR
            || self.m.acct.work() != AccountingState::Ready
            || on(self.m.acct.halted)
            || n == MAX_TRADERS
        {
            return Err(RiskError::BadState);
        }
        if n >= self.rows.len() {
            // The trader table must have grown before the first allocation (SD-06).
            return Err(RiskError::BadState);
        }
        let funding_f = self.m.acct.funding_f_q;
        let market_epoch = self.m.acct.market_order_epoch;
        let now = self.clock();
        let a = self.acct_mut(n);
        *a = Default::default();
        a.owner = *owner;
        a.registered = 1;
        a.funding_checkpoint = funding_f;
        a.order_epoch = 1;
        a.reservation_market_epoch = market_epoch;
        a.segment_start = now;
        self.m.acct.participant_count = self.m.acct.participant_count.ck_add(1)?;
        self.host.emit(Event::AccountRegistered {
            owner: *owner,
            index: u64::try_from(n).map_err(|_| RiskError::Arith)?,
        });
        Ok(n)
    }

    // ------------------------------------------------------------------ ReserveAccounting

    /// `_replaceDeficits`: swap the account's stored deficits in the market sums.
    pub fn replace_deficits(&mut self, i: usize) -> R<()> {
        eros_math::prof!(b"repdef");
        let (old0, old1) = (self.acct(i).deficit0.get(), self.acct(i).deficit1.get());
        let s = &mut self.m.acct;
        s.deficit_sum0.set(s.deficit_sum0.get().ck_sub(old0)?);
        s.deficit_sum1.set(s.deficit_sum1.get().ck_sub(old1)?);
        let a = self.acct(i);
        let (d0, d1) = ledger::deficits(&a.value.get(), &a.orders.get())?;
        let a = self.acct_mut(i);
        a.deficit0.set(d0);
        a.deficit1.set(d1);
        let s = &mut self.m.acct;
        s.deficit_sum0.set(s.deficit_sum0.get().ck_add(d0)?);
        s.deficit_sum1.set(s.deficit_sum1.get().ck_add(d1)?);
        Ok(())
    }

    /// `coverageSlacks()`.
    pub fn coverage_slacks(&self) -> R<(I256, I256)> {
        eros_math::prof!(b"covslack");
        let s = &self.m.acct;
        Ok(ledger::slacks(
            &s.reserve.get(),
            s.deficit_sum0.get(),
            s.deficit_sum1.get(),
            s.funding_cushion_q.get(),
            s.funding_budget_q.get(),
        )?)
    }

    /// `_assertCoverage`: R_y >= D_y + cushion + budget for both outcomes, then publish.
    pub fn assert_coverage(&mut self) -> R<()> {
        eros_math::prof!(b"asrtcov");
        let (s0, s1) = self.coverage_slacks()?;
        if s0 < I256::ZERO || s1 < I256::ZERO {
            return Err(RiskError::Coverage);
        }
        self.publish_market();
        Ok(())
    }

    /// `_publishMarket`.
    pub fn publish_market(&mut self) {
        let s = &self.m.acct;
        let e = Event::MarketBalance {
            allocation_q: s.allocation_q.get(),
            reserve_lots: s.reserve.lots.get(),
            reserve_cash_q: s.reserve.cash_q.get(),
            protocol_fee_q: s.protocol_fee_q.get(),
            keeper_payable_q: s.keeper_payable_q.get(),
            funding_clearing_q: s.funding_clearing_q.get(),
            funding_cushion_q: s.funding_cushion_q.get(),
            funding_budget_q: s.funding_budget_q.get(),
            oi_all_lots: s.oi_all_lots.get(),
        };
        self.host.emit(e);
    }

    /// `_publishAccount`.
    pub fn publish_account(&mut self, i: usize) {
        let a = self.acct(i);
        let e = Event::AccountBalance {
            owner: a.owner,
            position_lots: a.value.lots.get(),
            cash_q: a.value.cash_q.get(),
            funding_checkpoint_q: a.funding_checkpoint.get(),
        };
        self.host.emit(e);
    }

    // ------------------------------------------------------------------ FeeAccounting

    /// `_creditKeeper`.
    pub fn credit_keeper(&mut self, keeper: &Addr, amount_q: U256) -> R<()> {
        if *keeper == ZERO_ADDR || on(self.m.acct.fees_reclassified) {
            return Err(RiskError::BadUnits);
        }
        let k = self.host.keeper_q(keeper).ck_add(amount_q)?;
        self.host.set_keeper_q(keeper, k);
        let s = &mut self.m.acct;
        s.keeper_payable_q
            .set(s.keeper_payable_q.get().ck_add(amount_q)?);
        Ok(())
    }

    /// `_reclassifyFees` (A-I01): exact protocol and keeper Q leave the market for the vault's
    /// fee escrows before any reserve residual exists. No token moves, no rounding.
    pub fn reclassify_fees(&mut self) -> R<()> {
        if on(self.m.acct.fees_reclassified) {
            return Err(RiskError::BadState);
        }
        let s = &mut self.m.acct;
        let protocol_q = s.protocol_fee_q.get();
        let keeper_q = s.keeper_payable_q.get();
        s.fees_reclassified = 1;
        s.reclassified_protocol_fee_q.set(protocol_q);
        s.reclassified_keeper_q.set(keeper_q);
        s.protocol_fee_q.set(U256::ZERO);
        s.keeper_payable_q.set(U256::ZERO);
        s.allocation_q
            .set(s.allocation_q.get().ck_sub(protocol_q.ck_add(keeper_q)?)?);
        let treasury = s.treasury;
        self.custody_reclassify_fees(&treasury, protocol_q, keeper_q)?;
        self.host.emit(Event::FeesReclassified {
            protocol_fee_q: protocol_q,
            keeper_fee_q: keeper_q,
        });
        self.publish_market();
        Ok(())
    }

    /// `withdrawKeeper()` by `keeper` (msg.sender). Before reclassification whole atoms leave the
    /// market and the fraction stays; after it the exact Q moves to the keeper's vault escrow.
    pub fn withdraw_keeper(&mut self, keeper: &Addr) -> R<U256> {
        if on(self.m.acct.fees_reclassified) {
            let amount_q = self.host.keeper_q(keeper);
            self.host.set_keeper_q(keeper, U256::ZERO);
            return self.custody_assign_keeper_fee(keeper, amount_q);
        }
        if on(self.m.acct.halted) || self.m.acct.work() != AccountingState::Ready {
            return Err(RiskError::BadState);
        }
        let held = self.host.keeper_q(keeper);
        let atoms = held.ck_div(Q)?;
        let whole_q = atoms.ck_mul(Q)?;
        self.host.set_keeper_q(keeper, held.ck_sub(whole_q)?);
        let s = &mut self.m.acct;
        s.keeper_payable_q
            .set(s.keeper_payable_q.get().ck_sub(whole_q)?);
        s.allocation_q.set(s.allocation_q.get().ck_sub(whole_q)?);
        self.custody_release(keeper, atoms)?;
        self.publish_market();
        Ok(atoms)
    }

    // ------------------------------------------------------------------ Accounting

    /// `_postPair`: the one place a trade moves positions and cash between two accounts.
    pub fn post_pair(
        &mut self,
        buyer: usize,
        seller: usize,
        lots: u64,
        tick: u16,
        b_fee: U256,
        s_fee: U256,
    ) -> R<()> {
        eros_math::prof!(b"postpair");
        if buyer == seller || !on(self.acct(buyer).registered) || !on(self.acct(seller).registered)
        {
            return Err(RiskError::BadUnits);
        }
        let (bv, sv) = (self.acct(buyer).value.get(), self.acct(seller).value.get());
        let before = positive_lots(bv.lots).ck_add(positive_lots(sv.lots))?;
        let oi = self.m.acct.oi_all_lots.get().ck_sub(before)?;
        let (nb, ns): (Value, Value) = ledger::fill(&bv, &sv, lots, tick, b_fee, s_fee)?;
        self.acct_mut(buyer).value.set(nb);
        self.acct_mut(seller).value.set(ns);
        let oi = oi.ck_add(positive_lots(nb.lots).ck_add(positive_lots(ns.lots))?)?;
        self.m.acct.oi_all_lots.set(oi);
        if oi > MAX_OI_LOTS {
            return Err(RiskError::BadUnits);
        }
        for i in [buyer, seller] {
            let a = self.acct_mut(i);
            a.position_version = a.position_version.ck_add(1)?;
        }
        let fees = b_fee.ck_add(s_fee)?;
        let s = &mut self.m.acct;
        s.protocol_fee_q.set(s.protocol_fee_q.get().ck_add(fees)?);
        self.replace_deficits(buyer)?;
        self.replace_deficits(seller)?;
        self.publish_account(buyer);
        self.publish_account(seller);
        let (bo, so) = (self.acct(buyer).owner, self.acct(seller).owner);
        self.host.emit(Event::PairedPosting {
            buyer: bo,
            seller: so,
            lots,
            tick,
            fees_q: fees,
        });
        Ok(())
    }
}
