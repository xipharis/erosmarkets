//! CP04d workflows: listing validation (every reason), BookRiskEngine's calibrated-profile
//! checks, governance staging that only activates at an epoch opening, the monitor's reduce-only
//! and hazard-raise powers, expired calibration forcing 1x, and the guarded release decision.
//! Fixtures mirror `ListingFixture.make` and `RiskFixture.profile` (contracts/test).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::admission::{CoverageInput, OrderSums};
use eros_math::pricing::PricingProfile;
use eros_math::types::{RejectCode, Stage};
use eros_risk::config::{
    validate_listing, L_ADDRESS, L_BOUNDS, L_FALLBACK, L_HORIZON_MIN, L_HORIZON_VOID,
};
use eros_risk::pod::{U256s, ZERO_ADDR};
use eros_risk::state::{ListingS, ParamsS};
use eros_risk::{Event, RiskError};
use support::*;

type Edit<T> = Box<dyn Fn(&mut T)>;

const T0: u64 = 1_000_000;

fn market() -> Sim {
    let mut s = Sim::new(4, T0);
    s.m.price.profile = PricingProfile::Production as u8;
    let l = listing(T0);
    s.run(|e| {
        e.init_storage(&addr(0x777), l.scheduled_t, false, false)?;
        e.init_market(&l, &profile(1, false))
    })
    .unwrap();
    s.take_events();
    s
}

#[test]
fn every_listing_defect_has_its_reason_code() {
    let ok = listing(T0);
    assert_eq!(validate_listing(&ok).unwrap(), (true, 0));
    let cases: Vec<(Edit<ListingS>, u8)> = vec![
        (Box::new(|l| l.monitor = ZERO_ADDR), L_ADDRESS),
        (Box::new(|l| l.index_signer = ZERO_ADDR), L_ADDRESS),
        (
            Box::new(|l| l.scheduled_t = l.listed_at + 86_399),
            L_HORIZON_MIN,
        ),
        // T + capture grace must fit inside the oracle's void schedule.
        (
            Box::new(|l| l.scheduled_t = l.listed_at + 30 * 86_400 - 3599),
            L_HORIZON_VOID,
        ),
        (
            Box::new(|l| l.fallback_price_wad = U256s::of(u(Q / 3))),
            L_FALLBACK,
        ),
        (Box::new(|l| l.capture_grace_secs = 60), L_FALLBACK),
        (Box::new(|l| l.max_traders = 1025), L_BOUNDS),
        (Box::new(|l| l.max_order_lots = 1 << 48), L_BOUNDS),
        (
            Box::new(|l| l.min_order_lots = l.max_order_lots + 1),
            L_BOUNDS,
        ),
        (Box::new(|l| l.depth_n_lots = U256s::of(u(0))), L_BOUNDS),
        (
            Box::new(|l| l.max_spread_wad = U256s::of(u(Q + 1))),
            L_BOUNDS,
        ),
    ];
    for (k, (f, reason)) in cases.iter().enumerate() {
        let mut l = ok;
        f(&mut l);
        assert_eq!(validate_listing(&l).unwrap(), (false, *reason), "case {k}");
    }
    // A legacy listing without the fallback rule may use any grace.
    let mut legacy = ok;
    legacy.fallback_listed = 0;
    legacy.capture_grace_secs = 60;
    assert_eq!(validate_listing(&legacy).unwrap(), (true, 0));
    // `_initMarket` turns a bad listing into BadListing(reason), and runs once.
    let mut s = Sim::new(1, T0);
    let mut bad = ok;
    bad.max_traders = 0;
    assert_eq!(
        s.run(|e| e.init_market(&bad, &profile(1, false))),
        Err(RiskError::BadListing(L_BOUNDS))
    );
    let mut s = market();
    assert_eq!(
        s.run(|e| e.init_market(&ok, &profile(1, false))),
        Err(RiskError::AlreadyInitialized)
    );
}

#[test]
fn calibrated_profiles_must_be_structurally_sound() {
    let mut s = market();
    let gov = addr(GOV);
    assert_eq!(
        s.run(|e| e.stage_risk_params(&addr(1), &profile(5, true))),
        Err(RiskError::RiskUnauthorized)
    );
    assert_eq!(
        s.run(|e| e.stage_risk_params(&gov, &profile(6, true))),
        Err(RiskError::ProfileListingMismatch)
    );
    let mut p = profile(5, true);
    p.template = 1;
    assert_eq!(
        s.run(|e| e.stage_risk_params(&gov, &p)),
        Err(RiskError::ProfileListingMismatch)
    );
    let mut p = profile(5, true);
    p.hazard1_wad_per_day = U256s::of(u(Q + 1));
    assert_eq!(
        s.run(|e| e.stage_risk_params(&gov, &p)),
        Err(RiskError::ProfileHazardBounds)
    );
    let broken: Vec<Edit<ParamsS>> = vec![
        Box::new(|p| p.epsilon_wad = U256s::of(u(Q))),
        Box::new(|p| p.gamma_wad = U256s::of(u(Q - 1))),
        Box::new(|p| p.absorption_claims_per_min = U256s::of(u(0))),
        Box::new(|p| p.s_wad = U256s::of(u(Q + 1))),
        Box::new(|p| p.realized.h_secs[0] = 0),
        Box::new(|p| p.template_env.valid_until = 0),
        Box::new(|p| p.realized.sigma_wad[0] = U256s::of(u(Q + 1))),
        Box::new(|p| p.template_env.sigma_len = 0),
    ];
    for (k, f) in broken.iter().enumerate() {
        let mut p = profile(5, true);
        f(&mut p);
        assert_eq!(
            s.run(|e| e.stage_risk_params(&gov, &p)),
            Err(RiskError::InvalidCalibratedProfile),
            "case {k}"
        );
        // The same defects are ignored for an uncalibrated profile (it is 1x and full backing).
        p.calibrated = 0;
        s.run(|e| e.stage_risk_params(&gov, &p)).unwrap();
    }
}

#[test]
fn a_staged_profile_activates_only_at_the_next_epoch_opening() {
    let mut s = market();
    let v1 = s.m.cfg.active_hash;
    s.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
        .unwrap();
    // Nothing changes before the opening.
    assert_eq!((s.m.risk.risk_version, s.m.cfg.params.calibrated), (1, 0));
    s.host.now = T0 + 3600;
    s.run(|e| e.risk_epoch_opened_with_guards()).unwrap();
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::RiskProfileActivated { risk_version: 2, effective_at, .. } if *effective_at == T0 + 3600)));
    assert_eq!(
        (
            s.m.risk.risk_version,
            s.m.cfg.active_version,
            s.m.cfg.params.calibrated
        ),
        (2, 2, 1)
    );
    assert_ne!(s.m.cfg.active_hash, v1);
    assert_eq!(s.m.risk.has_staged_profile, 0);
    // An opening with nothing staged keeps the version.
    s.run(|e| e.risk_epoch_opened_with_guards()).unwrap();
    assert_eq!(s.m.risk.risk_version, 2);
}

#[test]
fn the_monitor_can_restrict_and_raise_hazards_but_never_lower_them() {
    let mut s = market();
    let mon = addr(MONITOR);
    assert_eq!(
        s.run(|e| e.request_reduce_only(&addr(GOV), [0; 32])),
        Err(RiskError::RiskUnauthorized)
    );
    s.run(|e| e.request_reduce_only(&mon, [7; 32])).unwrap();
    assert_eq!(
        s.run(|e| e.pricing_context()).unwrap().stage,
        Stage::ReduceOnly
    );
    s.run(|e| e.clear_reduce_only(&mon, [8; 32])).unwrap();
    assert_eq!(
        s.run(|e| e.pricing_context()).unwrap().stage,
        Stage::Trading
    );
    let h = u(Q / 10_000);
    assert_eq!(
        s.run(|e| e.raise_hazards(&mon, h - u(1), h)),
        Err(RiskError::HazardDecrease)
    );
    s.run(|e| e.raise_hazards(&mon, u(Q / 100), h)).unwrap();
    // Reduce-only at once; the hazard itself only from the next epoch.
    assert_eq!(
        s.run(|e| e.pricing_context()).unwrap().stage,
        Stage::ReduceOnly
    );
    assert_eq!(s.m.cfg.params.hazard0_wad_per_day.get(), h);
    // A second raise builds on the staged profile, not the active one.
    assert_eq!(
        s.run(|e| e.raise_hazards(&mon, u(Q / 200), h)),
        Err(RiskError::HazardDecrease)
    );
    s.run(|e| e.risk_epoch_opened()).unwrap();
    assert_eq!(s.m.cfg.params.hazard0_wad_per_day.get(), u(Q / 100));
}

#[test]
fn expired_calibration_forces_one_x_and_the_release_decision_follows_the_context() {
    let mut s = market();
    let mut p = profile(5, true);
    p.realized.valid_until = T0 + 100;
    s.run(|e| e.stage_risk_params(&addr(GOV), &p)).unwrap();
    s.run(|e| e.risk_epoch_opened()).unwrap();
    assert!(s
        .run(|e| Ok(e.effective_params(T0 + 99).calibrated()))
        .unwrap());
    assert!(s
        .run(|e| Ok(!e.effective_params(T0 + 100).calibrated()))
        .unwrap());

    let none = OrderSums::default();
    let backed = CoverageInput {
        market_ok: true,
        ..CoverageInput::default()
    };
    let short = CoverageInput {
        d0_q: u(1),
        market_ok: true,
        ..CoverageInput::default()
    };
    let decide = |s: &mut Sim, cov: CoverageInput| {
        s.run(|e| e.risk_release_decision(i(0), i(0), &none, &cov))
            .unwrap()
    };
    // No index and no mark: nothing may leave.
    assert_eq!(
        decide(&mut s, backed),
        (false, RejectCode::InvalidPriceOrSize)
    );
    let lost = CoverageInput {
        market_ok: false,
        ..backed
    };
    assert_eq!(decide(&mut s, lost), (false, RejectCode::MarketCoverage));
    // At T the market is halted.
    s.host.now = s.m.acct.scheduled_t;
    assert_eq!(decide(&mut s, short), (false, RejectCode::Halted));
}

/// A profile's hash covers what the profile says, not storage left past its bins: two
/// profiles that differ only in unused envelope bins are the same profile and hash alike; a
/// change inside a live bin changes the hash.
#[test]
fn the_profile_hash_ignores_bins_past_each_envelope() {
    let s = market();
    let p = profile(5, true);
    let mut junk = p;
    junk.realized.h_secs[31] = 7;
    junk.realized.sigma_wad[20] = U256s::of(u(1));
    junk.template_env.h_secs[30] = 9;
    junk.template_env.sigma_wad[31] = U256s::of(u(3));
    assert!(p.realized.h_len < 20 && p.template_env.h_len < 30);
    let mut live = p;
    live.realized.sigma_wad[0] = U256s::of(p.realized.sigma_wad[0].get() + u(1));
    let mut s = s;
    let (hp, hj, hl) = s
        .run(|e| {
            Ok((
                e.profile_hash_of(&p),
                e.profile_hash_of(&junk),
                e.profile_hash_of(&live),
            ))
        })
        .unwrap();
    assert_eq!(hp, hj, "unused bins are not part of the profile");
    assert_ne!(hp, hl, "a live bin is");
}
