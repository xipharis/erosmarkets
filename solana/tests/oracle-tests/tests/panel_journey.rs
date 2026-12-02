//! CP07 pieces 3 + 2c: the runner attestor's ed25519-signed `PanelResult` (SD-08).
//! - Post-T, on L2Pending markets (no feed, halted at T): a result signed for another cluster, one
//!   naming another market and one from a revoked attestor are refused; two NOT_YET labels keep the
//!   market waiting; a confident unanimous result through the auto gate records an L2_AUTO
//!   proposal, and the same signed result again is the wrong state; a result that fails the gate
//!   sends the market to Review, and as a proposal it is `GateClosed` with the failing rule.
//! - Early, on EarlyCheck markets: a confident unanimous result opens EarlyReview; anything else
//!   clears the check.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    MarketCore, PanelResult, Resolution, MARKET_CORE_SEED, PANEL_PURPOSE, RESOLUTION_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

const CATEGORY: [u8; 32] = [6; 32];
const URI: &[u8] = b"ipfs://bafy-evidence";

fn res(w: &World, l: &Live) -> Resolution {
    w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]))
}

/// A confident unanimous YES for `l` (phase 2 POST_T, set 1), valid for ten minutes.
fn result(w: &World, l: &Live, phase: u8) -> PanelResult {
    let core: MarketCore = w.env.anchor(&pda(&[MARKET_CORE_SEED, &l.id]));
    PanelResult {
        market_id: l.id,
        phase,
        attempt: 0,
        labels: [1; 3],
        calibrated_bps: [9_500; 3],
        evidence_hash: [8; 32],
        evidence_uri_hash: keccak(&[URI]),
        gate_hash: core.gate_hash,
        flags: 0,
        trust_set_id: 1,
        deadline: w.env.now() as u64 + 600,
    }
}

/// Submit `p` signed by the attestor (over `tag`'s domain) as a result; Ok(routed state).
fn submit(
    w: &mut World,
    l: &Live,
    p: &PanelResult,
    tag: [u8; 32],
    proposal: bool,
) -> Result<u8, String> {
    let msg = sd08_message(PANEL_PURPOSE, p, &tag);
    let a = w.attestor.insecure_clone();
    let ixs = if proposal {
        World::panel(
            l,
            1,
            1,
            &CATEGORY,
            &msg,
            &a,
            ixn::SubmitPanelProposal {
                p: p.clone(),
                evidence_uri: URI.to_vec(),
            },
        )
    } else {
        World::panel(
            l,
            1,
            1,
            &CATEGORY,
            &msg,
            &a,
            ixn::SubmitPanelResult {
                p: p.clone(),
                evidence_uri: URI.to_vec(),
            },
        )
    };
    w.env.next_slot();
    match w.env.send(&ixs, &[]) {
        Ok(m) => Ok(m.return_data.data.first().copied().unwrap_or(0)),
        Err(e) => Err(format!("{}{}", err_name(&e), logged_suffix(&e.meta.logs))),
    }
}

/// `(<code>)` when the program logged a coded error.
fn logged_suffix(logs: &[String]) -> String {
    for n in ["BadPayload", "GateClosed", "WrongState"] {
        if let Some(c) = logged(logs, n) {
            return format!("({c})");
        }
    }
    String::new()
}

/// A no-feed market halted into L2Pending at T.
fn l2_pending(w: &mut World, id: u8) -> Live {
    let now = w.env.now() as u64;
    let mut p = pack_for(w, [id; 32], now);
    p.listing.has_feed = false;
    p.text.feed = Default::default();
    w.list_live(&p)
}

#[test]
fn a_signed_panel_result_routes_post_t_markets() {
    let mut w = World::new();
    let (a, b, c) = (
        l2_pending(&mut w, 1),
        l2_pending(&mut w, 2),
        l2_pending(&mut w, 3),
    );
    let core: MarketCore = w.env.anchor(&pda(&[MARKET_CORE_SEED, &a.id]));
    let tau = core.tau;
    w.env.set_time(tau as i64);
    for l in [&a, &b, &c] {
        assert_eq!(
            w.step(
                "halt_scheduled",
                World::halt_step(l, 1, ixn::HaltScheduled {})
            ),
            1
        );
    }

    let p = result(&w, &a, 2);
    let mut expired = p.clone();
    expired.deadline = w.env.now() as u64 - 1;
    assert_eq!(
        submit(&mut w, &a, &expired, CLUSTER_TAG, false),
        Err("SignatureExpired".into())
    );
    assert_eq!(
        submit(&mut w, &a, &p, [7; 32], false),
        Err("BadSignature".into()),
        "another cluster"
    );
    let other = result(&w, &b, 2);
    assert_eq!(
        submit(&mut w, &a, &other, CLUSTER_TAG, false),
        Err("BadPayload(7)".into()),
        "another market"
    );
    let mut not_yet = p.clone();
    not_yet.labels = [4, 4, 1];
    assert_eq!(
        submit(&mut w, &a, &not_yet, CLUSTER_TAG, false),
        Ok(4),
        "NOT_YET: still L2Pending"
    );
    assert_eq!(
        submit(&mut w, &a, &p, CLUSTER_TAG, false),
        Ok(7),
        "the gate passes: Proposed"
    );
    let r = res(&w, &a);
    assert_eq!(
        (
            r.proposed,
            r.path,
            r.evidence_hash,
            r.evidence_uri.as_slice()
        ),
        (1, 2, [8; 32], URI)
    );
    assert_eq!(
        submit(&mut w, &a, &p, CLUSTER_TAG, false),
        Err("WrongState(7)".into()),
        "replayed"
    );

    // The gate: flags are rule 5. As a proposal it is refused; as a result it goes to Review.
    let mut flagged = result(&w, &b, 2);
    flagged.flags = 1;
    assert_eq!(
        submit(&mut w, &b, &flagged, CLUSTER_TAG, true),
        Err("GateClosed(5)".into())
    );
    assert_eq!(
        submit(&mut w, &b, &flagged, CLUSTER_TAG, false),
        Ok(5),
        "Review"
    );

    // A revoked attestor's signature is refused.
    let guardian = w.env.guardian.insecure_clone();
    let i = ix(
        eros_oracle::accounts::Revoke {
            guardian: guardian.pubkey(),
            config: config_pda(),
            trust_set: pda(&[eros_oracle::state::TRUST_SET_SEED, &1u32.to_le_bytes()]),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::RevokeAttestor {},
    );
    w.env.ok("revoke_attestor", &[i], &[&guardian]);
    let p = result(&w, &c, 2);
    assert_eq!(
        submit(&mut w, &c, &p, CLUSTER_TAG, false),
        Err("BadSignature".into()),
        "revoked"
    );
}

#[test]
fn an_early_panel_result_opens_early_review_or_clears_the_check() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let mut ls = Vec::new();
    for id in [1u8, 2] {
        let p = pack_for(&w, [id; 32], now);
        let l = w.list_live(&p);
        w.reduce_only(&l);
        let m = w.monitor.insecure_clone();
        let i = World::early_check(&l, &m.pubkey());
        w.env.ok("request_early_check", &[i], &[&m]);
        ls.push(l);
    }
    let p = result(&w, &ls[0], 1);
    assert_eq!(
        submit(&mut w, &ls[0], &p, CLUSTER_TAG, false),
        Ok(2),
        "EarlyReview"
    );
    assert_eq!(res(&w, &ls[0]).early_started_at, w.env.now() as u64);
    let mut split = result(&w, &ls[1], 1);
    split.labels = [1, 2, 1];
    assert_eq!(
        submit(&mut w, &ls[1], &split, CLUSTER_TAG, false),
        Ok(0),
        "cleared"
    );
    assert_eq!(res(&w, &ls[1]).early_started_at, 0);
}
