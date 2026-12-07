//! CP07 piece 2b: the lifecycle before any proposal, on listed markets with live engine markets
//! (eros-oracle, eros-venue and eros-engine SBF builds).
//! - A feed market: before T nothing halts and a request is `TooEarly`; at T `halt_scheduled`
//!   halts the engine through CPI (economic halt time T), pins the active trust set and the globals
//!   version, sets the void deadline once and moves to L1Pending; a second halt does nothing. From
//!   `T + bufferSecs` `request_resolution` emits the CRE request, at most once per
//!   `minRequestIntervalSecs`; from `T + l1TimeoutSecs` the market escalates to L2Pending, and at
//!   `l2StartedAt + l2DeadlineSecs` it opens.
//! - A market without a feed: a request is `NoFeed`, and the halt goes straight to L2Pending with
//!   `l2StartedAt = haltedAt`.
//! - The early check: only the monitor, only while the engine is reduce-only, only from None
//!   before T; it expires after the early TTL; a market in EarlyCheck still halts at T, and a
//!   request after `T + bufferSecs` halts a pre-halt market and requests in one call.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{Resolution, RESOLUTION_SEED};
use solana_signer::Signer;
use support::world::*;
use support::*;

fn res(w: &World, l: &Live) -> Resolution {
    w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]))
}

#[test]
fn a_feed_market_halts_at_t_requests_escalates_and_opens() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let g = testnet_globals();
    let p = pack_for(&w, [1; 32], now);
    let (tau, buffer, l1_timeout, l2, void) = (
        p.listing.tau,
        u64::from(p.text.feed.buffer_secs),
        u64::from(p.text.feed.l1_timeout_secs),
        u64::from(p.listing.l2_deadline_secs),
        u64::from(p.listing.void_secs),
    );
    let l = w.list_live(&p);

    // Before T: nothing halts; a request is too early.
    assert_eq!(
        w.step(
            "halt_scheduled (before T)",
            World::halt_step(&l, 1, ixn::HaltScheduled {})
        ),
        0
    );
    let i = World::halt_step(&l, 1, ixn::RequestResolution {});
    w.env.fails("request (before T)", &[i], &[], "TooEarly");
    assert_eq!(res(&w, &l).state, 0, "None");

    // At T: halted (scheduled: the economic halt time is T), pinned, L1Pending.
    w.env.set_time(tau as i64);
    assert_eq!(
        w.step(
            "halt_scheduled",
            World::halt_step(&l, 1, ixn::HaltScheduled {})
        ),
        1
    );
    let r = res(&w, &l);
    assert_eq!(
        (
            r.state,
            r.halted_at,
            r.void_deadline,
            r.trust_set_id,
            r.globals_version
        ),
        (3, tau, tau + void, 1, 1)
    );
    w.env.next_slot();
    assert_eq!(
        w.step(
            "halt_scheduled (again)",
            World::halt_step(&l, 1, ixn::HaltScheduled {})
        ),
        0
    );
    // Before T + bufferSecs a request is still too early.
    let i = World::halt_step(&l, 1, ixn::RequestResolution {});
    w.env
        .fails("request (inside the buffer)", &[i], &[], "TooEarly");

    // Requests: once, then not again inside minRequestIntervalSecs, then again.
    w.env.set_time((tau + buffer) as i64);
    assert_eq!(
        w.step(
            "request_resolution",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        1
    );
    let r = res(&w, &l);
    assert_eq!((r.request_count, r.last_request_at), (1, tau + buffer));
    w.env.next_slot();
    assert_eq!(
        w.step(
            "request (rate limited)",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        0
    );
    w.env
        .set_time((tau + buffer + u64::from(g.min_request_interval_secs)) as i64);
    assert_eq!(
        w.step(
            "request (again)",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        1
    );
    assert_eq!(res(&w, &l).request_count, 2);

    // Layer 2 from T + l1TimeoutSecs; Open at l2StartedAt + l2DeadlineSecs.
    w.env.set_time((tau + l1_timeout - 1) as i64);
    assert_eq!(
        w.step(
            "escalate (early)",
            World::progress(&l, ixn::EscalateToL2 {})
        ),
        0
    );
    let t2 = tau + l1_timeout;
    w.env.set_time(t2 as i64);
    assert_eq!(
        w.step("escalate_to_l2", World::progress(&l, ixn::EscalateToL2 {})),
        1
    );
    let r = res(&w, &l);
    assert_eq!((r.state, r.l2_started_at), (4, t2));
    w.env.set_time((t2 + l2 - 1) as i64);
    assert_eq!(
        w.step(
            "open (early)",
            World::progress(&l, ixn::OpenAfterDeadline {})
        ),
        0
    );
    w.env.set_time((t2 + l2) as i64);
    assert_eq!(
        w.step(
            "open_after_deadline",
            World::progress(&l, ixn::OpenAfterDeadline {})
        ),
        1
    );
    assert_eq!(res(&w, &l).state, 6, "Open");
    // Once open, the earlier steps do nothing.
    assert_eq!(
        w.step("escalate (open)", World::progress(&l, ixn::EscalateToL2 {})),
        0
    );
    assert_eq!(
        w.step(
            "request (open)",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        0
    );
}

#[test]
fn a_market_without_a_feed_halts_into_layer_two() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let mut p = pack_for(&w, [2; 32], now);
    p.listing.has_feed = false;
    p.text.feed = Default::default();
    let tau = p.listing.tau;
    let l = w.list_live(&p);
    let i = World::halt_step(&l, 1, ixn::RequestResolution {});
    w.env.fails("request (no feed)", &[i], &[], "NoFeed");
    w.env.set_time((tau + 7) as i64);
    assert_eq!(
        w.step(
            "halt_scheduled",
            World::halt_step(&l, 1, ixn::HaltScheduled {})
        ),
        1
    );
    let r = res(&w, &l);
    // A scheduled halt records T even when the keeper is late.
    assert_eq!((r.state, r.halted_at, r.l2_started_at), (4, tau, tau));
    assert_eq!(r.l1_observable_from, 0);
}

#[test]
fn the_early_check_is_the_monitors_while_reduce_only_and_expires() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let g = testnet_globals();
    let p = pack_for(&w, [3; 32], now);
    let (tau, buffer) = (p.listing.tau, u64::from(p.text.feed.buffer_secs));
    let l = w.list_live(&p);
    let monitor = w.monitor.insecure_clone();
    let stranger = kp();
    w.env
        .svm
        .airdrop(&stranger.pubkey(), 10_000_000_000)
        .unwrap();

    let i = World::early_check(&l, &stranger.pubkey());
    w.env
        .fails("early check (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = World::early_check(&l, &monitor.pubkey());
    w.env.fails(
        "early check (engine not reduce-only)",
        &[i],
        &[&monitor],
        "EngineCallFailed",
    );
    w.reduce_only(&l);
    let t0 = w.env.now() as u64;
    let i = World::early_check(&l, &monitor.pubkey());
    w.env.ok("request_early_check", &[i], &[&monitor]);
    let r = res(&w, &l);
    assert_eq!((r.state, r.early_started_at), (1, t0), "EarlyCheck");
    w.env.next_slot();
    let i = World::early_check(&l, &monitor.pubkey());
    let logs = w
        .env
        .fails("early check (again)", &[i], &[&monitor], "WrongState");
    assert_eq!(logged(&logs, "WrongState"), Some(1));

    // The TTL: not before, then back to None.
    w.env
        .set_time((t0 + u64::from(g.early_ttl_secs) - 1) as i64);
    assert_eq!(
        w.step("expire (early)", World::progress(&l, ixn::ExpireEarly {})),
        0
    );
    w.env.set_time((t0 + u64::from(g.early_ttl_secs)) as i64);
    assert_eq!(
        w.step("expire_early", World::progress(&l, ixn::ExpireEarly {})),
        1
    );
    let r = res(&w, &l);
    assert_eq!((r.state, r.early_started_at), (0, 0));

    // In EarlyCheck again, then T passes: a request after T + bufferSecs halts and requests.
    w.env.next_slot();
    let i = World::early_check(&l, &monitor.pubkey());
    w.env.ok("request_early_check (again)", &[i], &[&monitor]);
    w.env.set_time((tau + buffer) as i64);
    assert_eq!(
        w.step(
            "request (halts first)",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        1
    );
    let r = res(&w, &l);
    assert_eq!((r.state, r.halted_at, r.request_count), (3, tau, 1));
    // At or after T, the monitor's early check is the wrong state.
    let i = World::early_check(&l, &monitor.pubkey());
    let logs = w
        .env
        .fails("early check (halted)", &[i], &[&monitor], "WrongState");
    assert_eq!(logged(&logs, "WrongState"), Some(3));
}
