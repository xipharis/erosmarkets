//! CP04f workflows for the composed engine (`BookRiskEngine`), ported from the Solidity
//! `FastStartup` suite with its expected values: the real constructor, warm-up depth, `samplePerp`
//! capturing and sealing book samples so PERP/BASIS history builds in parallel with INDEX, and
//! one-time pricing activation exactly when every 60 s window is complete.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::OrderKind;
use eros_math::pricing::PricingProfile;
use eros_math::types::PricingMode;
use eros_risk::pod::U256s;
use eros_risk::sampler::EngineSettings;
use eros_risk::RiskError;
use support::*;

/// 46:40 into an hour, as the Solidity fixture.
const T0: u64 = 1_000_000;

/// `BookRiskEngineFixture.setUp`: listing at 1x, no funding, no liquidation cap; two 100-USDC
/// traders; governance activation.
fn engine() -> Sim {
    let mut s = Sim::new(8, T0);
    let mut l = listing(T0);
    l.deployment_cap_x = U256s::of(u(1));
    l.max_liq_lots_per_slot = 0;
    let settings = EngineSettings {
        profile: PricingProfile::FastTestnet,
        ..EngineSettings::default()
    };
    s.run(|e| e.init_engine(&addr(TREASURY), &l, &settings))
        .unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.custody();
    for k in 1..=2 {
        s.deposit_and_allocate(&trader(k), 100_000_000);
        s.run(|e| e.on_allocate(&trader(k), u(100_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    s.take_events();
    s
}

fn index(s: &mut Sim) {
    let seq = s.m.price.source_last_sequence + 1;
    let o = index_obs(seq, s.host.now, Q / 2);
    s.run(|e| e.submit_observation(&o, &addr(SIGNER), [0; 32]))
        .unwrap();
}

fn sample(s: &mut Sim) -> Result<bool, RiskError> {
    s.host.slot += 1;
    s.trade(|b, e| e.sample_perp(b))
}

#[test]
fn the_constructor_refuses_unsafe_initial_configurations() {
    let ok = {
        let mut l = listing(T0);
        l.deployment_cap_x = U256s::of(u(1));
        l.max_liq_lots_per_slot = 0;
        l
    };
    let bad: Vec<fn(&mut eros_risk::state::ListingS)> = vec![
        |l| l.deployment_cap_x = U256s::of(u(6)),
        |l| l.funding_enabled = 1,
        |l| l.max_traders = 512,
        |l| l.max_liq_lots_per_slot = 1, // 1x must not liquidate into the book
        |l| {
            l.deployment_cap_x = U256s::of(u(5)); // leverage needs a measured cap
        },
        |l| {
            l.deployment_cap_x = U256s::of(u(5));
            l.max_liq_lots_per_slot = (1 << 40) + 1;
        },
    ];
    for (k, f) in bad.iter().enumerate() {
        let mut l = ok;
        f(&mut l);
        let mut s = Sim::new(1, T0);
        let r = s.run(|e| e.init_engine(&addr(TREASURY), &l, &EngineSettings::default()));
        assert_eq!(r, Err(RiskError::UnsafeInitialConfiguration), "case {k}");
    }
    let mut s = Sim::new(1, T0);
    assert_eq!(
        s.run(|e| e.init_engine(&[0; 32], &ok, &EngineSettings::default())),
        Err(RiskError::InvalidDeploymentDependency)
    );
    // The initial profile is uncalibrated 1x even under a 5x listing, and needs a reserve seed.
    let mut five = ok;
    five.deployment_cap_x = U256s::of(u(5));
    five.max_liq_lots_per_slot = 10_000;
    let mut s = Sim::new(4, T0);
    s.run(|e| e.init_engine(&addr(TREASURY), &five, &EngineSettings::default()))
        .unwrap();
    assert_eq!(
        (
            s.m.cfg.params.calibrated,
            s.m.cfg.params.deployment_cap_x.get()
        ),
        (0, u(1))
    );
    assert_eq!(
        s.run(|e| e.activate_market(&addr(GOV))),
        Err(RiskError::ReserveSeedRequired)
    );
}

#[test]
fn warm_up_depth_is_real_funded_depth_around_the_index_point() {
    let mut s = engine();
    index(&mut s);
    s.place(&trader(1), order(OrderKind::PostOnly, true, 490, 500))
        .unwrap();
    s.place(&trader(2), order(OrderKind::PostOnly, false, 510, 500))
        .unwrap();
    let d = s.trade(|b, e| e.book_depth(b)).unwrap();
    assert_eq!((d.bid_depth_lots, d.ask_depth_lots), (u(500), u(500)));
    assert_eq!((d.bid_wad, d.ask_wad), (u(49 * Q / 100), u(51 * Q / 100)));
    assert_eq!(s.run(|e| e.leverage_caps()).unwrap(), (u(1), u(1)));
}

#[test]
fn parallel_history_activates_the_mark_mid_epoch_after_exactly_sixty_seconds() {
    let mut s = engine();
    index(&mut s);
    let launch = s.host.now;
    let epoch = s.m.acct.epoch.id;
    s.place(&trader(1), order(OrderKind::PostOnly, true, 490, 500))
        .unwrap();
    s.place(&trader(2), order(OrderKind::PostOnly, false, 510, 500))
        .unwrap();
    let mut activated = None;
    for _ in 0..20 {
        sample(&mut s).unwrap();
        if s.run(|e| e.activate_pricing()).is_ok() {
            activated = Some(s.host.now);
            break;
        }
        assert_eq!(
            sample_same_slot(&mut s),
            Err(RiskError::SameBlockBookSample)
        );
        s.host.now += 10;
        index(&mut s);
    }
    // Captures at t0, sealed by each newer INDEX point: PERP coverage starts at t0.
    assert_eq!(
        activated.map(|t| t - launch),
        Some(60),
        "first complete windows"
    );
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(c.pricing_mode, PricingMode::NormalPricing);
    assert!(c.mark_ok);
    assert_eq!(c.mark_wad, u(Q / 2));
    assert_eq!(
        s.m.acct.epoch.id, epoch,
        "activation does not open an epoch"
    );
    assert_eq!(c.risk_version, 1);
    assert_eq!(
        s.run(|e| e.leverage_caps()).unwrap(),
        (u(1), u(1)),
        "uncalibrated stays 1x"
    );
}

fn sample_same_slot(s: &mut Sim) -> Result<bool, RiskError> {
    s.trade(|b, e| e.sample_perp(b))
}
