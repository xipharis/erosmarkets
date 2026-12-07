//! CP07 pieces 3 + 2c: committee `ReviewedProposal`s with threshold ed25519 signatures (SD-08,
//! SD-14). Post-T, from Open, under the pinned set: one signature below the threshold, a revoked
//! member's or a repeated member's signature does not count; two distinct members record a
//! REVIEWED proposal. Early, from EarlyReview, under the active set: the payload must say `early`,
//! and the proposal halts the engine at once (the halt time is now, before T).
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    MarketCore, PanelResult, Resolution, ReviewedProposal, MARKET_CORE_SEED, PANEL_PURPOSE,
    RESOLUTION_SEED, RESOLUTION_SIGNER_SEED, REVIEWED_PURPOSE,
};
use solana_keypair::Keypair;
use solana_signer::Signer;
use support::world::*;
use support::*;

const URI: &[u8] = b"ipfs://bafy-review-note";

fn res(w: &World, l: &Live) -> Resolution {
    w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]))
}

fn proposal(w: &World, l: &Live, early: bool) -> ReviewedProposal {
    ReviewedProposal {
        market_id: l.id,
        outcome: 2,
        evidence_hash: [8; 32],
        evidence_uri_hash: keccak(&[URI]),
        note_hash: [9; 32],
        attempt: 0,
        rejected_mask: 0,
        early,
        trust_set_id: 1,
        deadline: w.env.now() as u64 + 600,
    }
}

fn submit_ixs(
    l: &Live,
    p: &ReviewedProposal,
    signers: &[&Keypair],
) -> Vec<solana_instruction::Instruction> {
    reviewed_ixs(l, p, signers, URI)
}

fn reviewed_ixs(
    l: &Live,
    p: &ReviewedProposal,
    signers: &[&Keypair],
    uri: &[u8],
) -> Vec<solana_instruction::Instruction> {
    let msg = sd08_message(REVIEWED_PURPOSE, p, &CLUSTER_TAG);
    let submit = ix(
        eros_oracle::accounts::Reviewed {
            config: config_pda(),
            core: pda(&[MARKET_CORE_SEED, &l.id]),
            resolution: pda(&[RESOLUTION_SEED, &l.id]),
            trust_set: pda(&[
                eros_oracle::state::TRUST_SET_SEED,
                &p.trust_set_id.to_le_bytes(),
            ]),
            group: solana_sdk_ids::system_program::id(),
            instructions: solana_sdk_ids::sysvar::instructions::ID,
            resolution_signer: pda(&[RESOLUTION_SIGNER_SEED]),
            engine: World::engine_accounts(l),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SubmitReviewedProposal {
            p: p.clone(),
            evidence_uri: uri.to_vec(),
        },
    );
    vec![ed25519_ix(&msg, signers), submit]
}

fn send(w: &mut World, ixs: &[solana_instruction::Instruction]) -> Result<(), String> {
    w.env.next_slot();
    w.env.send(ixs, &[]).map(|_| ()).map_err(|e| err_name(&e))
}

#[test]
fn reviewed_proposals_require_ordered_active_committee_signers() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let mut p = pack_for(&w, [1; 32], now);
    p.listing.has_feed = false;
    p.text.feed = Default::default();
    let (tau, l2) = (p.listing.tau, u64::from(p.listing.l2_deadline_secs));
    let l = w.list_live(&p);
    w.env.set_time(tau as i64);
    assert_eq!(
        w.step("halt", World::halt_step(&l, 1, ixn::HaltScheduled {})),
        1
    );
    w.env.set_time((tau + l2) as i64);
    assert_eq!(
        w.step("open", World::progress(&l, ixn::OpenAfterDeadline {})),
        1
    );

    let c: Vec<Keypair> = w.committee.iter().map(|k| k.insecure_clone()).collect();
    let prop = proposal(&w, &l, false);
    let mut expired = prop.clone();
    expired.deadline = w.env.now() as u64 - 1;
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &expired, &[&c[0], &c[1]])),
        Err("SignatureExpired".into())
    );
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &prop, &[&c[0]])),
        Err("NotEnoughSignatures".into()),
        "1 < threshold 2"
    );
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &prop, &[&c[0], &c[0]])),
        Err("SignersNotSorted".into()),
        "one member twice"
    );
    let stranger = kp();
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &prop, &[&c[1], &c[0]])),
        Err("SignersNotSorted".into())
    );
    let mut mixed = [&c[0], &stranger];
    mixed.sort_by_key(|k| k.pubkey());
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &prop, &mixed)),
        Err("NotCommitteeMember".into()),
        "a non-member"
    );
    let guardian = w.env.guardian.insecure_clone();
    let i = ix(
        eros_oracle::accounts::Revoke {
            guardian: guardian.pubkey(),
            config: config_pda(),
            trust_set: pda(&[eros_oracle::state::TRUST_SET_SEED, &1u32.to_le_bytes()]),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::RevokeCommitteeMember {
            member: c[2].pubkey(),
        },
    );
    w.env.ok("revoke_committee_member", &[i], &[&guardian]);
    assert_eq!(
        send(&mut w, &submit_ixs(&l, &prop, &[&c[0], &c[2]])),
        Err("NotCommitteeMember".into()),
        "a revoked member"
    );
    let ixs = submit_ixs(&l, &prop, &[&c[0], &c[1]]);
    send(&mut w, &ixs).unwrap();
    let r = res(&w, &l);
    assert_eq!(
        (r.state, r.proposed, r.path),
        (7, 2, 3),
        "Proposed, NO, REVIEWED"
    );
}

#[test]
fn an_early_reviewed_proposal_halts_the_market() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let p = pack_for(&w, [1; 32], now);
    let tau = p.listing.tau;
    let l = w.list_live(&p);
    w.reduce_only(&l);
    let m = w.monitor.insecure_clone();
    let i = World::early_check(&l, &m.pubkey());
    w.env.ok("request_early_check", &[i], &[&m]);
    // EarlyCheck → EarlyReview by a confident unanimous attestor result.
    let core: MarketCore = w.env.anchor(&pda(&[MARKET_CORE_SEED, &l.id]));
    let pr = PanelResult {
        market_id: l.id,
        phase: 1,
        attempt: 0,
        labels: [1; 3],
        calibrated_bps: [9_500; 3],
        evidence_hash: [8; 32],
        evidence_uri_hash: keccak(&[URI]),
        gate_hash: core.gate_hash,
        flags: 0,
        trust_set_id: 1,
        deadline: now + 600,
    };
    let a = w.attestor.insecure_clone();
    let msg = sd08_message(PANEL_PURPOSE, &pr, &CLUSTER_TAG);
    let ixs = World::panel(
        &l,
        1,
        1,
        &[6; 32],
        &msg,
        &a,
        ixn::SubmitPanelResult {
            p: pr,
            evidence_uri: URI.to_vec(),
        },
    );
    w.env.ok("submit_panel_result", &ixs, &[]);
    assert_eq!(res(&w, &l).state, 2, "EarlyReview");

    let c: Vec<Keypair> = w.committee.iter().map(|k| k.insecure_clone()).collect();
    let late = proposal(&w, &l, false);
    let logs = match w.env.send(&submit_ixs(&l, &late, &[&c[0], &c[1]]), &[]) {
        Err(e) => e.meta.logs,
        Ok(_) => panic!("an early proposal must say early"),
    };
    assert_eq!(logged(&logs, "BadPayload"), Some(1));
    let early = proposal(&w, &l, true);
    send(&mut w, &submit_ixs(&l, &early, &[&c[0], &c[1]])).unwrap();
    let r = res(&w, &l);
    // The engine's economic halt time is before T; the void deadline counts from T.
    assert_eq!(
        (r.state, r.trust_set_id),
        (7, 1),
        "Proposed under the active set"
    );
    assert!(r.halted_at != 0 && r.halted_at < tau, "halted early");
    assert_eq!(r.void_deadline, tau + u64::from(p.listing.void_secs));
}

/// SD-14 packet measurements include the payer signature, compute budget, shared ed25519 digest,
/// every account and the complete wire encoding. Execute the maximum through a real lookup table.
#[test]
fn threshold_packet_bound_with_lookup_table() {
    use eros_oracle::{accounts, TrustSet, TRUST_SET_SEED, WATCHDOG_SEED};
    use support::lookup;

    let mut w = World::new();
    let mut members: Vec<_> = (0..7).map(|_| kp()).collect();
    members.sort_by_key(|k| k.pubkey());
    let signers: Vec<_> = members.iter().collect();
    let gov = w.env.governance.insecure_clone();
    let current: TrustSet = w.env.anchor(&pda(&[TRUST_SET_SEED, &1u32.to_le_bytes()]));
    let mut t = current.cfg;
    t.committee = members.iter().map(Signer::pubkey).collect();
    t.threshold = 6;
    let set = pda(&[TRUST_SET_SEED, &2u32.to_le_bytes()]);
    w.env.ok(
        "create threshold set",
        &[ix(
            accounts::CreateTrustSet {
                governance: gov.pubkey(),
                config: config_pda(),
                trust_set: set,
                watchdog: pda(&[WATCHDOG_SEED, t.watchdog.as_ref()]),
                venue_config: venue_pda(),
                system_program: solana_sdk_ids::system_program::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::CreateTrustSet { t },
        )],
        &[&gov],
    );
    w.env.ok(
        "activate threshold set",
        &[ix(
            accounts::ActivateTrustSet {
                governance: gov.pubkey(),
                config: config_pda(),
                trust_set: set,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::ActivateTrustSet {},
        )],
        &[&gov],
    );

    let (l, tau) = w.listed_no_feed(8, [0; 32]);
    w.env.set_time(tau as i64);
    w.halt(&l);
    let core: MarketCore = w.env.anchor(&pda(&[MARKET_CORE_SEED, &l.id]));
    w.env
        .set_time((tau + u64::from(core.l2_deadline_secs)) as i64);
    assert_eq!(
        w.step("open", World::progress(&l, ixn::OpenAfterDeadline {})),
        1
    );
    let mut p = proposal(&w, &l, false);
    p.trust_set_id = 2;
    let table = lookup::create_table(&mut w.env, &reviewed_ixs(&l, &p, &signers[..1], URI));
    let mut largest = None;
    // Signed wire sizes for one committee member, by URI length. Each additional member needs
    // 14 offset bytes, a 32-byte key and a 64-byte signature; the digest is shared.
    for (uri, legacy_one, v0_one, legacy_cap, v0_cap) in [
        (&b"x"[..], 1043, 614, 2, 6),
        (URI, 1065, 636, 2, 6),
        (&[b'x'; 69], 1111, 682, 2, 6),
        (&[b'x'; 256], 1298, 869, 0, 4),
    ] {
        p.evidence_uri_hash = keccak(&[uri]);
        for count in 1..=signers.len() {
            let ixs = reviewed_ixs(&l, &p, &signers[..count], uri);
            let legacy_size = lookup::packet_bytes(&lookup::signed(&w.env, &ixs, &[], None));
            let v0 = lookup::signed(&w.env, &ixs, &[], Some(&table));
            let v0_size = lookup::packet_bytes(&v0);
            let additional = (count - 1) * 110;
            assert_eq!(
                (legacy_size, v0_size),
                (legacy_one + additional, v0_one + additional)
            );
            assert_eq!(legacy_size <= lookup::PACKET_BYTES, count <= legacy_cap);
            assert_eq!(v0_size <= lookup::PACKET_BYTES, count <= v0_cap);
            if v0_size == lookup::PACKET_BYTES {
                assert_eq!((count, uri.len()), (6, 69));
                largest = Some(v0);
            }
        }
    }
    lookup::send(&mut w.env, largest.unwrap()).expect("maximum threshold reviewed proposal");
    assert_eq!(res(&w, &l).state, 7);
}
