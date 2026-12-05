//! The calibrated 5x risk profile the leverage, liquidation and CU tests stage. A test fixture, not a calibration: the
//! CP13 local stack stages it for its liquidation market only (owner decision 2026-12-05).
use eros_risk::pod::U256s;
use eros_risk::state::{EnvelopeS, ParamsS};

const Q: u128 = 1_000_000_000_000_000_000;

/// The eros-risk `profile(5, true)` fixture.
pub fn calibrated_5x() -> ParamsS {
    let w = |v: u128| U256s::of(eros_math::U256::from(v));
    let env = || {
        let mut e = EnvelopeS {
            valid_from: 0,
            valid_until: u64::MAX,
            h_len: 1,
            sigma_len: 1,
            ..EnvelopeS::default()
        };
        e.h_secs[0] = 1_000_000_000_000;
        e.sigma_wad[0] = w(0);
        e
    };
    ParamsS {
        h0_secs: w(300),
        absorption_claims_per_min: w(1000),
        queue_secs: w(0),
        hazard0_wad_per_day: w(Q / 10_000),
        hazard1_wad_per_day: w(Q / 10_000),
        epsilon_wad: w(Q / 100),
        gamma_wad: w(3 * Q / 2),
        s_wad: w(Q / 200),
        lambda_wad_per_claim: w(Q / 1_000_000),
        deployment_cap_x: w(5),
        realized: env(),
        template_env: env(),
        template: 0,
        calibrated: 1,
        _pad: [0; 6],
    }
}
