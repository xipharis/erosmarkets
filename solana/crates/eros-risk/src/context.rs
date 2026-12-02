//! `RiskPricing` and `SourceGuards` (contracts/src/pricing/), plus the bridge's freshness hook
//! (`RiskAccountingBridge._onFreshnessAdvance`), which is port-free.
//!
//! The per-action `RiskContext` freezes prices, stage and versions; it never carries cash, OI,
//! budgets or coverage. It is recomputed wherever the Solidity recomputes it.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::on;
use crate::state::{BASIS, INDEX, PERP};
use eros_math::lifecycle::{self, Admission};
use eros_math::num::{abs, Ck};
use eros_math::pricing::{self, MarkInputs, PERP_WINDOW};
use eros_math::types::{AccountingState, PricingMode, Stage};
use eros_math::{I256, U256};

/// `PricingMath.WAD_PER_TICK`.
const WAD_PER_TICK: U256 = U256::new(1_000_000_000_000_000);

/// `RiskContext` (spec §3.3 step 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RiskContext {
    pub economic_time: u64,
    pub scheduled_t: u64,
    pub listed_at: u64,
    pub secs_to_t: u64,
    pub stage: Stage,
    pub full_backing_by_time: bool,
    pub funding_frozen: bool,
    pub legacy_takeover_window: bool,
    pub halted: bool,
    pub pricing_mode: PricingMode,
    pub index_ok: bool,
    pub index_wad: U256,
    pub mark_ok: bool,
    /// Normal mark; unavailable is `mark_ok == false`, never a zero price.
    pub mark_wad: U256,
    pub admission: Admission,
    pub risk_version: u64,
    pub profile_hash: [u8; 32],
    pub funding_fresh_through: u64,
    pub monitor_restricted: bool,
}

fn mode_of(b: u8) -> PricingMode {
    if b == PricingMode::NormalPricing as u8 {
        PricingMode::NormalPricing
    } else {
        PricingMode::Bootstrap
    }
}

impl<H: Host> Engine<'_, H> {
    pub fn pricing_mode(&self) -> PricingMode {
        mode_of(self.m.risk.pricing_mode)
    }

    /// `_initRiskPricing`.
    pub fn init_risk_pricing(
        &mut self,
        listed_at: u64,
        bootstrap_band_wad: U256,
        profile_hash: [u8; 32],
    ) -> R<()> {
        self.thaw_pricing();
        let r = &mut self.m.risk;
        r.listed_at = listed_at;
        r.bootstrap_band_wad.set(bootstrap_band_wad);
        r.pricing_mode = PricingMode::Bootstrap as u8;
        r.risk_version = 1;
        r.profile_hash = profile_hash;
        let t = self.m.acct.scheduled_t;
        self.init_store(t)
    }

    // ------------------------------------------------------------------ hooks other modules own

    /// `_earlyHaltAt` (ResolutionIngress).
    pub fn early_halt_at(&self) -> u64 {
        self.m.risk.early_halt
    }

    /// `_monitorRestricted` (MonitorPolicy): the monitor flag or a movement restriction.
    pub fn monitor_restricted(&self) -> bool {
        on(self.m.risk.monitor_flag) || on(self.m.risk.movement_restricted)
    }

    /// `_claimsReady` (SettlementController).
    pub fn claims_ready(&self) -> bool {
        on(self.m.risk.claims_enabled)
    }

    // ------------------------------------------------------------------ context

    /// `_pricingContext`, through the per-instruction memo (see `Engine::pmemo`).
    pub fn pricing_context(&self) -> R<RiskContext> {
        if let Some(c) = self.pmemo.get() {
            debug_assert_eq!(
                Ok(c),
                self.pricing_context_fresh(),
                "pricing memo is stale: a writer of a pricing input did not empty it"
            );
            return Ok(c);
        }
        self.pricing_context_fresh()
    }

    /// Fill the `_pricingContext` memo (end of `risk_begin_action`).
    pub(crate) fn memo_pricing(&self, c: RiskContext) {
        self.pmemo.set(Some(c));
    }

    /// Empty the memo: called first by every method that writes a pricing input.
    #[inline(always)]
    pub(crate) fn thaw_pricing(&self) {
        self.pmemo.set(None);
    }

    /// `_pricingContext`, computed.
    pub fn pricing_context_fresh(&self) -> R<RiskContext> {
        eros_math::prof!(b"pricectx");
        let now = self.clock();
        let t = self.m.acct.scheduled_t;
        let monitor = self.monitor_restricted();
        let v = lifecycle::derive_stage(now, t, self.early_halt_at(), monitor, self.claims_ready());
        let mode = self.pricing_mode();
        let m = self.mark_inputs(now)?;
        let listed = self.m.risk.listed_at;
        let mark = pricing::mark(&m, U256::from(now), U256::from(t), U256::from(listed))?;
        let mark_ok = mark.is_some() && mode == PricingMode::NormalPricing;
        let (_, admission) = lifecycle::pricing_transition(
            mode,
            false,
            m.index_ok,
            m.basis_ok,
            m.perp_twap_ok,
            m.perp_live_ok,
            v.halted,
        );
        Ok(RiskContext {
            economic_time: now,
            scheduled_t: t,
            listed_at: listed,
            secs_to_t: t.saturating_sub(now),
            stage: v.stage,
            full_backing_by_time: v.full_backing_by_time,
            funding_frozen: v.funding_frozen,
            legacy_takeover_window: v.legacy_takeover_window,
            halted: v.halted,
            pricing_mode: mode,
            index_ok: m.index_ok,
            index_wad: m.index_wad,
            mark_ok,
            mark_wad: if mark_ok {
                mark.unwrap_or(U256::ZERO)
            } else {
                U256::ZERO
            },
            admission,
            risk_version: self.m.risk.risk_version,
            profile_hash: self.m.risk.profile_hash,
            funding_fresh_through: self.funding_fresh_through(),
            monitor_restricted: monitor,
        })
    }

    /// `_markInputs`.
    pub fn mark_inputs(&self, now: u64) -> R<MarkInputs> {
        let p = self.profile();
        let idx = self.window_twap(INDEX, now, p.index_window())?;
        let bas = self.window_twap(BASIS, now, p.basis_window())?;
        let prp = self.window_twap(PERP, now, PERP_WINDOW)?;
        let live = self.value_at(PERP, now)?;
        let index_ok = idx.available && idx.twap_wad > I256::ZERO;
        let perp_twap_ok = prp.available && prp.twap_wad > I256::ZERO;
        let perp_live_ok = matches!(live, Some(v) if v > I256::ZERO);
        Ok(MarkInputs {
            index_ok,
            index_wad: if index_ok {
                idx.twap_wad.as_u256()
            } else {
                U256::ZERO
            },
            basis_ok: bas.available,
            basis_twap_wad: bas.twap_wad,
            perp_twap_ok,
            perp_twap_wad: if perp_twap_ok {
                prp.twap_wad.as_u256()
            } else {
                U256::ZERO
            },
            perp_live_ok,
            perp_live_wad: match live {
                Some(v) if perp_live_ok => v.as_u256(),
                _ => U256::ZERO,
            },
        })
    }

    /// `_warmupIndexPoint`: FastTestnet BOOTSTRAP before the first complete INDEX window, the
    /// latest fresh depth-valid INDEX point. It centres warm-up quotes only; it never prices a fill.
    pub fn warmup_index_point(&self, c: &RiskContext) -> R<Option<U256>> {
        if c.index_ok
            || c.halted
            || c.pricing_mode != PricingMode::Bootstrap
            || !self.profile().fast_startup()
        {
            return Ok(None);
        }
        Ok(match self.value_at(INDEX, c.economic_time)? {
            Some(p) if p > I256::ZERO => Some(p.as_u256()),
            _ => None,
        })
    }

    /// `_bandReference`: the INDEX TWAP, else the warm-up point.
    pub fn band_reference(&self, c: &RiskContext) -> R<Option<U256>> {
        if c.index_ok {
            return Ok(Some(c.index_wad));
        }
        self.warmup_index_point(c)
    }

    /// `_checkBootstrapBand`: price inside [I - band, I + band].
    pub fn check_bootstrap_band(&self, c: &RiskContext, tick: u16) -> R<()> {
        if !c.index_ok {
            return Err(RiskError::OutsideBootstrapBand);
        }
        let p = U256::from(tick).ck_mul(WAD_PER_TICK)?;
        let band = self.m.risk.bootstrap_band_wad.get();
        let lo = c.index_wad.saturating_sub(band);
        let hi = c.index_wad.ck_add(band)?;
        if p < lo || p > hi {
            return Err(RiskError::OutsideBootstrapBand);
        }
        Ok(())
    }

    /// `_leveragedAllowed`.
    pub fn leveraged_allowed(c: &RiskContext) -> bool {
        c.admission == Admission::Leveraged && c.mark_ok && !c.halted
    }

    /// `_markLiquidationAllowed`: a stale mark is never evidence.
    pub fn mark_liquidation_allowed(c: &RiskContext) -> bool {
        c.mark_ok && c.pricing_mode == PricingMode::NormalPricing && !c.halted
    }

    /// `_stageRiskProfile`: activates only at the next completed epoch.
    pub fn stage_risk_profile(&mut self, profile_hash: [u8; 32]) {
        self.thaw_pricing();
        self.m.risk.staged_profile_hash = profile_hash;
        self.m.risk.has_staged_profile = 1;
    }

    /// `_onEpochOpening`: apply a staged profile, then promote pricing if every window is valid.
    pub fn on_epoch_opening(&mut self) -> R<PricingMode> {
        self.thaw_pricing();
        let now = self.clock();
        if on(self.m.risk.has_staged_profile) {
            let r = &mut self.m.risk;
            r.profile_hash = r.staged_profile_hash;
            r.has_staged_profile = 0;
            r.risk_version = r.risk_version.ck_add(1)?;
            let e = Event::RiskProfileActivated {
                risk_version: r.risk_version,
                profile_hash: r.profile_hash,
                effective_at: now,
            };
            self.host.emit(e);
        }
        self.promote_pricing(true)?;
        Ok(self.pricing_mode())
    }

    /// `_activatePricing`: FastTestnet one-time BOOTSTRAP -> NORMAL as soon as every window is
    /// valid, without waiting for an epoch opening.
    pub fn activate_pricing_core(&mut self) -> R<()> {
        self.thaw_pricing();
        let fast = self.profile().fast_startup();
        let (halted, changed) = self.promote_pricing(fast)?;
        if halted || !changed {
            return Err(RiskError::PricingActivationUnavailable);
        }
        Ok(())
    }

    /// `_promotePricing`.
    fn promote_pricing(&mut self, promotion_point: bool) -> R<(bool, bool)> {
        self.thaw_pricing();
        let now = self.clock();
        let m = self.mark_inputs(now)?;
        let t = self.m.acct.scheduled_t;
        let halted = lifecycle::derive_stage(now, t, self.early_halt_at(), false, false).halted;
        let mode = self.pricing_mode();
        let (next, _) = lifecycle::pricing_transition(
            mode,
            promotion_point,
            m.index_ok,
            m.basis_ok,
            m.perp_twap_ok,
            m.perp_live_ok,
            halted,
        );
        let changed = next != mode;
        if changed {
            self.m.risk.pricing_mode = next as u8;
            let rv = self.m.risk.risk_version;
            self.host.emit(Event::PricingModeChanged {
                mode: next as u8,
                at: now,
                risk_version: rv,
            });
        }
        Ok((halted, changed))
    }

    // ------------------------------------------------------------------ SourceGuards

    /// `_guardsOnEpochOpening`: reset the latch; an epoch opened stale gets no funding.
    pub fn guards_on_epoch_opening(&mut self, epoch_start: u64) {
        self.thaw_pricing();
        let r = &mut self.m.risk;
        r.guard_epoch_start = epoch_start;
        r.epoch_fresh_stop = 0;
        if r.fresh_through < epoch_start {
            r.epoch_fresh_stop = epoch_start;
        }
    }

    /// `_onIndexObservation` (MonitorPolicy → SourceGuards → ObservationStore).
    pub fn on_index_observation(&mut self, t: u64, mid_wad: U256, valid: bool) -> R<()> {
        self.thaw_pricing();
        let old = self.m.risk.fresh_through;
        self.on_freshness_advance(old)?;
        if !valid {
            // A new sample ends the previous carry; an invalid one adds no coverage.
            if t < self.m.risk.fresh_through {
                self.m.risk.fresh_through = t;
            }
            let ft = self.m.risk.fresh_through;
            self.latch_gap(ft, t);
        } else {
            let ft = self.m.risk.fresh_through;
            if t > ft && ft != 0 {
                self.latch_gap(ft, t);
            }
            self.m.risk.fresh_through = t.ck_add(self.profile().index_carry())?;
        }
        self.store_index_observation(t, mid_wad, valid)?;
        if valid {
            self.check_movement(t)?;
        }
        Ok(())
    }

    /// `_latchGap`: once a gap opens inside a funding epoch, its freshness stop stays latched.
    fn latch_gap(&mut self, gap_start: u64, resumed_at: u64) {
        self.thaw_pricing();
        let r = &mut self.m.risk;
        if gap_start >= r.guard_epoch_start && r.epoch_fresh_stop == 0 {
            r.epoch_fresh_stop = gap_start;
            let epoch_start = r.guard_epoch_start;
            self.host.emit(Event::FreshnessGap {
                gap_start,
                resumed_at,
                epoch_start,
            });
        }
    }

    /// `_checkMovement`: a move of more than 0.10 within 300 s restricts to reduce-only.
    fn check_movement(&mut self, t: u64) -> R<()> {
        self.thaw_pricing();
        if t < pricing::MOVE_LOOKBACK {
            return Ok(());
        }
        let (Some(a), Some(b)) = (
            self.value_at(INDEX, t)?,
            self.value_at(INDEX, t.ck_sub(pricing::MOVE_LOOKBACK)?)?,
        ) else {
            return Ok(());
        };
        let d = abs(a.ck_sub(b)?);
        if d > pricing::MOVE_THRESHOLD_WAD && !on(self.m.risk.movement_restricted) {
            self.m.risk.movement_restricted = 1;
            self.m.risk.movement_at = t;
            self.host.emit(Event::MovementRestriction {
                at: t,
                price_now_wad: a.as_u256(),
                price_300s_ago_wad: b.as_u256(),
            });
        }
        Ok(())
    }

    /// `_fundingFreshThrough`: the latched gap start of this epoch, else the coverage end.
    pub fn funding_fresh_through(&self) -> u64 {
        let r = &self.m.risk;
        if r.epoch_fresh_stop != 0 {
            r.epoch_fresh_stop
        } else {
            r.fresh_through
        }
    }

    /// `freshness()`.
    pub fn freshness(&self) -> (u64, u64, bool) {
        let r = &self.m.risk;
        (
            r.fresh_through,
            r.epoch_fresh_stop,
            on(r.movement_restricted),
        )
    }

    // ------------------------------------------------------------------ bridge hook

    /// `_liveForAccounting`.
    pub fn live_for_accounting(&self) -> bool {
        let s = &self.m.acct;
        on(s.active) && !on(s.halted) && s.work() == AccountingState::Ready
    }

    /// `_onFreshnessAdvance`: accrue old-epoch funding against the previous freshness endpoint
    /// before a new observation moves it.
    pub fn on_freshness_advance(&mut self, old_fresh_through: u64) -> R<()> {
        self.thaw_pricing();
        if self.live_for_accounting() && !on(self.m.acct.epoch.stopped) {
            let now = self.clock();
            self.advance_funding(now, old_fresh_through)?;
        }
        Ok(())
    }
}
