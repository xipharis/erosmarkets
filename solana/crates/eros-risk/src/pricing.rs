//! `PriceIngress` and `ObservationStore` (contracts/src/pricing/).
//!
//! SD-08: the source signs a domain-separated digest with ed25519 and the program verifies it
//! through the Ed25519 precompile. The state machine receives the digest and the verified signer
//! and keeps every other check, in the EVM order. The rings live in their own account (SD-07).

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{flag, on, Addr, UsizeCk, ZERO_ADDR};
use crate::state::{CumS, INDEX, RING};
use eros_math::num::{signed, Ck, WAD};
use eros_math::pricing::{self, Cum, PricingProfile, Twap};
use eros_math::{I256, U256};

/// `PricingMath.INVALID_WINDOW`.
pub const INVALID_WINDOW: u64 = 86_400;

/// SD-08 signing domain for price observations: purpose and version.
pub const OBSERVATION_PURPOSE: &[u8] = b"observation";
pub const OBSERVATION_VERSION: u32 = 1;

/// SD-08: `domain = sha256("eros:" || purpose || program_id || cluster_tag || version)`, the
/// version as u32 little-endian. `sha256` hashes the concatenation of its parts.
pub fn observation_domain(
    sha256: &dyn Fn(&[&[u8]]) -> [u8; 32],
    program_id: &[u8; 32],
    cluster_tag: &[u8; 32],
) -> [u8; 32] {
    sha256(&[
        b"eros:",
        OBSERVATION_PURPOSE,
        program_id,
        cluster_tag,
        &OBSERVATION_VERSION.to_le_bytes(),
    ])
}

/// SD-08: the signed message, `sha256(domain || encoding)`.
pub fn observation_message(
    sha256: &dyn Fn(&[&[u8]]) -> [u8; 32],
    domain: &[u8; 32],
    o: &Observation,
) -> [u8; 32] {
    sha256(&[domain, &observation_bytes(o)])
}

/// Bytes of an encoded observation.
pub const OBSERVATION_BYTES: usize = 280;

/// The fixed encoding of an observation, field by field in declaration order. It equals the
/// Borsh encoding of the program's `ObservationArgs`.
pub fn observation_bytes(o: &Observation) -> [u8; OBSERVATION_BYTES] {
    let mut out = [0u8; OBSERVATION_BYTES];
    let mut parts: [&[u8]; 11] = [&[]; 11];
    let (seq, obs, publ) = (
        o.sequence.to_le_bytes(),
        o.observed_at.to_le_bytes(),
        o.published_at.to_le_bytes(),
    );
    let wide = [
        o.price_wad.to_le_bytes(),
        o.impact_bid_wad.to_le_bytes(),
        o.impact_ask_wad.to_le_bytes(),
        o.bid_depth_lots.to_le_bytes(),
        o.ask_depth_lots.to_le_bytes(),
    ];
    parts[0] = &o.market_id;
    parts[1] = &o.source_id;
    parts[2] = &seq;
    parts[3] = &obs;
    parts[4] = &publ;
    for (p, w) in parts[5..10].iter_mut().zip(&wide) {
        *p = w;
    }
    parts[10] = &o.source_rules_hash;
    let mut at = 0usize;
    for p in parts {
        let end = at.saturating_add(p.len());
        if let Some(dst) = out.get_mut(at..end) {
            dst.copy_from_slice(p);
        }
        at = end;
    }
    out
}

/// `IPriceSource.Observation`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observation {
    pub market_id: [u8; 32],
    pub source_id: [u8; 32],
    /// Strictly increasing per source.
    pub sequence: u64,
    /// The freshness clock.
    pub observed_at: u64,
    /// Collector publish time; observedAt <= publishedAt.
    pub published_at: u64,
    /// Impact mid at depth N as computed by the source.
    pub price_wad: U256,
    pub impact_bid_wad: U256,
    pub impact_ask_wad: U256,
    pub bid_depth_lots: U256,
    pub ask_depth_lots: U256,
    pub source_rules_hash: [u8; 32],
}

impl<H: Host> Engine<'_, H> {
    pub fn profile(&self) -> PricingProfile {
        if self.m.price.profile == PricingProfile::FastTestnet as u8 {
            PricingProfile::FastTestnet
        } else {
            PricingProfile::Production
        }
    }

    // ------------------------------------------------------------------ PriceIngress

    /// `_initIngress`.
    pub fn init_ingress(
        &mut self,
        market_id: [u8; 32],
        index_source_id: [u8; 32],
        depth_n_lots: U256,
        max_spread_wad: U256,
    ) {
        self.thaw_pricing();
        let p = &mut self.m.price;
        p.ingress_market_id = market_id;
        p.index_source_id = index_source_id;
        p.depth_n_lots.set(depth_n_lots);
        p.max_spread_wad.set(max_spread_wad);
    }

    /// `_configureSource`: pinned once; there is no rotation path.
    pub fn configure_source(&mut self, signer: &Addr, rules_hash: [u8; 32]) -> R<()> {
        self.thaw_pricing();
        let p = &mut self.m.price;
        if on(p.source_configured) {
            return Err(RiskError::SourceAlreadyConfigured);
        }
        if *signer == ZERO_ADDR {
            return Err(RiskError::BadSignature);
        }
        p.source_signer = *signer;
        p.source_rules_hash = rules_hash;
        p.source_last_sequence = 0;
        p.source_last_observed_at = 0;
        p.source_configured = 1;
        Ok(())
    }

    /// `PricingMath.impactMid` with the listing's depth rule; an invalid summary has mid 0.
    pub fn impact_mid(
        &self,
        bid: U256,
        ask: U256,
        bid_lots: U256,
        ask_lots: U256,
    ) -> R<(bool, U256)> {
        let p = &self.m.price;
        let mid = pricing::impact_mid(
            bid,
            ask,
            bid_lots,
            ask_lots,
            p.depth_n_lots.get(),
            p.max_spread_wad.get(),
        )?;
        Ok((mid.is_some(), mid.unwrap_or(U256::ZERO)))
    }

    /// The 32-byte message an index source signs for `o` (SD-08): `sha256(domain || encoding)`
    /// with this market's stored domain (program, cluster tag, version) and the fixed 280-byte
    /// encoding of every field. The encoding carries the market id.
    pub fn observation_digest(&self, o: &Observation) -> [u8; 32] {
        let host = &*self.host;
        observation_message(&|p| host.sha256(p), &self.m.cfg.observation_domain, o)
    }

    /// `submitObservation` / `_ingest`, after the program verified `signer`'s ed25519 signature
    /// over `digest`. The digest must be this observation's own (`observation_digest`): a
    /// signature over anything else proves nothing about `o` (`BadSignature`).
    pub fn submit_observation(
        &mut self,
        o: &Observation,
        signer: &Addr,
        digest: [u8; 32],
    ) -> R<()> {
        self.thaw_pricing();
        let now = self.clock();
        let p = &self.m.price;
        if o.market_id != p.ingress_market_id {
            return Err(RiskError::WrongMarket);
        }
        // Only the listing's index source is ever configured.
        if !on(p.source_configured) || o.source_id != p.index_source_id {
            return Err(RiskError::UnknownSource);
        }
        if o.source_rules_hash != p.source_rules_hash {
            return Err(RiskError::UnknownSource);
        }
        if *signer != p.source_signer || digest != self.observation_digest(o) {
            return Err(RiskError::BadSignature);
        }
        if o.sequence <= p.source_last_sequence {
            return Err(RiskError::DuplicateOrOldSequence);
        }
        if o.observed_at < p.source_last_observed_at {
            return Err(RiskError::BackwardsObservation);
        }
        if o.observed_at > o.published_at {
            return Err(RiskError::BadTimestampOrder);
        }
        if o.published_at > now {
            return Err(RiskError::FutureTimestamp); // tolerance 0 s
        }
        if o.price_wad > WAD || o.impact_bid_wad > WAD || o.impact_ask_wad > WAD {
            return Err(RiskError::BadPrice);
        }
        let p = &mut self.m.price;
        p.source_last_sequence = o.sequence;
        p.source_last_observed_at = o.observed_at;
        let (depth_ok, mid) = self.impact_mid(
            o.impact_bid_wad,
            o.impact_ask_wad,
            o.bid_depth_lots,
            o.ask_depth_lots,
        )?;
        // The signed price must be the impact mid of the signed depth summary.
        if depth_ok && o.price_wad != mid {
            return Err(RiskError::BadPrice);
        }
        self.host.emit(Event::ObservationAccepted {
            source_id: o.source_id,
            sequence: o.sequence,
            observed_at: o.observed_at,
            published_at: o.published_at,
            accepted_at: now,
            price_wad: mid,
            depth_valid: depth_ok,
            payload_digest: digest,
        });
        // Only the index source exists, so every accepted observation feeds the INDEX series.
        self.on_index_observation(o.observed_at, mid, depth_ok)
    }

    // ------------------------------------------------------------------ ObservationStore

    /// `_initStore`.
    pub fn init_store(&mut self, scheduled_t: u64) -> R<()> {
        self.thaw_pricing();
        self.m.price.invalid_start = scheduled_t.ck_sub(INVALID_WINDOW)?;
        self.m.price.invalid_end = scheduled_t;
        Ok(())
    }

    /// `ObservationStore._onIndexObservation`: append and keep the INVALID window record.
    pub fn store_index_observation(&mut self, t: u64, mid_wad: U256, valid: bool) -> R<()> {
        self.thaw_pricing();
        let cp = self.append(INDEX, t, signed(mid_wad)?, valid)?;
        let p = &mut self.m.price;
        if t <= p.invalid_start {
            self.obs.inv_start_cp = CumS::of(&cp);
            p.has_inv_start = 1;
        }
        if t <= p.invalid_end {
            self.obs.inv_end_cp = CumS::of(&cp);
            p.has_inv_end = 1;
        }
        Ok(())
    }

    /// `_recordPerp`: this market's impact mid at depth N, and BASIS = mid - contemporaneous index.
    pub fn record_perp(
        &mut self,
        t: u64,
        bid: U256,
        ask: U256,
        bid_lots: U256,
        ask_lots: U256,
    ) -> R<()> {
        self.thaw_pricing();
        let (ok, mid) = self.impact_mid(bid, ask, bid_lots, ask_lots)?;
        self.append(crate::state::PERP, t, signed(mid)?, ok)?;
        let idx = self.value_at(INDEX, t)?;
        let bok = ok && idx.is_some();
        let basis = match idx {
            Some(v) if ok => signed(mid)?.ck_sub(v)?,
            _ => I256::ZERO,
        };
        self.append(crate::state::BASIS, t, basis, bok)?;
        self.host.emit(Event::PerpObservationRecorded {
            t,
            mid_wad: mid,
            valid: ok,
            basis_wad: basis,
            basis_valid: bok,
        });
        Ok(())
    }

    /// `_append`: a later sample at the same second replaces the earlier one.
    pub fn append(&mut self, s: usize, t: u64, price: I256, valid: bool) -> R<Cum> {
        self.thaw_pricing();
        if self.obs.count[s] == 0 {
            let cp = Cum {
                t,
                price_wad: price,
                valid,
                cum_integral: I256::ZERO,
                cum_covered: U256::ZERO,
            };
            self.obs.cps[s][0] = CumS::of(&cp);
            self.obs.head[s] = 0;
            self.obs.count[s] = 1;
            return Ok(cp);
        }
        let head = usize::from(self.obs.head[s]);
        let last = self.obs.cps[s][head];
        if t < last.t {
            return Err(RiskError::NonMonotoneSample);
        }
        if t == last.t {
            // Cumulative values up to t do not depend on this sample.
            let l = &mut self.obs.cps[s][head];
            l.price_wad.set(price);
            l.valid = flag(valid);
            return Ok(l.get());
        }
        let cp = pricing::extend(&last.get(), t, price, valid, self.carry(s))?;
        let next = head.ck_add(1)?.ck_rem(RING)?;
        self.obs.cps[s][next] = CumS::of(&cp);
        self.obs.head[s] = u16::try_from(next).map_err(|_| RiskError::Arith)?;
        if usize::from(self.obs.count[s]) < RING {
            self.obs.count[s] = self.obs.count[s].ck_add(1)?;
        }
        Ok(cp)
    }

    /// `_carry`: INDEX uses the index carry; book-derived PERP/BASIS samples the book carry.
    pub fn carry(&self, s: usize) -> u64 {
        if s == INDEX {
            self.profile().index_carry()
        } else {
            self.profile().book_carry()
        }
    }

    /// `_floorCp`: latest checkpoint with `t <= t`. `None` if `t` precedes retained history
    /// after the ring wrapped; before any wrap, an empty zero checkpoint.
    pub fn floor_cp(&self, s: usize, t: u64) -> R<Option<Cum>> {
        let count = usize::from(self.obs.count[s]);
        if count == 0 {
            return Ok(None);
        }
        let head = usize::from(self.obs.head[s]);
        let oldest = head.ck_add(RING)?.ck_add(1)?.ck_sub(count)?.ck_rem(RING)?;
        if self.obs.cps[s][oldest].t > t {
            if count < RING {
                return Ok(Some(Cum {
                    t,
                    ..Cum::default()
                }));
            }
            return Ok(None);
        }
        let (mut lo, mut hi) = (0usize, count.ck_sub(1)?);
        while lo < hi {
            let mid = lo.ck_add(hi)?.ck_add(1)?.ck_div(2)?;
            if self.obs.cps[s][oldest.ck_add(mid)?.ck_rem(RING)?].t <= t {
                lo = mid;
            } else {
                hi = mid.ck_sub(1)?;
            }
        }
        Ok(Some(
            self.obs.cps[s][oldest.ck_add(lo)?.ck_rem(RING)?].get(),
        ))
    }

    /// `_cumAt`.
    pub fn cum_at(&self, s: usize, t: u64) -> R<Option<(I256, U256)>> {
        match self.floor_cp(s, t)? {
            None => Ok(None),
            Some(cp) => Ok(Some(pricing::cum_at(&cp, t, self.carry(s))?)),
        }
    }

    /// `_windowTwap`: time-weighted average over [end - window, end]; unavailable unless the
    /// whole window is covered.
    pub fn window_twap(&self, s: usize, end: u64, window: u64) -> R<Twap> {
        if window == 0 || window > end {
            return Ok(Twap::default());
        }
        let (Some((i0, c0)), Some((i1, c1))) =
            (self.cum_at(s, end.ck_sub(window)?)?, self.cum_at(s, end)?)
        else {
            return Ok(Twap::default());
        };
        Ok(pricing::twap_from_cum(i0, c0, i1, c1, window)?)
    }

    /// `_valueAt`: latest sample at or before `t` if valid and within its carry.
    pub fn value_at(&self, s: usize, t: u64) -> R<Option<I256>> {
        match self.floor_cp(s, t)? {
            Some(cp) if cp.valid && cp.t <= t && t.ck_sub(cp.t)? <= self.carry(s) => {
                Ok(Some(cp.price_wad))
            }
            _ => Ok(None),
        }
    }

    /// `_invalidWindowTwap`: the listed INVALID window [T - 24h, T] from the unpruned record.
    pub fn invalid_window_twap(&self) -> R<Twap> {
        let p = &self.m.price;
        if !on(p.has_inv_start) || !on(p.has_inv_end) {
            return Ok(Twap::default());
        }
        let c = self.carry(INDEX);
        let (i0, c0) = pricing::cum_at(&self.obs.inv_start_cp.get(), p.invalid_start, c)?;
        let (i1, c1) = pricing::cum_at(&self.obs.inv_end_cp.get(), p.invalid_end, c)?;
        Ok(pricing::twap_from_cum(i0, c0, i1, c1, INVALID_WINDOW)?)
    }

    /// `pricingWindows()`: (index window, perp window, basis window, index carry) in seconds.
    pub fn pricing_windows(&self) -> (u64, u64, u64, u64) {
        let p = self.profile();
        (
            p.index_window(),
            pricing::PERP_WINDOW,
            p.basis_window(),
            p.index_carry(),
        )
    }
}
