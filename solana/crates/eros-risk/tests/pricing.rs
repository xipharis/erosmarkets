//! CP04d workflows: authenticated observation ingress (every rejection, in EVM order), the
//! observation rings and TWAP windows across a ring wrap, freshness gaps and their epoch latch,
//! the movement restriction, the warm-up index point, and BOOTSTRAP → NORMAL_PRICING with the
//! mark and its time band. Expected values are hand arithmetic or an independent per-second sum.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::lifecycle::Admission;
use eros_math::pricing::PricingProfile;
use eros_math::types::{PricingMode, Stage};
use eros_risk::pricing::Observation;
use eros_risk::state::{INDEX, PERP, RING};
use eros_risk::{Event, RiskError};
use support::*;

const T0: u64 = 1_000_000;
const T: u64 = T0 + 10 * 86_400;
const MID: [u8; 32] = [1; 32];
const SRC: [u8; 32] = [2; 32];
const RULES: [u8; 32] = [3; 32];
const SIGNER: u64 = 0x516;
const CENT: u128 = Q / 100; // 0.01 in wad

fn market(profile: PricingProfile) -> Sim {
    let mut s = Sim::new(4, T0);
    s.m.price.profile = profile as u8;
    s.run(|e| {
        e.init_storage(&addr(0x777), T, false, false)?;
        e.init_ingress(MID, SRC, u(500), u(5 * CENT));
        e.configure_source(&addr(SIGNER), RULES)?;
        e.init_risk_pricing(T0, u(5 * CENT), [9; 32])
    })
    .unwrap();
    s
}

/// A depth-valid observation at `t` with impact mid `price` (bid/ask ±0.01, depth 500).
fn obs(seq: u64, t: u64, price: u128) -> Observation {
    Observation {
        market_id: MID,
        source_id: SRC,
        sequence: seq,
        observed_at: t,
        published_at: t,
        price_wad: u(price),
        impact_bid_wad: u(price - CENT),
        impact_ask_wad: u(price + CENT),
        bid_depth_lots: u(500),
        ask_depth_lots: u(500),
        source_rules_hash: RULES,
    }
}

fn submit(s: &mut Sim, o: &Observation) -> Result<(), RiskError> {
    s.run(|e| e.submit_observation(o, &addr(SIGNER), e.observation_digest(o)))
}

#[test]
fn ingress_rejects_every_unauthenticated_or_inconsistent_observation_in_order() {
    let mut s = market(PricingProfile::Production);
    s.host.now = T0 + 100;
    submit(&mut s, &obs(5, T0 + 50, Q / 2)).unwrap();
    let ev = s.take_events();
    assert!(
        matches!(ev[0], Event::ObservationAccepted { sequence: 5, accepted_at, depth_valid: true, .. } if accepted_at == T0 + 100)
    );
    let base = obs(6, T0 + 60, Q / 2);
    let cases: Vec<(Observation, RiskError)> = vec![
        (
            Observation {
                market_id: [0; 32],
                ..base
            },
            RiskError::WrongMarket,
        ),
        (
            Observation {
                source_id: [0; 32],
                ..base
            },
            RiskError::UnknownSource,
        ),
        (
            Observation {
                source_rules_hash: [0; 32],
                ..base
            },
            RiskError::UnknownSource,
        ),
        (
            Observation {
                sequence: 5,
                ..base
            },
            RiskError::DuplicateOrOldSequence,
        ),
        (
            Observation {
                observed_at: T0 + 49,
                published_at: T0 + 60,
                ..base
            },
            RiskError::BackwardsObservation,
        ),
        (
            Observation {
                observed_at: T0 + 61,
                published_at: T0 + 60,
                ..base
            },
            RiskError::BadTimestampOrder,
        ),
        (
            Observation {
                observed_at: T0 + 60,
                published_at: T0 + 101,
                ..base
            },
            RiskError::FutureTimestamp,
        ),
        (
            Observation {
                impact_ask_wad: u(Q + 1),
                ..base
            },
            RiskError::BadPrice,
        ),
        // A valid depth summary whose signed price is not its impact mid.
        (
            Observation {
                price_wad: u(Q / 2 + 1),
                ..base
            },
            RiskError::BadPrice,
        ),
    ];
    for (o, want) in cases {
        assert_eq!(submit(&mut s, &o), Err(want), "{o:?}");
    }
    assert_eq!(
        s.run(|e| e.submit_observation(&base, &addr(0xBAD), e.observation_digest(&base))),
        Err(RiskError::BadSignature)
    );
    // Too little depth: accepted as an invalid sample with mid 0, whatever price was signed.
    let thin = Observation {
        bid_depth_lots: u(499),
        price_wad: u(123),
        ..base
    };
    submit(&mut s, &thin).unwrap();
    assert!(
        matches!(s.take_events()[0], Event::ObservationAccepted { depth_valid: false, price_wad, .. } if price_wad == u(0))
    );
    assert_eq!(s.m.price.source_last_sequence, 6);
    // The source is pinned once.
    assert_eq!(
        s.run(|e| e.configure_source(&addr(1), RULES)),
        Err(RiskError::SourceAlreadyConfigured)
    );
}

#[test]
fn twap_windows_match_reference_after_ring_wrap() {
    let mut s = market(PricingProfile::Production);
    // 1300 samples, one every 7 s with a few gaps longer than the 30 s carry, so the ring wraps.
    let mut samples = Vec::new();
    let mut t = T0;
    for k in 0..1300u64 {
        t += if k % 97 == 0 { 45 } else { 7 };
        let price = (Q / 4 + (k as u128 * 7919 % 1000) * CENT / 10) as i128;
        samples.push((t, price));
        s.host.now = t;
        s.run(|e| e.append(INDEX, t, i(price), true).map(|_| ()))
            .unwrap();
    }
    assert_eq!(s.obs.count[INDEX] as usize, RING);
    // Independent reference: integrate second by second (carry 30 s).
    let reference = |end: u64, window: u64| -> Option<i128> {
        let (mut sum, mut covered) = (0i128, 0u64);
        for sec in end - window..end {
            let last = samples.iter().rev().find(|(ts, _)| *ts <= sec);
            if let Some((ts, p)) = last {
                if sec - ts < 30 {
                    sum += p;
                    covered += 1;
                }
            }
        }
        (covered == window).then(|| sum.div_euclid(window as i128))
    };
    let last_t = samples.last().unwrap().0;
    let (mut available, mut unavailable) = (0, 0);
    for k in (1300 - RING + 50..1300).step_by(13) {
        for window in [60u64, 300, 900] {
            let end = samples[k].0 + (k as u64 % 5);
            let got = s.run(|e| e.window_twap(INDEX, end, window)).unwrap();
            let want = reference(end, window);
            assert_eq!(got.available, want.is_some(), "end {end} window {window}");
            match want {
                Some(w) => {
                    assert_eq!(got.twap_wad, i(w), "end {end} window {window}");
                    available += 1;
                }
                None => unavailable += 1,
            }
        }
    }
    assert!(
        available > 50 && unavailable > 20,
        "{available} covered, {unavailable} not"
    );
    // Before the oldest retained checkpoint (after the wrap), history is unanswerable.
    let oldest = samples[1300 - RING].0;
    assert!(
        !s.run(|e| e.window_twap(INDEX, oldest + 10, 300))
            .unwrap()
            .available
    );
    // A sample in the past is rejected; one at the same second replaces the last price.
    assert_eq!(
        s.run(|e| e.append(INDEX, last_t - 1, i(1), true).map(|_| ())),
        Err(RiskError::NonMonotoneSample)
    );
    s.run(|e| e.append(INDEX, last_t, i(7), true).map(|_| ()))
        .unwrap();
    assert_eq!(s.run(|e| e.value_at(INDEX, last_t)).unwrap(), Some(i(7)));
}

#[test]
fn a_freshness_gap_latches_the_epochs_funding_stop_even_after_the_index_recovers() {
    let mut s = market(PricingProfile::Production);
    s.host.now = T0 + 10;
    submit(&mut s, &obs(1, T0 + 10, Q / 2)).unwrap();
    // The epoch opens while the index is fresh, so nothing is latched yet.
    s.run(|e| {
        e.guards_on_epoch_opening(T0 + 10);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.m.risk.epoch_fresh_stop, 0);
    assert_eq!(s.m.risk.fresh_through, T0 + 40, "observedAt + 30 s carry");
    // Next valid sample arrives 50 s later: coverage broke at T0 + 40.
    s.host.now = T0 + 60;
    submit(&mut s, &obs(2, T0 + 60, Q / 2)).unwrap();
    let ev = s.take_events();
    assert!(ev.iter().any(|x| matches!(x, Event::FreshnessGap { gap_start, resumed_at, .. } if *gap_start == T0 + 40 && *resumed_at == T0 + 60)));
    assert_eq!(s.m.risk.fresh_through, T0 + 90);
    s.host.now = T0 + 70;
    submit(&mut s, &obs(3, T0 + 70, Q / 2)).unwrap();
    assert_eq!(
        s.run(|e| Ok(e.funding_fresh_through())).unwrap(),
        T0 + 40,
        "latched for this epoch"
    );
    // An invalid sample ends the carry at once.
    let mut thin = obs(4, T0 + 75, Q / 2);
    thin.ask_depth_lots = u(0);
    s.host.now = T0 + 75;
    submit(&mut s, &thin).unwrap();
    assert_eq!(s.m.risk.fresh_through, T0 + 75);
    // A new epoch that opens fresh clears the latch; one that opens stale latches at its start.
    s.run(|e| {
        e.guards_on_epoch_opening(T0 + 70);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.run(|e| Ok(e.funding_fresh_through())).unwrap(), T0 + 75);
    s.run(|e| {
        e.guards_on_epoch_opening(T0 + 80);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.run(|e| Ok(e.funding_fresh_through())).unwrap(), T0 + 80);
}

#[test]
fn a_ten_cent_index_move_within_300_seconds_restricts_the_market_to_reduce_only() {
    let mut s = market(PricingProfile::FastTestnet); // 120 s index carry keeps old points fresh
    let mut t = T0 + 400;
    for (k, price) in [(1u64, 50u128), (2, 55), (3, 60)] {
        s.host.now = t;
        submit(&mut s, &obs(k, t, price * CENT)).unwrap();
        t += 100;
    }
    // At T0 + 600 the point 300 s earlier (T0 + 300) precedes every sample: no restriction yet.
    assert_eq!(s.m.risk.movement_restricted, 0);
    s.host.now = T0 + 700;
    submit(&mut s, &obs(4, T0 + 700, 61 * CENT)).unwrap();
    // 300 s earlier is the T0 + 400 sample itself: 0.61 - 0.50 = 0.11 > 0.10.
    let ev = s.take_events();
    assert!(ev
        .iter()
        .any(|x| matches!(x, Event::MovementRestriction { at, .. } if *at == T0 + 700)));
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert!(c.monitor_restricted);
    assert_eq!(c.stage, Stage::ReduceOnly);
}

/// Index 0.50 every 10 s and book captures with impact 0.49/0.51 (mid 0.50) every 10 s.
fn feed(s: &mut Sim, from: u64, to: u64, perp_mid: u128, seq: &mut u64) {
    let mut t = from;
    while t <= to {
        s.host.now = t;
        *seq += 1;
        submit(s, &obs(*seq, t, Q / 2)).unwrap();
        let (b, a) = (u(perp_mid - CENT), u(perp_mid + CENT));
        s.run(|e| e.record_perp(t, b, a, u(500), u(500))).unwrap();
        t += 10;
    }
}

#[test]
fn fast_startup_promotes_to_normal_pricing_once_every_window_is_complete() {
    let mut s = market(PricingProfile::FastTestnet);
    let mut seq = 0;
    feed(&mut s, T0, T0 + 50, Q / 2, &mut seq);
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert!(!c.index_ok && !c.mark_ok);
    assert_eq!(c.admission, Admission::None);
    // Warm-up: the latest fresh index point centres quotes before the first full window.
    assert_eq!(s.run(|e| e.warmup_index_point(&c)).unwrap(), Some(u(Q / 2)));
    assert_eq!(
        s.run(|e| e.activate_pricing_core()),
        Err(RiskError::PricingActivationUnavailable)
    );

    feed(&mut s, T0 + 60, T0 + 60, Q / 2, &mut seq);
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert!(
        c.index_ok && !c.mark_ok,
        "warm data is never a leveraged mark in BOOTSTRAP"
    );
    assert_eq!(
        (c.index_wad, c.admission),
        (u(Q / 2), Admission::BackedOnly)
    );
    assert_eq!(s.run(|e| e.warmup_index_point(&c)).unwrap(), None);
    s.run(|e| e.activate_pricing_core()).unwrap();
    assert!(s.take_events().iter().any(|x| matches!(
        x,
        Event::PricingModeChanged {
            mode: 1,
            risk_version: 1,
            ..
        }
    )));
    let c = s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(c.pricing_mode, PricingMode::NormalPricing);
    assert!(c.mark_ok);
    assert_eq!((c.mark_wad, c.admission), (u(Q / 2), Admission::Leveraged));
    assert_eq!(
        s.run(|e| e.activate_pricing_core()),
        Err(RiskError::PricingActivationUnavailable),
        "one time"
    );
}

#[test]
fn the_mark_is_clamped_to_the_shrinking_band_around_the_index() {
    let mut s = market(PricingProfile::FastTestnet);
    let mut seq = 0;
    // The book quotes 0.60 while the index is 0.50: basis 0.10, every candidate is 0.60.
    feed(&mut s, T0, T0 + 60, 60 * CENT, &mut seq);
    s.run(|e| e.activate_pricing_core()).unwrap();
    let c = s.run(|e| e.pricing_context()).unwrap();
    // b(t) = floor(0.05 * (T - t) / (T - listedAt)) = floor(5e16 * 863,940 / 864,000).
    assert_eq!(c.mark_wad, u(Q / 2 + 49_996_527_777_777_777));
    // Production never takes the fast path.
    let mut p = market(PricingProfile::Production);
    let mut seq = 0;
    feed(&mut p, T0, T0 + 60, Q / 2, &mut seq);
    assert_eq!(
        p.run(|e| e.activate_pricing_core()),
        Err(RiskError::PricingActivationUnavailable)
    );
    assert_eq!(
        p.run(|e| e.value_at(PERP, T0 + 60)).unwrap(),
        Some(i(Q as i128 / 2))
    );
}

/// SD-08: the source signs `sha256(domain || encoding)` with
/// `domain = sha256("eros:" || "observation" || program_id || cluster_tag || version)` (version
/// 1, u32 little-endian) and the observation's fixed 280-byte encoding. The engine derives the
/// digest itself and refuses any other with `BadSignature`, so a signature over one
/// observation, or under another program, cluster or version, can never admit this one. The
/// expected bytes are built here from that specification with an independent sha256.
#[test]
fn a_signature_over_any_other_observation_or_market_is_refused() {
    use sha2::{Digest, Sha256};
    let mut s = market(PricingProfile::FastTestnet);
    let (program, cluster) = ([0x50; 32], [0xA1; 32]);
    let domain = |program: &[u8; 32], cluster: &[u8; 32], version: u32| -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"eros:");
        h.update(b"observation");
        h.update(program);
        h.update(cluster);
        h.update(version.to_le_bytes());
        h.finalize().into()
    };
    s.m.cfg.observation_domain = domain(&program, &cluster, 1);
    let t = s.host.now;
    let o = obs(1, t, Q / 2);
    let spec = |domain: &[u8; 32], o: &Observation| -> [u8; 32] {
        let mut enc = Vec::new();
        enc.extend_from_slice(&o.market_id);
        enc.extend_from_slice(&o.source_id);
        for v in [o.sequence, o.observed_at, o.published_at] {
            enc.extend_from_slice(&v.to_le_bytes());
        }
        for v in [
            o.price_wad,
            o.impact_bid_wad,
            o.impact_ask_wad,
            o.bid_depth_lots,
            o.ask_depth_lots,
        ] {
            enc.extend_from_slice(&v.to_le_bytes());
        }
        enc.extend_from_slice(&o.source_rules_hash);
        assert_eq!(enc.len(), 280);
        let mut h = Sha256::new();
        h.update(domain);
        h.update(&enc);
        h.finalize().into()
    };
    let here = domain(&program, &cluster, 1);
    let right = spec(&here, &o);
    assert_eq!(s.run(|e| Ok(e.observation_digest(&o))).unwrap(), right);
    let mut next = o;
    next.sequence = 2;
    let mut cheaper = o;
    cheaper.price_wad = u(Q / 2 - CENT);
    for wrong in [
        spec(&here, &next),
        spec(&here, &cheaper),
        spec(&domain(&program, &[0xB2; 32], 1), &o), // another cluster
        spec(&domain(&[0x51; 32], &cluster, 1), &o), // another program
        spec(&domain(&program, &cluster, 2), &o),    // another version
        [0; 32],
    ] {
        assert_eq!(
            s.run(|e| e.submit_observation(&o, &addr(SIGNER), wrong)),
            Err(RiskError::BadSignature)
        );
    }
    assert_eq!(s.m.price.source_last_sequence, 0, "nothing was accepted");
    s.run(|e| e.submit_observation(&o, &addr(SIGNER), right))
        .unwrap();
    assert!(s.take_events().iter().any(
        |e| matches!(e, Event::ObservationAccepted { payload_digest, sequence: 1, .. } if *payload_digest == right)
    ));
    // The domain function the program uses gives the same bytes.
    let sha = |parts: &[&[u8]]| -> [u8; 32] {
        let mut h = Sha256::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().into()
    };
    assert_eq!(
        eros_risk::pricing::observation_domain(&sha, &program, &cluster),
        here
    );
}
