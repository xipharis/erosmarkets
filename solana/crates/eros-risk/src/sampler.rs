//! `BookDepthSampler` (contracts/src/pricing/BookDepthSampler.sol) and the composed engine
//! `BookRiskEngine` (contracts/src/engine/BookRiskEngine.sol): the one-time initialization, the
//! eligible-depth scan, `samplePerp` (capture now, publish on a later slot only if nothing the
//! capture depended on changed), `activatePricing` and `leverageCaps`.
//!
//! EVM-only deployment checks (`code.length` of the vault, token and authority, and the vault's
//! token matching the listing) become account validation in the program (CP05).

use crate::context::RiskContext;
use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr, UsizeCk, ZERO_ADDR};
use crate::state::{DepthQuoteS, ListingS, ParamsS, SampleState, INDEX};
use bytemuck::bytes_of;
use eros_book::{Book, ASK, BID, FLAG_BUY, FLAG_LIVE, FLAG_REDUCE_ONLY, WORDS};
use eros_math::margin;
use eros_math::num::{Ck, Q};
use eros_math::pricing::{PricingProfile, PERP_WINDOW};
use eros_math::types::{AccountingState, Stage};
use eros_math::U256;

/// `MAX_DEPTH_EXAMINED`.
pub const MAX_DEPTH_EXAMINED: u16 = 64;
const WAD_PER_TICK: U256 = U256::new(1_000_000_000_000_000);
/// `maxLiqLotsPerBlock > (1 << 40)` is unsafe.
const MAX_LIQ_LOTS: u64 = 1 << 40;

/// `BookDepthQuote`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DepthQuote {
    pub bid_wad: U256,
    pub ask_wad: U256,
    pub bid_depth_lots: U256,
    pub ask_depth_lots: U256,
    pub examined: u16,
    pub fingerprint: [u8; 32],
}

#[derive(Clone, Copy, Debug, Default)]
struct SideDepth {
    lots: U256,
    notional_wad: U256,
}

impl DepthQuote {
    fn store(&self) -> DepthQuoteS {
        DepthQuoteS {
            bid_wad: crate::pod::U256s::of(self.bid_wad),
            ask_wad: crate::pod::U256s::of(self.ask_wad),
            bid_depth_lots: crate::pod::U256s::of(self.bid_depth_lots),
            ask_depth_lots: crate::pod::U256s::of(self.ask_depth_lots),
            fingerprint: self.fingerprint,
            examined: self.examined,
            _pad: [0; 6],
        }
    }
}

/// Engine settings the EVM fixed by chain or code (SD-03a, SD-19, DEC-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineSettings {
    pub profile: PricingProfile,
    /// On-chain bound on taker-cap halvings (64 = the EVM value; CP05 sets the measured cap).
    pub max_halvings: u64,
    /// Fee hooks; 0 in `BookRiskEngine`.
    pub taker_fee_wad: U256,
    /// This market's address (the `Market` PDA on-chain).
    pub market_key: Addr,
    /// SD-08 observation signing domain (`pricing::observation_domain`).
    pub observation_domain: [u8; 32],
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            profile: PricingProfile::Production,
            max_halvings: 64,
            taker_fee_wad: U256::ZERO,
            market_key: [0; 32],
            observation_domain: [0; 32],
        }
    }
}

/// `BookRiskEngine`'s first constructor checks (they need neither the clock nor storage). The
/// factory runs them, then `validate_listing`, before it creates a market, so an invalid
/// listing never takes a market id (on EVM the whole deployment reverts).
pub fn check_engine_config(treasury: &Addr, l: &ListingS) -> R<()> {
    let cap = l.deployment_cap_x.get();
    let liq = l.max_liq_lots_per_slot;
    if cap == U256::ZERO
        || cap > U256::new(5)
        || on(l.funding_enabled)
        || l.max_traders != 1024
        || (cap == U256::ONE && liq != 0)
        || (cap > U256::ONE && liq == 0)
        || liq > MAX_LIQ_LOTS
    {
        return Err(RiskError::UnsafeInitialConfiguration);
    }
    if *treasury == ZERO_ADDR || l.registry == ZERO_ADDR {
        return Err(RiskError::InvalidDeploymentDependency);
    }
    Ok(())
}

impl<H: Host> Engine<'_, H> {
    /// `BookRiskEngine` constructor (the book itself is opened with `Book::init(8, engine)`).
    /// The initial profile is uncalibrated 1x whatever the listing ceiling: leverage needs a
    /// staged calibration activated at a completed epoch.
    pub fn init_engine(
        &mut self,
        treasury: &Addr,
        l: &ListingS,
        settings: &EngineSettings,
    ) -> R<()> {
        self.thaw_pricing();
        check_engine_config(treasury, l)?;
        self.init_storage(treasury, l.scheduled_t, false, false)?;
        self.m.price.profile = settings.profile as u8;
        let c = &mut self.m.cfg;
        c.premium_load_wad.set(Q);
        c.max_halvings = settings.max_halvings;
        c.taker_fee_wad.set(settings.taker_fee_wad);
        c.market_key = settings.market_key;
        c.observation_domain = settings.observation_domain;
        // On the heap: `ParamsS` (~2.9 KB) does not fit an SBF stack frame beside the rest.
        let mut p: alloc::boxed::Box<ParamsS> = bytemuck::zeroed_box();
        p.template = l.template;
        p.deployment_cap_x.set(U256::ONE);
        self.init_market(l, &p)
    }

    /// `activateMarket` is in `bridge`; `activatePricing()` (permissionless, FastTestnet).
    pub fn activate_pricing(&mut self) -> R<()> {
        self.thaw_pricing();
        if !on(self.m.acct.active) || self.acct_accounting_state() != AccountingState::Ready {
            return Err(RiskError::PricingActivationUnavailable);
        }
        self.activate_pricing_core()
    }

    /// `leverageCaps()`: (long, short) directional ceilings now.
    pub fn leverage_caps(&self) -> R<(U256, U256)> {
        let c = self.pricing_context()?;
        if !on(self.m.acct.active) || !c.mark_ok || c.full_backing_by_time || c.halted {
            return Ok((U256::ONE, U256::ONE));
        }
        let v = self.effective_params(c.economic_time);
        let p = v.get();
        Ok((
            margin::directional_cap(p.template, true, p.calibrated, p.deployment_cap_x)?,
            margin::directional_cap(p.template, false, p.calibrated, p.deployment_cap_x)?,
        ))
    }

    // ------------------------------------------------------------------ depth

    /// `bookDepth()`.
    pub fn book_depth(&self, book: &Book<'_>) -> R<DepthQuote> {
        let c = self.pricing_context()?;
        self.book_depth_at(book, &c)
    }

    /// `_bookDepth`: eligible funded depth, or an empty quote when depth must not be trusted.
    fn book_depth_at(&self, book: &Book<'_>, c: &RiskContext) -> R<DepthQuote> {
        let referenced = self.band_reference(c)?.is_some();
        if !on(self.m.acct.active)
            || c.halted
            || !referenced
            || c.stage == Stage::ReduceOnly
            || (c.funding_frozen && !on(self.m.risk.floor_orders_invalidated))
            || self.acct_accounting_state() != AccountingState::Ready
        {
            return Ok(DepthQuote::default());
        }
        self.scan_book_depth(book, self.m.price.depth_n_lots.get(), c)
    }

    /// `_scanBookDepth`: the first N eligible lots from the touch on each side.
    fn scan_book_depth(&self, book: &Book<'_>, target: U256, c: &RiskContext) -> R<DepthQuote> {
        let mut q = DepthQuote::default();
        if target == U256::ZERO {
            return Ok(q);
        }
        let bids = self.scan_side(book, &mut q, true, target, c)?;
        let asks = self.scan_side(book, &mut q, false, target, c)?;
        q.bid_depth_lots = bids.lots;
        q.ask_depth_lots = asks.lots;
        if bids.lots == target {
            q.bid_wad = bids.notional_wad.ck_div(target)?;
        }
        if asks.lots == target {
            q.ask_wad = asks.notional_wad.ck_div(target)?;
            if asks.notional_wad.ck_rem(target)? != U256::ZERO {
                q.ask_wad = q.ask_wad.ck_add(U256::ONE)?;
            }
        }
        Ok(q)
    }

    /// `_scanDepthSide`: bids from the highest tick down, asks from the lowest up.
    fn scan_side(
        &self,
        book: &Book<'_>,
        q: &mut DepthQuote,
        is_bid: bool,
        target: U256,
        c: &RiskContext,
    ) -> R<SideDepth> {
        let mut d = SideDepth::default();
        let side = if is_bid { BID } else { ASK };
        for off in 0..WORDS {
            if q.examined == MAX_DEPTH_EXAMINED || d.lots == target {
                break;
            }
            let w = if is_bid {
                WORDS.ck_sub(1)?.ck_sub(off)?
            } else {
                off
            };
            let mut bits = book.hdr.bits[side][w];
            while bits != 0 && q.examined < MAX_DEPTH_EXAMINED && d.lots < target {
                let bit = if is_bid {
                    63u32.ck_sub(bits.leading_zeros())?
                } else {
                    bits.trailing_zeros()
                };
                bits &= !(1u64 << bit);
                let tick = u16::try_from(
                    w.ck_mul(64)?
                        .ck_add(usize::try_from(bit).map_err(|_| RiskError::Arith)?)?
                        .ck_add(1)?,
                )
                .map_err(|_| RiskError::Arith)?;
                self.scan_level(book, q, &mut d, is_bid, tick, target, c)?;
            }
        }
        Ok(d)
    }

    /// `_scanDepthLevel`: each examined order commits to the fingerprint.
    #[allow(clippy::too_many_arguments)] // mirrors `_scanDepthLevel`
    fn scan_level(
        &self,
        book: &Book<'_>,
        q: &mut DepthQuote,
        d: &mut SideDepth,
        is_bid: bool,
        tick: u16,
        target: U256,
        c: &RiskContext,
    ) -> R<()> {
        let side = if is_bid { BID } else { ASK };
        let mut slot = book.levels[usize::from(tick)][side].head;
        if slot == 0 {
            q.examined = q.examined.ck_add(1)?;
            q.fingerprint =
                self.host
                    .hash(&[&q.fingerprint, &[u8::from(is_bid)], &tick.to_le_bytes()]);
        }
        let now_slot = self.slot();
        while slot != 0 && q.examined < MAX_DEPTH_EXAMINED && d.lots < target {
            q.examined = q.examined.ck_add(1)?;
            let o = book.orders[usize::try_from(slot).map_err(|_| RiskError::Arith)?];
            let (mut eligible, mut account_fp) = (false, [0u8; 32]);
            if o.size != 0
                && o.tick == tick
                && o.flags & FLAG_LIVE != 0
                && (o.flags & FLAG_BUY != 0) == is_bid
                && o.flags & FLAG_REDUCE_ONLY == 0
                && (o.expiry_slot == 0 || now_slot <= o.expiry_slot)
            {
                (eligible, account_fp) = self.depth_order_eligibility(&o, c)?;
            }
            q.fingerprint = self.host.hash(&[
                &q.fingerprint,
                &slot.to_le_bytes(),
                bytes_of(&o),
                &[u8::from(eligible)],
                &account_fp,
            ]);
            if eligible {
                let lots = U256::from(o.size).min(target.ck_sub(d.lots)?);
                d.lots = d.lots.ck_add(lots)?;
                d.notional_wad = d
                    .notional_wad
                    .ck_add(lots.ck_mul(U256::from(tick))?.ck_mul(WAD_PER_TICK)?)?;
            }
            slot = o.next;
        }
        Ok(())
    }

    /// `_depthOrderEligibility`: only current-epoch orders of exactly backed owners count.
    fn depth_order_eligibility(
        &self,
        o: &eros_book::Order,
        c: &RiskContext,
    ) -> R<(bool, [u8; 32])> {
        let projected = self.acct_preview_account(o.owner, c.economic_time)?;
        if !projected.registered
            || o.market_epoch != self.m.acct.market_order_epoch
            || o.account_epoch != projected.order_epoch
            || (!c.mark_ok && !self.in_band(c, o.tick)?)
        {
            return Ok((false, [0; 32]));
        }
        let res = self.res_sums(o.owner);
        let cov = self.acct_preview_coverage(
            o.owner,
            &res,
            eros_math::I256::ZERO,
            eros_math::I256::ZERO,
            c.economic_time,
        )?;
        let eligible = cov.d0_q == U256::ZERO && cov.d1_q == U256::ZERO && cov.market_ok;
        if !eligible {
            return Ok((false, [0; 32]));
        }
        let mut sums = crate::pod::SumsS::default();
        sums.set(res);
        let fp = self.host.hash(&[
            &projected.cash_q.to_le_bytes(),
            &projected.lots.to_le_bytes(),
            &projected.order_epoch.to_le_bytes(),
            &projected.position_version.to_le_bytes(),
            bytes_of(&sums),
        ]);
        Ok((true, fp))
    }

    /// `_indexCheckpointAt`: commits to the exact capture-time INDEX inputs.
    fn index_checkpoint_at(&self, observed_at: u64) -> R<[u8; 32]> {
        let window = self.profile().index_window();
        if observed_at < window {
            return Ok([0; 32]);
        }
        let start = self.cum_at(INDEX, observed_at.ck_sub(window)?)?;
        let end = self.cum_at(INDEX, observed_at)?;
        let point = self.value_at(INDEX, observed_at)?;
        let enc = |v: Option<(eros_math::I256, U256)>| {
            let (i, c) = v.unwrap_or_default();
            let mut b = [0u8; 65];
            b[0] = u8::from(v.is_some());
            b[1..33].copy_from_slice(&i.to_le_bytes());
            b[33..].copy_from_slice(&c.to_le_bytes());
            b
        };
        let p = point.unwrap_or_default();
        Ok(self.host.hash(&[
            &enc(start),
            &enc(end),
            &[u8::from(point.is_some())],
            &p.to_le_bytes(),
        ]))
    }

    // ------------------------------------------------------------------ samplePerp

    /// `samplePerp()` (permissionless, once per slot): publish the pending capture if nothing it
    /// depended on changed, record unavailability if it can no longer be sealed, then capture
    /// the book now.
    pub fn sample_perp(&mut self, book: &Book<'_>) -> R<bool> {
        self.thaw_pricing();
        let slot = self.slot();
        if on(self.m.sample.has_sampled) && self.m.sample.last_sampling_slot == slot {
            return Err(RiskError::SameBlockBookSample);
        }
        self.m.sample.last_sampling_slot = slot;
        self.m.sample.has_sampled = 1;
        let c = self.pricing_context()?;
        let pending = self.m.sample;
        if c.halted {
            self.clear_pending();
            return Ok(false);
        }
        let quote = self.book_depth_at(book, &c)?;
        let carry = self.profile().book_carry();
        let mut published = false;
        if on(pending.has_pending) {
            let age = c.economic_time.ck_sub(pending.observed_at)?;
            let checkpoint_same =
                pending.index_checkpoint == self.index_checkpoint_at(pending.observed_at)?;
            let unchanged = pending.observed_slot < slot
                && age <= carry
                && pending.book_revision == self.m.risk.book_revision
                && pending.market_epoch == self.m.acct.market_order_epoch
                && pending.risk_version == c.risk_version
                && checkpoint_same
                && pending.quote.fingerprint == quote.fingerprint;
            let pq = &pending.quote;
            if unchanged {
                let (ok, _) = self.impact_mid(
                    pq.bid_wad.get(),
                    pq.ask_wad.get(),
                    pq.bid_depth_lots.get(),
                    pq.ask_depth_lots.get(),
                )?;
                published = ok;
                if published && self.m.price.source_last_observed_at <= pending.observed_at {
                    // Not sealed yet by a newer INDEX point: keep the pending capture.
                    return Ok(false);
                }
                let z = U256::ZERO;
                let (b, a, bl, al) = if published {
                    (
                        pq.bid_wad.get(),
                        pq.ask_wad.get(),
                        pq.bid_depth_lots.get(),
                        pq.ask_depth_lots.get(),
                    )
                } else {
                    (z, z, z, z)
                };
                self.record_perp(pending.observed_at, b, a, bl, al)?;
            }
            let referenced = self.band_reference(&c)?.is_some();
            if !unchanged && (age > carry || !checkpoint_same || !referenced) {
                let z = U256::ZERO;
                self.record_perp(pending.observed_at, z, z, z, z)?;
            }
            // A book/account/epoch change alone discards the candidate without rewriting history.
        }
        self.clear_pending();
        if c.economic_time > self.m.sample.last_capture_time {
            let checkpoint = self.index_checkpoint_at(c.economic_time)?;
            let s = &mut self.m.sample;
            s.last_capture_time = c.economic_time;
            s.quote = quote.store();
            s.observed_at = c.economic_time;
            s.book_revision = self.m.risk.book_revision;
            s.market_epoch = self.m.acct.market_order_epoch;
            s.risk_version = c.risk_version;
            s.observed_slot = slot;
            s.has_pending = 1;
            s.index_checkpoint = checkpoint;
            self.host.emit(Event::BookDepthCaptured {
                observed_at: c.economic_time,
                observed_slot: slot,
                examined: quote.examined,
                fingerprint: quote.fingerprint,
            });
        }
        Ok(published)
    }

    /// `delete _pendingBookSample` (the sampling clocks are separate storage on EVM).
    fn clear_pending(&mut self) {
        self.thaw_pricing();
        let s = &mut self.m.sample;
        let (last_sampling, last_capture, sampled) =
            (s.last_sampling_slot, s.last_capture_time, s.has_sampled);
        *s = SampleState {
            last_sampling_slot: last_sampling,
            last_capture_time: last_capture,
            has_sampled: sampled,
            ..SampleState::default()
        };
    }

    /// `pricingWindows()` re-exported with the PERP window for monitors.
    pub fn perp_window(&self) -> u64 {
        PERP_WINDOW
    }
}
