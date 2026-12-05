//! `TradePreview` (contracts/src/risk/TradePreview.sol): unit-tagged order, account and release
//! previews over the current context, running the same decision code as execution. A preview
//! never creates a funding authorization and never mutates state.

use crate::admission::{backed_only, pricing_of, TakerInput};
use crate::context::RiskContext;
use crate::engine::Engine;
use crate::error::R;
use crate::host::Host;
use eros_math::admission::{self as oa, OrderSums};
use eros_math::margin::{self, Status};
use eros_math::num::{abs, signed, Ck, Q};
use eros_math::types::{AccountingState, AdmissionMode, PricingMode, RejectCode, Side, Stage};
use eros_math::{I256, U256};

pub const PREVIEW_UNITS_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewIdentity {
    pub as_of_time: u64,
    pub risk_version: u64,
    pub profile_hash: [u8; 32],
    pub market_order_epoch: u64,
    pub stage: Stage,
    pub pricing_mode: PricingMode,
    pub accounting_state: AccountingState,
    pub index_available: bool,
    pub index_wad: U256,
    pub mark_available: bool,
    pub mark_wad: U256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderPreview {
    pub id: PreviewIdentity,
    pub rejection: RejectCode,
    pub accepted_cap_lots: u64,
    pub fee_cap_q: U256,
    pub mode: AdmissionMode,
    pub full_backing_required: bool,
    /// Marked-equity lower bound with the accepted cap included.
    pub e_min_q: I256,
    /// IM envelope with the accepted cap included (0 when fully backed).
    pub required_im_q: U256,
    pub d0_after_q: U256,
    pub d1_after_q: U256,
    pub market_coverage_after: bool,
    pub halving_steps: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccountPreview {
    pub id: PreviewIdentity,
    pub cash_q: I256,
    pub position_lots: I256,
    /// Estimate; positive = the account pays.
    pub projected_funding_q: I256,
    pub projected_premium_q: U256,
    pub projections_are_estimates: bool,
    pub e0_q: I256,
    pub e1_q: I256,
    /// Meaningful only when `id.mark_available`.
    pub mark_equity_q: I256,
    pub mm_q: U256,
    pub im_q: U256,
    pub full_backing_required: bool,
    pub status: Status,
    pub orders: OrderSums,
}

impl<H: Host> Engine<'_, H> {
    /// `_identity`.
    pub fn identity(&self, c: &RiskContext) -> PreviewIdentity {
        PreviewIdentity {
            as_of_time: c.economic_time,
            risk_version: c.risk_version,
            profile_hash: c.profile_hash,
            market_order_epoch: self.m.acct.market_order_epoch,
            stage: c.stage,
            pricing_mode: c.pricing_mode,
            accounting_state: self.acct_accounting_state(),
            index_available: c.index_ok,
            index_wad: c.index_wad,
            mark_available: c.mark_ok,
            mark_wad: c.mark_wad,
        }
    }

    /// `previewOrder`: the same decision as `_riskPrepareTaker` at this context.
    pub fn preview_order(
        &self,
        trader: u32,
        side: Side,
        limit_tick: u16,
        lots: u64,
        reduce_only: bool,
    ) -> R<OrderPreview> {
        let c = self.pricing_context()?;
        let t = TakerInput {
            trader,
            is_bid: side == Side::Buy,
            limit_tick,
            requested_lots: lots,
            reduce_only,
        };
        let d = self.taker_decision(&c, &t)?;
        let mut p = OrderPreview {
            id: self.identity(&c),
            rejection: d.reason,
            accepted_cap_lots: d.cap_lots,
            fee_cap_q: d.fee_cap_q,
            mode: d.mode,
            full_backing_required: false,
            e_min_q: I256::ZERO,
            required_im_q: U256::ZERO,
            d0_after_q: U256::ZERO,
            d1_after_q: U256::ZERO,
            market_coverage_after: false,
            halving_steps: d.steps,
        };
        if d.cap_lots == 0 {
            return Ok(p);
        }
        let s = self.with_extra(trader, t.is_bid, limit_tick, d.cap_lots, d.fee_cap_q)?;
        let cov =
            self.acct_preview_coverage(trader, &s, I256::ZERO, I256::ZERO, c.economic_time)?;
        (p.d0_after_q, p.d1_after_q, p.market_coverage_after) = (cov.d0_q, cov.d1_q, cov.market_ok);
        p.full_backing_required = backed_only(&c);
        if c.mark_ok {
            let a = self.oa_account(trader, c.economic_time)?;
            p.e_min_q = oa::e_min_q(a.cash_q, a.lots, c.mark_wad, &s)?;
            let params = self.effective_params(c.economic_time);
            let (im, full) = oa::im_upper_q(a.lots, &s, &pricing_of(&c), &params.get())?;
            p.required_im_q = im;
            p.full_backing_required = p.full_backing_required || full;
        }
        Ok(p)
    }

    /// `previewAccount`.
    pub fn preview_account(&self, trader: u32) -> R<AccountPreview> {
        let c = self.pricing_context()?;
        let a = self.acct_preview_account(trader, c.economic_time)?;
        let (funding, premium) = self.acct_projected_accrual(trader, c.economic_time)?;
        let (e0, e1) = margin::endpoints(a.cash_q, a.lots)?;
        let mut p = AccountPreview {
            id: self.identity(&c),
            cash_q: a.cash_q,
            position_lots: a.lots,
            projected_funding_q: funding,
            projected_premium_q: premium,
            projections_are_estimates: true,
            e0_q: e0,
            e1_q: e1,
            mark_equity_q: I256::ZERO,
            mm_q: U256::ZERO,
            im_q: U256::ZERO,
            full_backing_required: false,
            status: Status::Flat,
            orders: self.res_sums(trader),
        };
        if c.mark_ok && a.lots != I256::ZERO {
            let params = self.effective_params(c.economic_time);
            let m = margin::side_margin(
                abs(a.lots),
                a.lots > I256::ZERO,
                c.mark_wad,
                U256::from(c.secs_to_t),
                U256::from(c.economic_time),
                &params.get(),
            )?;
            let h = margin::health(a.cash_q, a.lots, c.mark_wad, &m)?;
            (
                p.mark_equity_q,
                p.mm_q,
                p.im_q,
                p.full_backing_required,
                p.status,
            ) = (h.mark_equity_q, h.mm_q, h.im_q, h.full_backing, h.status);
        } else if c.mark_ok {
            p.mark_equity_q = a.cash_q;
            p.status = if a.cash_q >= I256::ZERO {
                Status::Flat
            } else {
                Status::Nonpositive
            };
        }
        Ok(p)
    }

    /// `previewRelease`: the same decision as the guarded release.
    pub fn preview_release(&self, trader: u32, atoms: U256) -> R<(bool, RejectCode)> {
        let at = self.pricing_context()?.economic_time;
        let a = self.acct_preview_account(trader, at)?;
        self.release_decision(trader, a.cash_q, a.lots, atoms)
    }

    fn release_decision(
        &self,
        trader: u32,
        cash_q: I256,
        lots: I256,
        atoms: U256,
    ) -> R<(bool, RejectCode)> {
        if self.acct_accounting_state() != AccountingState::Ready {
            return Ok((false, RejectCode::BadStage));
        }
        let d_cash = I256::ZERO.ck_sub(signed(atoms.ck_mul(Q)?)?)?;
        let s = self.res_sums(trader);
        let at = self.pricing_context()?.economic_time;
        let cov = self.acct_preview_coverage(trader, &s, d_cash, I256::ZERO, at)?;
        self.risk_release_decision(cash_q.ck_add(d_cash)?, lots, &s, &cov)
    }

    /// `_usableReleaseAtoms`: the largest whole-atom release that passes the same decision.
    /// `_usableReleaseAtoms` in resumable steps (SD-46): `previewAccount`'s binary search over the release decision,
    /// at most `steps` decisions per call, from the bracket `[lo, hi]` a previous call returned (`(0, U256::MAX)` to
    /// start). `hi` is clamped to the account's upper endpoint, so the first call sets the bracket and every call
    /// narrows the same search the Solidity loop runs; the result is final when `lo == hi`. Account values are taken at
    /// each call's economic time.
    pub fn usable_release_steps(
        &self,
        trader: u32,
        lo: U256,
        hi: U256,
        steps: u32,
    ) -> R<(U256, U256)> {
        let at = self.pricing_context()?.economic_time;
        let a = self.acct_preview_account(trader, at)?;
        let (e0, e1) = margin::endpoints(a.cash_q, a.lots)?;
        let upper = e0.max(e1);
        if upper <= I256::ZERO {
            return Ok((U256::ZERO, U256::ZERO));
        }
        let mut hi = hi.min(upper.as_u256().ck_div(Q)?);
        let mut lo = lo.min(hi);
        let mut i = 0u32;
        while i < steps && lo < hi {
            let mid = lo.ck_add(hi)?.ck_add(U256::ONE)?.ck_div(U256::new(2))?;
            if self.release_decision(trader, a.cash_q, a.lots, mid)?.0 {
                lo = mid;
            } else {
                hi = mid.ck_sub(U256::ONE)?;
            }
            i = i.ck_add(1)?;
        }
        Ok((lo, hi))
    }
}
