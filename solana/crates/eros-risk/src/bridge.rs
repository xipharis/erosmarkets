//! `RiskAccountingBridge` (contracts/src/engine/RiskAccountingBridge.sol): the risk layer's
//! accounting port (`_acct*`) implemented on Person A's functions, and A's decision/context ports
//! (`_riskContext`, `_riskAccept`) answered by the risk layer. The bridge never sets a balance.
//!
//! Trader ids: id = registry index + 1 (row + 1). The halt and settlement half of the bridge is
//! in `settlement`.

use crate::clearing::{ActionKind, Context, Decision, PairInput};
use crate::engine::{Auth, Engine, AUTH_LIQUIDATION, AUTH_NONE, AUTH_TAKEOVER, AUTH_TRADE};
use crate::error::{RiskError, R};
use crate::host::Host;
use crate::pod::{on, Addr};
use bytemuck::bytes_of;
use eros_math::admission::{CoverageInput, OrderSums};
use eros_math::funding::{self, Tariff};
use eros_math::ledger::{self, Orders, Value};
use eros_math::num::{cash, position, positive, signed, Ck};
use eros_math::types::{AccountingState, PricingMode};
use eros_math::{I256, U256};

/// `IAccountingPort.AccountView`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AccountView {
    pub cash_q: I256,
    pub lots: I256,
    pub order_epoch: u64,
    pub position_version: u64,
    pub registered: bool,
}

/// `IAccountingPort.AccrualView`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccrualView {
    pub cutoff: u64,
    pub accounting_epoch_id: u64,
    pub funding_index: I256,
    pub state: AccountingState,
    pub premium_tariff_hash: [u8; 32],
    pub market_order_epoch: u64,
}

/// `IAccountingPort.FillDelta`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillDelta {
    pub maker: u32,
    pub taker: u32,
    pub taker_buys: bool,
    pub lots: u64,
    /// The maker's tick.
    pub tick: u16,
    pub maker_fee_q: U256,
    pub taker_fee_q: U256,
}

/// `IAccountingPort.JobProgress`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobProgress {
    pub cursor: u64,
    pub count: u64,
    pub done: bool,
}

/// `RiskAccountingBridge.PreviewAccrual`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewAccrual {
    pub funding_index: I256,
    pub funding_stop: u64,
    pub cutoff: u64,
    pub reserve_cash_q: I256,
    pub cushion_q: U256,
    pub budget_q: U256,
}

/// `_orders(sums)`.
pub fn orders_of(s: &OrderSums) -> Orders {
    Orders {
        bid_lots: s.bid_lots,
        bid_value_q: s.bid_value_q,
        ask_lots: s.ask_lots,
        ask_value_q: s.ask_value_q,
        fee_cap_q: s.fee_cap_q,
    }
}

/// `_conservativeSums`: worst price extrema for aggregates the risk layer never saw.
pub fn conservative_sums(o: &Orders) -> OrderSums {
    let mut s = OrderSums {
        bid_lots: o.bid_lots,
        bid_value_q: o.bid_value_q,
        ask_lots: o.ask_lots,
        ask_value_q: o.ask_value_q,
        fee_cap_q: o.fee_cap_q,
        ..OrderSums::default()
    };
    if o.bid_lots != 0 {
        s.max_bid_tick = 999;
    }
    if o.ask_lots != 0 {
        s.min_ask_tick = 1;
    }
    s
}

impl<H: Host> Engine<'_, H> {
    // ------------------------------------------------------------------ ids

    /// `_addr(id)` as a row.
    pub fn row_of_id(&self, id: u32) -> R<usize> {
        eros_math::prof!(b"rowof");
        let n = self.m.acct.participant_count;
        if id == 0 || u64::from(id) > n {
            return Err(RiskError::UnknownTrader(id));
        }
        usize::try_from(id.ck_sub(1)?).map_err(|_| RiskError::Arith)
    }

    /// `_remember(id, who)`.
    pub fn remember(&mut self, row: usize) {
        self.rows[row].risk.seen = 1;
    }

    /// `traderIdOf(owner)`: 0 until the risk layer has seen the trader.
    pub fn trader_id_of(&self, owner: &Addr) -> u32 {
        match self.row_of(owner) {
            Some(i) if on(self.rows[i].risk.seen) => id_of(i),
            _ => 0,
        }
    }

    /// `BookRiskEngine._traderOf(owner)`: the engine id of an allocated account.
    pub fn trader_of(&mut self, owner: &Addr) -> R<u32> {
        let i = self.row_of(owner).ok_or(RiskError::UnknownTrader(0))?;
        self.remember(i);
        Ok(id_of(i))
    }

    // ------------------------------------------------------------------ helpers

    /// `_bridgeCutoff`: the legal economic cutoff for touches in the current state.
    pub fn bridge_cutoff(&self) -> u64 {
        let s = &self.m.acct;
        if s.work() != AccountingState::Ready {
            return s.sweep_cutoff;
        }
        self.clock().min(s.epoch.end)
    }

    fn authorize(&mut self, kind: u8, a: Addr, b: Addr, fee_a: U256, fee_b: U256) {
        self.auth = Auth {
            kind,
            a,
            b,
            fee_a,
            fee_b,
        };
    }

    fn clear_auth(&mut self) {
        self.auth = Auth {
            kind: AUTH_NONE,
            ..Auth::default()
        };
    }

    fn tariff_hash(&self) -> [u8; 32] {
        self.host
            .hash(&[b"eros.risk.tariff.v1", bytes_of(&self.m.acct.tariff)])
    }

    // ------------------------------------------------------------------ A -> B ports

    /// `_riskContext`: A's context from B's frozen pricing context. Mark recovery cannot
    /// extend an unstopped epoch's historical funding permission.
    pub fn risk_context(&self) -> R<Context> {
        let r = self.pricing_context()?;
        let at = self.clock();
        let fresh = if r.mark_ok && (on(self.m.acct.epoch.stopped) || r.funding_fresh_through >= at)
        {
            at
        } else {
            r.funding_fresh_through
        };
        Ok(Context {
            at,
            fresh_through: fresh,
            version: r.risk_version,
            mark_available: r.mark_ok,
            mark_wad: if r.mark_ok { r.mark_wad } else { U256::ZERO },
        })
    }

    /// `_riskAccept`: B authorizes exactly the posting it is about to request.
    pub fn risk_accept(&self, d: &Decision) -> R<bool> {
        let a = &self.auth;
        Ok(match d.kind {
            ActionKind::Release => self.accept_release(d)?,
            ActionKind::Trade => {
                a.kind == AUTH_TRADE
                    && ((d.owner == a.a && d.counterparty == a.b)
                        || (d.owner == a.b && d.counterparty == a.a))
            }
            ActionKind::Takeover => a.kind == AUTH_TAKEOVER && d.owner == a.a,
            ActionKind::Liquidation => {
                if a.kind != AUTH_LIQUIDATION {
                    false
                } else if d.owner == a.a {
                    d.fees_q <= a.fee_a
                } else if d.owner == a.b {
                    d.fees_q <= a.fee_b
                } else {
                    false
                }
            }
            // RESERVATION and RESERVE_UNWIND have no B path in v1.
            ActionKind::Reservation | ActionKind::ReserveUnwind => false,
        })
    }

    /// `_acceptRelease`: B's guarded release decision over A's post-release state.
    fn accept_release(&self, d: &Decision) -> R<bool> {
        let row = self.row_of(&d.owner).ok_or(RiskError::BadState)?;
        let sums = if on(self.rows[row].risk.seen) {
            self.res_sums(id_of(row))
        } else {
            conservative_sums(&d.after_orders)
        };
        let d_cash = d.after.cash_q.ck_sub(d.before.cash_q)?;
        let cov = self.coverage_for(row, &sums, d_cash, I256::ZERO)?;
        let (ok, _) =
            self.risk_release_decision(d.after.cash_q, I256::from(d.after.lots), &sums, &cov)?;
        Ok(ok)
    }

    // ------------------------------------------------------------------ B -> A: trading

    /// `_acctBeginAction`.
    pub fn acct_begin_action(&mut self) -> R<AccrualView> {
        if self.live_for_accounting() {
            let fresh = self.pricing_context()?.funding_fresh_through;
            let now = self.clock();
            self.advance_funding(now, fresh)?;
        }
        Ok(AccrualView {
            cutoff: self.bridge_cutoff(),
            accounting_epoch_id: self.m.acct.epoch.id,
            funding_index: self.m.acct.funding_f_q.get(),
            state: self.acct_accounting_state(),
            premium_tariff_hash: self.tariff_hash(),
            market_order_epoch: self.m.acct.market_order_epoch,
        })
    }

    /// `_acctTouch`: nothing accrues before activation.
    pub fn acct_touch(&mut self, trader: u32) -> R<()> {
        let row = self.row_of_id(trader)?;
        self.remember(row);
        if !on(self.m.acct.active) {
            return Ok(());
        }
        let cutoff = self.bridge_cutoff();
        self.touch_acct(row, cutoff)
    }

    /// `_acctAccount`: a zero view for an unknown id.
    pub fn acct_account(&self, trader: u32) -> AccountView {
        let Ok(row) = self.row_of_id(trader) else {
            return AccountView::default();
        };
        let a = self.acct(row);
        AccountView {
            cash_q: a.value.cash_q.get(),
            lots: I256::from(a.value.lots.get()),
            order_epoch: a.order_epoch,
            position_version: a.position_version,
            registered: true,
        }
    }

    /// `_acctCoverage`.
    pub fn acct_coverage(
        &self,
        trader: u32,
        sums: &OrderSums,
        d_cash_q: I256,
        d_lots: I256,
    ) -> R<CoverageInput> {
        let row = self.row_of_id(trader)?;
        self.coverage_for(row, sums, d_cash_q, d_lots)
    }

    /// `_coverageFor`: order-aware deficits of the hypothetical account, the 2% cap of the
    /// reserve seed, and both reserve inequalities with only this account's contribution swapped.
    pub fn coverage_for(
        &self,
        row: usize,
        sums: &OrderSums,
        d_cash_q: I256,
        d_lots: I256,
    ) -> R<CoverageInput> {
        eros_math::prof!(b"covfor");
        let a = self.acct(row);
        let v = Value {
            lots: position(I256::from(a.value.lots.get()).ck_add(d_lots)?)?,
            cash_q: cash(a.value.cash_q.get().ck_add(d_cash_q)?)?,
        };
        let (d0, d1) = ledger::deficits(&v, &orders_of(sums))?;
        let (s0, s1) = self.coverage_slacks()?;
        let s0 = s0.ck_add(signed(a.deficit0.get())?)?.ck_sub(signed(d0)?)?;
        let s1 = s1.ck_add(signed(a.deficit1.get())?)?.ck_sub(signed(d1)?)?;
        Ok(CoverageInput {
            d0_q: d0,
            d1_q: d1,
            deficit_cap_q: self.m.acct.reserve_cap_base_q.get().ck_div(U256::new(50))?,
            market_ok: s0 >= I256::ZERO && s1 >= I256::ZERO,
        })
    }

    /// `_acctReplaceContribution`: unchanged aggregates in the current epoch are a no-op.
    pub fn acct_replace_contribution(&mut self, trader: u32, sums: &OrderSums) -> R<()> {
        eros_math::prof!(b"replcon");
        let row = self.row_of_id(trader)?;
        self.remember(row);
        let next = orders_of(sums);
        let a = self.acct(row);
        if a.orders.get() == next && a.reservation_market_epoch == self.m.acct.market_order_epoch {
            return Ok(());
        }
        let epoch = a.order_epoch;
        let c = self.checked_context()?;
        self.replace_reservations(row, next, epoch, &c)
    }

    /// `_sides(d)`: (buyer row, seller row, buyer fee, seller fee).
    fn sides(&self, d: &FillDelta) -> R<(usize, usize, U256, U256)> {
        let maker = self.row_of_id(d.maker)?;
        let taker = self.row_of_id(d.taker)?;
        Ok(if d.taker_buys {
            (taker, maker, d.taker_fee_q, d.maker_fee_q)
        } else {
            (maker, taker, d.maker_fee_q, d.taker_fee_q)
        })
    }

    /// `_acctPostFill`.
    pub fn acct_post_fill(&mut self, d: &FillDelta) -> R<()> {
        let (buyer, seller, b_fee, s_fee) = self.sides(d)?;
        let (bo, so) = (self.acct(buyer).owner, self.acct(seller).owner);
        self.authorize(AUTH_TRADE, bo, so, U256::ZERO, U256::ZERO);
        let p = PairInput {
            buyer,
            seller,
            lots: d.lots,
            tick: d.tick,
            buyer_fee: b_fee,
            seller_fee: s_fee,
            buyer_orders: self.acct(buyer).orders.get(),
            seller_orders: self.acct(seller).orders.get(),
        };
        let c = self.checked_context()?;
        self.paired_fill(&p, &c)?;
        self.clear_auth();
        Ok(())
    }

    /// `_acctAccountingState`: an ended epoch whose rollover has not begun, and a market not yet
    /// active, both read as ROLLOVER_SWEEP so the risk layer rejects trading.
    pub fn acct_accounting_state(&self) -> AccountingState {
        let s = &self.m.acct;
        if on(s.halted) {
            return s.work();
        }
        if !on(s.active) {
            return AccountingState::RolloverSweep;
        }
        if s.work() == AccountingState::Ready && self.clock() >= s.epoch.end {
            return AccountingState::RolloverSweep;
        }
        s.work()
    }

    /// `_acctBumpAccountOrderEpoch`.
    pub fn acct_bump_account_order_epoch(&mut self, trader: u32) -> R<u64> {
        let row = self.row_of_id(trader)?;
        self.cancel_reservations(row)?;
        Ok(self.acct(row).order_epoch)
    }

    /// `_previewAccrual`: the funding step `_advanceFunding` would post at `at` (B-D02).
    pub fn preview_accrual(&self, at: u64) -> R<PreviewAccrual> {
        eros_math::prof!(b"pvaccr");
        let s = &self.m.acct;
        let mut p = PreviewAccrual {
            funding_index: s.funding_f_q.get(),
            funding_stop: s.epoch.stop,
            cutoff: if s.work() == AccountingState::Ready {
                at.min(s.epoch.end)
            } else {
                s.sweep_cutoff
            },
            reserve_cash_q: s.reserve.cash_q.get(),
            cushion_q: s.funding_cushion_q.get(),
            budget_q: s.funding_budget_q.get(),
        };
        if !self.live_for_accounting() || on(s.epoch.stopped) {
            return Ok(p);
        }
        let step = self.funding_step(at, self.funding_fresh_through())?;
        let d = step.delta;
        p.funding_index = p.funding_index.ck_add(d.index_q)?;
        p.reserve_cash_q = cash(p.reserve_cash_q.ck_sub(d.reserve_payment_q)?)?;
        p.cushion_q = p.cushion_q.ck_add(d.trader_payer_q)?;
        p.budget_q = p.budget_q.ck_sub(d.flow_q)?;
        if step.stops {
            p.funding_stop = s.epoch.last.ck_add(d.seconds_accrued)?;
        }
        Ok(p)
    }

    fn preview_charges(&self, row: usize, p: &PreviewAccrual) -> R<(I256, U256)> {
        self.projected_touch(row, p.funding_index, p.funding_stop, p.cutoff)
    }

    /// `_acctPreviewAccount`: the account as a touch at `at` would leave it.
    pub fn acct_preview_account(&self, trader: u32, at: u64) -> R<AccountView> {
        let mut v = self.acct_account(trader);
        if !on(self.m.acct.active) || !v.registered {
            return Ok(v);
        }
        let row = self.row_of_id(trader)?;
        let (funding_q, premium_q) = self.preview_charges(row, &self.preview_accrual(at)?)?;
        v.cash_q = cash(v.cash_q.ck_sub(funding_q)?.ck_sub(signed(premium_q)?)?)?;
        if self.acct(row).reservation_market_epoch != self.m.acct.market_order_epoch {
            v.order_epoch = v.order_epoch.ck_add(1)?;
        }
        Ok(v)
    }

    /// `_acctPreviewCoverage`: coverage after the projected touch at `at`.
    pub fn acct_preview_coverage(
        &self,
        trader: u32,
        sums: &OrderSums,
        d_cash_q: I256,
        d_lots: I256,
        at: u64,
    ) -> R<CoverageInput> {
        eros_math::prof!(b"prevcov");
        let row = self.row_of_id(trader)?;
        if !on(self.m.acct.active) {
            return self.coverage_for(row, sums, d_cash_q, d_lots);
        }
        let a = self.acct(row);
        let p = self.preview_accrual(at)?;
        let (funding_q, premium_q) = self.preview_charges(row, &p)?;
        let value = Value {
            lots: position(I256::from(a.value.lots.get()).ck_add(d_lots)?)?,
            cash_q: cash(
                a.value
                    .cash_q
                    .get()
                    .ck_sub(funding_q)?
                    .ck_sub(signed(premium_q)?)?
                    .ck_add(d_cash_q)?,
            )?,
        };
        let (d0, d1) = ledger::deficits(&value, &orders_of(sums))?;
        let s = &self.m.acct;
        let reserve = Value {
            lots: s.reserve.lots.get(),
            cash_q: cash(p.reserve_cash_q.ck_add(signed(premium_q)?)?)?,
        };
        let (s0, s1) = ledger::slacks(
            &reserve,
            s.deficit_sum0.get().ck_sub(a.deficit0.get())?.ck_add(d0)?,
            s.deficit_sum1.get().ck_sub(a.deficit1.get())?.ck_add(d1)?,
            p.cushion_q.ck_sub(positive(funding_q))?,
            p.budget_q,
        )?;
        Ok(CoverageInput {
            d0_q: d0,
            d1_q: d1,
            deficit_cap_q: s.reserve_cap_base_q.get().ck_div(U256::new(50))?,
            market_ok: s0 >= I256::ZERO && s1 >= I256::ZERO,
        })
    }

    /// `_acctProjectedAccrual` (previews only; never an authorization).
    pub fn acct_projected_accrual(&self, trader: u32, at: u64) -> R<(I256, U256)> {
        let Ok(row) = self.row_of_id(trader) else {
            return Ok((I256::ZERO, U256::ZERO));
        };
        if !on(self.m.acct.active) {
            return Ok((I256::ZERO, U256::ZERO));
        }
        self.preview_charges(row, &self.preview_accrual(at)?)
    }

    // ------------------------------------------------------------------ B -> A: liquidation

    /// `_acctTakeover`.
    pub fn acct_takeover(&mut self, trader: u32) -> R<()> {
        let row = self.row_of_id(trader)?;
        let who = self.acct(row).owner;
        self.authorize(AUTH_TAKEOVER, who, [0; 32], U256::ZERO, U256::ZERO);
        let c = self.checked_context()?;
        self.takeover(row, &c)?;
        self.clear_auth();
        Ok(())
    }

    /// `_acctPostLiquidationFill`: post the forced fill fee-free, then charge A's close fee only
    /// within B's allowance; returns what was charged.
    pub fn acct_post_liquidation_fill(
        &mut self,
        d: &FillDelta,
        allowed_fee_q: U256,
        keeper: &Addr,
    ) -> R<U256> {
        let target = self.row_of_id(d.taker)?;
        let before = self.acct(target).value.get();
        let before_version = self.acct(target).position_version;
        self.acct_post_fill(&FillDelta {
            taker_fee_q: U256::ZERO,
            ..*d
        })?;
        if allowed_fee_q == U256::ZERO {
            return Ok(U256::ZERO);
        }
        let who = self.acct(target).owner;
        self.authorize(AUTH_LIQUIDATION, who, [0; 32], allowed_fee_q, U256::ZERO);
        let c = self.checked_context()?;
        let charged = self.charge_close_fee(target, &before, before_version, d.lots, keeper, &c)?;
        self.clear_auth();
        Ok(charged)
    }

    /// `_acctPostPairLiquidation`.
    pub fn acct_post_pair_liquidation(&mut self, d: &FillDelta, keeper: &Addr) -> R<U256> {
        let (buyer, seller, b_fee, s_fee) = self.sides(d)?;
        let (bo, so) = (self.acct(buyer).owner, self.acct(seller).owner);
        self.authorize(AUTH_LIQUIDATION, bo, so, b_fee, s_fee);
        let p = PairInput {
            buyer,
            seller,
            lots: d.lots,
            tick: d.tick,
            buyer_fee: U256::ZERO,
            seller_fee: U256::ZERO,
            buyer_orders: Orders::default(),
            seller_orders: Orders::default(),
        };
        let c = self.checked_context()?;
        let charged = self.liquidation_pair(&p, keeper, &c)?;
        self.clear_auth();
        Ok(charged)
    }

    /// `_acctFloorBegin`.
    pub fn acct_floor_begin(&mut self) -> R<u64> {
        let c = self.checked_context()?;
        self.begin_floor(&c)?;
        Ok(self.m.acct.sweep_count)
    }

    /// `_acctFloorPage`: one floor page; counts the takeovers it performed.
    pub fn acct_floor_page(&mut self, max_accounts: u64) -> R<(JobProgress, u64)> {
        if max_accounts == 0 || max_accounts > 32 {
            return Err(RiskError::BadState);
        }
        let start = self.m.acct.cursor;
        let end = start.ck_add(max_accounts)?.min(self.m.acct.sweep_count);
        let mut versions = [0u64; 32];
        for (k, i) in (start..end).enumerate() {
            versions[k] = self
                .acct(usize::try_from(i).map_err(|_| RiskError::Arith)?)
                .position_version;
        }
        let complete =
            self.floor_page(u8::try_from(max_accounts).map_err(|_| RiskError::Arith)?)?;
        let mut takeovers = 0u64;
        for (k, i) in (start..end).enumerate() {
            let row = usize::try_from(i).map_err(|_| RiskError::Arith)?;
            if self.acct(row).position_version != versions[k] {
                takeovers = takeovers.ck_add(1)?;
            }
        }
        Ok((
            JobProgress {
                cursor: self.m.acct.cursor,
                count: self.m.acct.sweep_count,
                done: complete,
            },
            takeovers,
        ))
    }

    /// `_acctEpochBounds`: (active epoch end, frozen rollover cutoff or 0).
    pub fn acct_epoch_bounds(&self) -> (u64, u64) {
        let s = &self.m.acct;
        let end = if on(s.active) {
            s.epoch.end
        } else {
            s.scheduled_t
        };
        let frozen = if s.work() == AccountingState::RolloverSweep {
            s.sweep_cutoff
        } else {
            0
        };
        (end, frozen)
    }

    // ------------------------------------------------------------------ keeper / governance

    /// `_currentTariff`.
    pub fn current_tariff(&self) -> Tariff {
        let p = self.effective_params(self.clock());
        Tariff {
            hazard0_wad_per_day: p.p.hazard0_wad_per_day.get(),
            hazard1_wad_per_day: p.p.hazard1_wad_per_day.get(),
            load_wad: self.m.cfg.premium_load_wad.get(),
        }
    }

    /// `_openingRate` (DEC-02): only with the funding feature, normal pricing and a valid index
    /// and mark at the opening.
    pub fn opening_rate(&self) -> R<I256> {
        if !on(self.m.acct.funding_feature_enabled) {
            return Ok(I256::ZERO);
        }
        let c = self.pricing_context()?;
        if c.pricing_mode != PricingMode::NormalPricing
            || !c.mark_ok
            || !c.index_ok
            || c.funding_frozen
        {
            return Ok(I256::ZERO);
        }
        Ok(funding::rate(c.mark_wad, c.index_wad)?)
    }

    /// `activateMarket()` (governance), with `BookRiskEngine`'s reserve-seed requirement.
    pub fn activate_market(&mut self, caller: &Addr) -> R<()> {
        if self.m.cfg.listing.deployment_cap_x.get() > U256::ONE
            && self.m.acct.reserve.cash_q.get() <= I256::ZERO
        {
            return Err(RiskError::ReserveSeedRequired);
        }
        self.only_governance(caller)?;
        self.risk_epoch_opened_with_guards()?;
        let t = self.current_tariff();
        self.activate_acct(I256::ZERO, t)
    }

    /// `beginRollover()` (permissionless).
    pub fn begin_rollover(&mut self) -> R<()> {
        let c = self.checked_context()?;
        self.begin_rollover_acct(&c)
    }

    /// `finishRollover()` (permissionless).
    pub fn finish_rollover(&mut self) -> R<()> {
        self.risk_epoch_opened_with_guards()?;
        let rate = self.opening_rate()?;
        let t = self.current_tariff();
        let fresh = self.pricing_context()?.funding_fresh_through;
        self.finish_rollover_acct(rate, t, fresh)
    }
}

/// Engine trader id of row `i`.
pub fn id_of(i: usize) -> u32 {
    u32::try_from(i)
        .map(|v| v.saturating_add(1))
        .unwrap_or(u32::MAX)
}
