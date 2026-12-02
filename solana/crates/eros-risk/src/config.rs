//! `RiskContextPort` and `MonitorPolicy` (contracts/src/risk/), plus `BookRiskEngine`'s stricter
//! profile validation: the immutable listing, the versioned calibration, roles, the guarded
//! release decision and the monitor's reduce-only / hazard-raise powers.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr, ZERO_ADDR};
use crate::state::{EnvelopeS, ListingS, ParamsS, MAX_ENVELOPE_BINS};
use bytemuck::bytes_of;
use eros_math::admission::{self, Account, CoverageInput, OrderSums, Pricing};
use eros_math::lifecycle::MIN_LISTING_HORIZON;
use eros_math::margin::{self, Envelope, RiskParams, Template};
use eros_math::num::{Ck, WAD};
use eros_math::types::RejectCode;
use eros_math::{I256, U256};

pub const L_HORIZON_MIN: u8 = 1;
pub const L_HORIZON_VOID: u8 = 2;
pub const L_FALLBACK: u8 = 3;
pub const L_ADDRESS: u8 = 4;
pub const L_BOUNDS: u8 = 5;
const NEW_LISTING_FALLBACK_WAD: U256 = U256::new(500_000_000_000_000_000);
const NEW_LISTING_GRACE: u64 = 3600;
const MAX_TRADERS_V1: u32 = 1024;
const MAX_ORDER_LOTS: u64 = (1 << 48) - 1;

/// A stored `RiskParams` with its envelopes' sigma arrays unpacked (the kernel takes `&[U256]`)
/// and its effective `calibrated` flag. It borrows the stored value: `ParamsS` is ~2.9 KB and a
/// copy would not fit an SBF stack frame.
#[derive(Clone, Copy)]
pub struct ParamsView<'a> {
    pub p: &'a ParamsS,
    calibrated: bool,
    realized_sigma: [U256; MAX_ENVELOPE_BINS],
    template_sigma: [U256; MAX_ENVELOPE_BINS],
}

fn bins(n: u64) -> usize {
    usize::try_from(n)
        .unwrap_or(usize::MAX)
        .min(MAX_ENVELOPE_BINS)
}

fn unpack(e: &EnvelopeS) -> [U256; MAX_ENVELOPE_BINS] {
    let mut out = [U256::ZERO; MAX_ENVELOPE_BINS];
    for (o, w) in out.iter_mut().zip(e.sigma_wad.iter()) {
        *o = w.get();
    }
    out
}

pub fn template_of(t: u8) -> Template {
    match t {
        0 => Template::Scheduled,
        1 => Template::Continuous,
        2 => Template::Deadline,
        _ => Template::Unscheduled,
    }
}

fn envelope<'a>(e: &'a EnvelopeS, sigma: &'a [U256; MAX_ENVELOPE_BINS]) -> Envelope<'a> {
    Envelope {
        h_secs: &e.h_secs[..bins(e.h_len)],
        sigma_wad: &sigma[..bins(e.sigma_len)],
        valid_from: e.valid_from,
        valid_until: e.valid_until,
    }
}

impl<'a> ParamsView<'a> {
    pub fn of(p: &'a ParamsS) -> Self {
        Self {
            p,
            calibrated: on(p.calibrated),
            realized_sigma: unpack(&p.realized),
            template_sigma: unpack(&p.template_env),
        }
    }

    /// The effective `calibrated` flag (forced off when an envelope is not live).
    pub fn calibrated(&self) -> bool {
        self.calibrated
    }

    /// The kernel's `RiskParams`.
    pub fn get(&self) -> RiskParams<'_> {
        let p = self.p;
        RiskParams {
            h0_secs: p.h0_secs.get(),
            absorption_claims_per_min: p.absorption_claims_per_min.get(),
            queue_secs: p.queue_secs.get(),
            hazard0_wad_per_day: p.hazard0_wad_per_day.get(),
            hazard1_wad_per_day: p.hazard1_wad_per_day.get(),
            epsilon_wad: p.epsilon_wad.get(),
            gamma_wad: p.gamma_wad.get(),
            s_wad: p.s_wad.get(),
            lambda_wad_per_claim: p.lambda_wad_per_claim.get(),
            template: template_of(p.template),
            calibrated: self.calibrated,
            deployment_cap_x: p.deployment_cap_x.get(),
            realized: envelope(&p.realized, &self.realized_sigma),
            template_env: envelope(&p.template_env, &self.template_sigma),
        }
    }

    fn realized(&self) -> Envelope<'_> {
        envelope(&self.p.realized, &self.realized_sigma)
    }

    fn template_env(&self) -> Envelope<'_> {
        envelope(&self.p.template_env, &self.template_sigma)
    }
}

#[inline(never)]
fn side_margin_out_of_line(
    abs_lots: U256,
    is_long: bool,
    q_wad: U256,
    secs_to_t: U256,
    now_ts: U256,
    p: &RiskParams<'_>,
) -> R<margin::Margin> {
    Ok(margin::side_margin(
        abs_lots, is_long, q_wad, secs_to_t, now_ts, p,
    )?)
}

/// Domain of the listing hash (SD-21).
pub const LISTING_DOMAIN: &[u8] = b"eros.risk.listing.v1";

/// The parts `init_market` hashes into the listing hash; the factory and off-chain tools hash
/// the same parts.
pub fn listing_parts(l: &ListingS) -> [&[u8]; 2] {
    [LISTING_DOMAIN, bytes_of(l)]
}

/// `validateListing` (pure).
pub fn validate_listing(l: &ListingS) -> R<(bool, u8)> {
    if l.resolution_authority == ZERO_ADDR || l.monitor == ZERO_ADDR || l.governance == ZERO_ADDR {
        return Ok((false, L_ADDRESS));
    }
    if l.index_signer == ZERO_ADDR || l.token == ZERO_ADDR {
        return Ok((false, L_ADDRESS));
    }
    if l.scheduled_t < l.listed_at.ck_add(MIN_LISTING_HORIZON)? {
        return Ok((false, L_HORIZON_MIN));
    }
    // The EVM sums in 256 bits, so these cannot overflow there.
    if u128::from(l.scheduled_t).saturating_add(u128::from(l.capture_grace_secs))
        > u128::from(l.listed_at).saturating_add(u128::from(l.void_secs))
    {
        return Ok((false, L_HORIZON_VOID));
    }
    if on(l.fallback_listed)
        && (l.fallback_price_wad.get() != NEW_LISTING_FALLBACK_WAD
            || l.capture_grace_secs != NEW_LISTING_GRACE)
    {
        return Ok((false, L_FALLBACK));
    }
    if l.max_traders == 0 || l.max_traders > MAX_TRADERS_V1 {
        return Ok((false, L_BOUNDS));
    }
    if l.max_order_lots == 0 || l.max_order_lots > MAX_ORDER_LOTS || l.min_order_lots == 0 {
        return Ok((false, L_BOUNDS));
    }
    if l.min_order_lots > l.max_order_lots
        || l.deployment_cap_x.get() == U256::ZERO
        || l.depth_n_lots.get() == U256::ZERO
    {
        return Ok((false, L_BOUNDS));
    }
    if l.bootstrap_band_wad.get() > WAD || l.max_spread_wad.get() > WAD {
        return Ok((false, L_BOUNDS));
    }
    Ok((true, 0))
}

/// `RiskContextPort._validateRiskProfile` + `BookRiskEngine._validateRiskProfile` (pure).
pub fn validate_risk_profile(l: &ListingS, p: &ParamsS) -> R<()> {
    let cap = p.deployment_cap_x.get();
    if cap == U256::ZERO || cap > l.deployment_cap_x.get() || p.template != l.template {
        return Err(RiskError::ProfileListingMismatch);
    }
    if p.hazard0_wad_per_day.get() > WAD || p.hazard1_wad_per_day.get() > WAD {
        return Err(RiskError::ProfileHazardBounds);
    }
    if !on(p.calibrated) {
        return Ok(());
    }
    let max = |v: U256, bits: u32| v > U256::MAX.wrapping_shr(256u32.saturating_sub(bits));
    if max(p.h0_secs.get(), 64)
        || max(p.queue_secs.get(), 64)
        || p.absorption_claims_per_min.get() == U256::ZERO
        || max(p.absorption_claims_per_min.get(), 128)
        || p.epsilon_wad.get() == U256::ZERO
        || p.epsilon_wad.get() >= WAD
        || p.gamma_wad.get() < WAD
        || max(p.gamma_wad.get(), 128)
        || p.s_wad.get() > WAD
        || p.lambda_wad_per_claim.get() > WAD
    {
        return Err(RiskError::InvalidCalibratedProfile);
    }
    let v = ParamsView::of(p);
    validate_envelope(&p.realized, &v.realized())?;
    validate_envelope(&p.template_env, &v.template_env())
}

/// `BookRiskEngine._validateEnvelope`.
fn validate_envelope(s: &EnvelopeS, e: &Envelope<'_>) -> R<()> {
    let last_sigma = e.sigma_wad.last().copied().unwrap_or(U256::ZERO);
    if s.h_len > 32
        || !margin::is_valid_envelope(e)
        || e.h_secs.first().copied().unwrap_or(0) == 0
        || e.valid_until <= e.valid_from
        || last_sigma > WAD
    {
        return Err(RiskError::InvalidCalibratedProfile);
    }
    Ok(())
}

/// A stored envelope must fit `MAX_ENVELOPE_BINS` (a Solana storage bound).
fn check_bins(p: &ParamsS) -> R<()> {
    for e in [&p.realized, &p.template_env] {
        let n = u64::try_from(MAX_ENVELOPE_BINS).map_err(|_| RiskError::Arith)?;
        if e.h_len > n || e.sigma_len > n {
            return Err(RiskError::BadUnits);
        }
    }
    Ok(())
}

impl<H: Host> Engine<'_, H> {
    /// `profileHashOf` over the stored layout (an identifier, compared for equality only).
    ///
    /// Canonical: the scalars, then each envelope's window and lengths and only its live bins
    /// (`h_secs[..h_len]`, `sigma_wad[..sigma_len]`), then template and calibration. Storage past
    /// the bins is not part of the profile (EVM `abi.encode` sees only the array elements).
    pub fn profile_hash_of(&self, p: &ParamsS) -> [u8; 32] {
        let scalars = [
            &p.h0_secs,
            &p.absorption_claims_per_min,
            &p.queue_secs,
            &p.hazard0_wad_per_day,
            &p.hazard1_wad_per_day,
            &p.epsilon_wad,
            &p.gamma_wad,
            &p.s_wad,
            &p.lambda_wad_per_claim,
            &p.deployment_cap_x,
        ];
        let mut head = [0u8; 10 * 32];
        for (dst, v) in head.chunks_exact_mut(32).zip(scalars) {
            dst.copy_from_slice(bytes_of(v));
        }
        let env = |e: &EnvelopeS| -> [u8; 32] {
            let mut w = [0u8; 32];
            for (dst, v) in
                w.chunks_exact_mut(8)
                    .zip([e.valid_from, e.valid_until, e.h_len, e.sigma_len])
            {
                dst.copy_from_slice(&v.to_le_bytes());
            }
            w
        };
        let (r, t) = (&p.realized, &p.template_env);
        let (rw, tw) = (env(r), env(t));
        let tail = [p.template, p.calibrated];
        self.host.hash(&[
            b"eros.risk.profile.v2",
            &head,
            &rw,
            bytemuck::cast_slice(&r.h_secs[..bins(r.h_len)]),
            bytemuck::cast_slice(&r.sigma_wad[..bins(r.sigma_len)]),
            &tw,
            bytemuck::cast_slice(&t.h_secs[..bins(t.h_len)]),
            bytemuck::cast_slice(&t.sigma_wad[..bins(t.sigma_len)]),
            &tail,
        ])
    }

    /// `_initMarket`: one-time initialization from the listing; there is no later setter.
    pub fn init_market(&mut self, l: &ListingS, p: &ParamsS) -> R<()> {
        self.thaw_pricing();
        if on(self.m.cfg.initialized) {
            return Err(RiskError::AlreadyInitialized);
        }
        let (ok, reason) = validate_listing(l)?;
        if !ok {
            return Err(RiskError::BadListing(reason));
        }
        check_bins(p)?;
        validate_risk_profile(l, p)?;
        let listing_hash = self.host.hash(&listing_parts(l));
        let h = self.profile_hash_of(p);
        let now = self.clock();
        let c = &mut self.m.cfg;
        c.initialized = 1;
        c.listing = *l;
        c.listing_hash = listing_hash;
        self.init_ingress(
            l.market_id,
            l.index_source_id,
            l.depth_n_lots.get(),
            l.max_spread_wad.get(),
        );
        self.configure_source(&l.index_signer, l.index_rules_hash)?;
        let c = &mut self.m.cfg;
        c.params = *p;
        c.active_version = 1;
        c.active_hash = h;
        c.active_effective_at = now;
        self.init_risk_pricing(l.listed_at, l.bootstrap_band_wad.get(), h)
    }

    // ------------------------------------------------------------------ roles

    pub fn only_resolution_authority(&self, caller: &Addr) -> R<()> {
        if *caller != self.m.cfg.listing.resolution_authority {
            return Err(RiskError::RiskUnauthorized);
        }
        Ok(())
    }

    pub fn only_monitor(&self, caller: &Addr) -> R<()> {
        if *caller != self.m.cfg.listing.monitor {
            return Err(RiskError::RiskUnauthorized);
        }
        Ok(())
    }

    pub fn only_governance(&self, caller: &Addr) -> R<()> {
        if *caller != self.m.cfg.listing.governance {
            return Err(RiskError::RiskUnauthorized);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ calibration

    /// `stageRiskParams` (governance): active from the next completed epoch, never mid-epoch.
    pub fn stage_risk_params(&mut self, caller: &Addr, p: &ParamsS) -> R<()> {
        self.thaw_pricing();
        self.only_governance(caller)?;
        check_bins(p)?;
        validate_risk_profile(&self.m.cfg.listing, p)?;
        self.m.cfg.staged_params = *p;
        let h = self.profile_hash_of(p);
        self.stage_risk_profile(h);
        Ok(())
    }

    /// `_riskEpochOpened`: activate staged params, then the pricing switch.
    pub fn risk_epoch_opened(&mut self) -> R<()> {
        self.thaw_pricing();
        if on(self.m.risk.has_staged_profile) {
            let staged = self.m.cfg.staged_params;
            if self.profile_hash_of(&staged) != self.m.risk.staged_profile_hash {
                return Err(RiskError::ProfileHashMismatch);
            }
            self.m.cfg.params = staged;
        }
        self.on_epoch_opening()?;
        let now = self.clock();
        let (v, h) = (self.m.risk.risk_version, self.m.risk.profile_hash);
        let c = &mut self.m.cfg;
        c.active_version = v;
        c.active_hash = h;
        c.active_effective_at = now;
        Ok(())
    }

    /// `_riskEpochOpenedWithGuards`.
    pub fn risk_epoch_opened_with_guards(&mut self) -> R<()> {
        self.thaw_pricing();
        self.risk_epoch_opened()?;
        let now = self.clock();
        self.guards_on_epoch_opening(now);
        Ok(())
    }

    /// `_params` as the kernel's `RiskParams` (unmodified).
    pub fn raw_params(&self) -> ParamsView<'_> {
        ParamsView::of(&self.m.cfg.params)
    }

    /// `_effectiveParams`: forced uncalibrated (1x, full backing) when either envelope is
    /// missing or outside its validity window at `now_ts`.
    #[inline(never)]
    pub fn effective_params(&self, now_ts: u64) -> ParamsView<'_> {
        eros_math::prof!(b"effparam");
        let mut v = ParamsView::of(&self.m.cfg.params);
        let live = |e: &Envelope<'_>| {
            margin::is_valid_envelope(e) && now_ts >= e.valid_from && now_ts < e.valid_until
        };
        if !live(&v.realized()) || !live(&v.template_env()) {
            v.calibrated = false;
        }
        v
    }

    /// `side_margin` under the effective profile at `now_ts`. Kept out of line, with the kernel
    /// call in its own frame, so the ~2 KB unpacked view never shares an SBF stack frame with
    /// the caller's state or the kernel's.
    #[inline(never)]
    pub fn side_margin_at(
        &self,
        now_ts: u64,
        abs_lots: U256,
        is_long: bool,
        q_wad: U256,
        secs_to_t: U256,
        at: U256,
    ) -> R<margin::Margin> {
        eros_math::prof!(b"sidemarg");
        let p = self.effective_params(now_ts);
        side_margin_out_of_line(abs_lots, is_long, q_wad, secs_to_t, at, &p.get())
    }

    /// `_riskReleaseDecision` (A017's guarded release). Uses `_params` as the EVM does.
    pub fn risk_release_decision(
        &self,
        cash_after_q: I256,
        lots: I256,
        sums: &OrderSums,
        cov: &CoverageInput,
    ) -> R<(bool, RejectCode)> {
        let c = self.pricing_context()?;
        if c.halted {
            return Ok((false, RejectCode::Halted));
        }
        if !cov.market_ok {
            return Ok((false, RejectCode::MarketCoverage));
        }
        let exactly_backed = cov.d0_q == U256::ZERO && cov.d1_q == U256::ZERO;
        if !c.mark_ok {
            if c.index_ok && exactly_backed {
                return Ok((true, RejectCode::None));
            }
            return Ok((false, RejectCode::InvalidPriceOrSize));
        }
        if c.full_backing_by_time && !exactly_backed {
            return Ok((false, RejectCode::BadStage));
        }
        let p = self.raw_params();
        Ok(admission::admit(
            &Account {
                cash_q: cash_after_q,
                lots,
            },
            sums,
            &Pricing {
                q_wad: c.mark_wad,
                secs_to_t: U256::from(c.secs_to_t),
                now_ts: U256::from(c.economic_time),
            },
            &p.get(),
            cov,
        )?)
    }

    // ------------------------------------------------------------------ MonitorPolicy

    /// `requestReduceOnly` (monitor).
    pub fn request_reduce_only(&mut self, caller: &Addr, reason: [u8; 32]) -> R<()> {
        self.thaw_pricing();
        self.only_monitor(caller)?;
        self.m.risk.monitor_flag = 1;
        let at = self.clock();
        self.host.emit(Event::MonitorRestriction {
            restricted: true,
            reason,
            at,
        });
        Ok(())
    }

    /// `clearReduceOnly` (monitor): also clears a movement restriction.
    pub fn clear_reduce_only(&mut self, caller: &Addr, reason: [u8; 32]) -> R<()> {
        self.thaw_pricing();
        self.only_monitor(caller)?;
        self.m.risk.monitor_flag = 0;
        self.m.risk.movement_restricted = 0;
        let at = self.clock();
        self.host.emit(Event::MonitorRestriction {
            restricted: false,
            reason,
            at,
        });
        Ok(())
    }

    /// `raiseHazards` (monitor): reduce-only now; the raised profile at the next epoch.
    pub fn raise_hazards(&mut self, caller: &Addr, h0: U256, h1: U256) -> R<()> {
        self.thaw_pricing();
        self.only_monitor(caller)?;
        let mut p = if on(self.m.risk.has_staged_profile) {
            self.m.cfg.staged_params
        } else {
            self.m.cfg.params
        };
        if h0 < p.hazard0_wad_per_day.get() || h1 < p.hazard1_wad_per_day.get() {
            return Err(RiskError::HazardDecrease);
        }
        p.hazard0_wad_per_day.set(h0);
        p.hazard1_wad_per_day.set(h1);
        validate_risk_profile(&self.m.cfg.listing, &p)?;
        self.m.cfg.staged_params = p;
        let h = self.profile_hash_of(&p);
        self.stage_risk_profile(h);
        self.m.risk.monitor_flag = 1;
        let at = self.clock();
        self.host.emit(Event::HazardRaiseRequested {
            hazard0_wad_per_day: h0,
            hazard1_wad_per_day: h1,
            at,
        });
        Ok(())
    }
}
