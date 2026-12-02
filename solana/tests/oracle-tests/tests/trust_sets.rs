//! CP07 piece 2a: trust sets, guardian revocations and watchdog heartbeats on the SBF build.
//! Governance alone creates trust sets: each C.3 rule refuses with its `BadTrustSet` code, in the
//! EVM order, and nothing is written. Ids count from 1 and a set is inactive until activated; an
//! unknown id is `BadTrustSet(0)`'s case (no such account). The guardian alone revokes, with
//! immediate effect on the set: a workflow id (every slot holding it), the attestor, a committee
//! member (a member only), the watchdog (once: its key keeps beating while another set names it).
//! A watchdog beats only while some set names it unrevoked.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::state::*;
use solana_signer::Signer;
use support::*;

fn set_pda(id: u32) -> Pk {
    pda(&[TRUST_SET_SEED, &id.to_le_bytes()])
}

fn watchdog_pda(key: &Pk) -> Pk {
    pda(&[WATCHDOG_SEED, key.as_ref()])
}

fn venue_pda() -> Pk {
    Pk::find_program_address(&[eros_venue::VENUE_SEED], &eros_venue::ID).0
}

fn create(
    _env: &Env,
    gov: &Pk,
    next_id: u32,
    t: &TrustSetInput,
) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::CreateTrustSet {
            governance: *gov,
            config: config_pda(),
            trust_set: set_pda(next_id),
            watchdog: watchdog_pda(&t.watchdog),
            venue_config: venue_pda(),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::CreateTrustSet { t: t.clone() },
    )
}

fn activate(gov: &Pk, set: u32) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::ActivateTrustSet {
            governance: *gov,
            config: config_pda(),
            trust_set: set_pda(set),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::ActivateTrustSet {},
    )
}

fn revoke(
    guardian: &Pk,
    set: u32,
    data: impl anchor_lang::InstructionData,
) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::Revoke {
            guardian: *guardian,
            config: config_pda(),
            trust_set: set_pda(set),
            event_authority: event_authority(),
            program: id(),
        },
        data,
    )
}

fn revoke_watchdog(guardian: &Pk, set: u32, watchdog: &Pk) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::RevokeWatchdog {
            guardian: *guardian,
            config: config_pda(),
            trust_set: set_pda(set),
            watchdog: watchdog_pda(watchdog),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::RevokeWatchdog {},
    )
}

fn heartbeat(key: &Pk) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::Heartbeat {
            watchdog_key: *key,
            watchdog: watchdog_pda(key),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::WatchdogHeartbeat {},
    )
}

/// Three committee keys in ascending byte order.
fn committee() -> Vec<Pk> {
    let mut c: Vec<Pk> = (0..3).map(|_| kp().pubkey()).collect();
    c.sort_by_key(|k| k.to_bytes());
    c
}

fn input(watchdog: &Pk) -> TrustSetInput {
    TrustSetInput {
        forwarder: kp().pubkey(),
        forwarder_state: kp().pubkey(),
        production: true,
        workflow_ids: [[7; 32], [0; 32]],
        workflow_owner: [9; 20],
        workflow_name: [0; 10],
        runner_attestor: kp().pubkey(),
        committee: committee(),
        threshold: 2,
        watchdog: *watchdog,
        venue: eros_venue::ID,
    }
}

/// The C.3 code a failed create logged (`BadTrustSet(<code>)`).
fn logged_code(logs: &[String]) -> Option<u8> {
    logs.iter().find_map(|l| {
        let i = l.find("BadTrustSet(")?;
        l[i + 12..].split(')').next()?.parse().ok()
    })
}

#[test]
fn trust_sets_are_created_activated_and_revoked_and_watchdogs_beat() {
    let mut env = Env::new();
    env.initialize();
    let gov = env.governance.insecure_clone();
    let guardian = env.guardian.insecure_clone();
    let stranger = kp();
    env.svm.airdrop(&stranger.pubkey(), 10_000_000_000).unwrap();
    let wd = kp();
    env.svm.airdrop(&wd.pubkey(), 10_000_000_000).unwrap();

    // The venue's bond currency must be the oracle's: before the venue exists, code 9.
    let good = input(&wd.pubkey());
    let i = create(&env, &gov.pubkey(), 1, &good);
    let logs = env.fails("create (no venue config)", &[i], &[&gov], "BadTrustSet");
    assert_eq!(logged_code(&logs), Some(9));
    let usdc = env.usdc;
    env.init_venue(&usdc, &kp().pubkey(), 0);

    // Each C.3 rule, in order, with one field broken.
    let none = Pk::default();
    let mut cases: Vec<(u8, TrustSetInput)> = Vec::new();
    let with = |f: &dyn Fn(&mut TrustSetInput)| {
        let mut t = good.clone();
        f(&mut t);
        t
    };
    cases.push((1, with(&|t| t.forwarder = none)));
    cases.push((2, with(&|t| t.workflow_ids[0] = [0; 32])));
    cases.push((3, with(&|t| t.workflow_owner = [0; 20])));
    cases.push((4, with(&|t| t.runner_attestor = none)));
    cases.push((5, with(&|t| t.committee.clear())));
    cases.push((5, with(&|t| t.committee[0] = none)));
    cases.push((5, with(&|t| t.committee.swap(0, 1))));
    cases.push((5, with(&|t| t.committee[2] = t.committee[1])));
    let mut many: Vec<Pk> = (0..MAX_COMMITTEE + 1).map(|_| kp().pubkey()).collect();
    many.sort_by_key(|k| k.to_bytes());
    let table_ixs = [
        create(&env, &gov.pubkey(), 1, &good),
        create(&env, &gov.pubkey(), 2, &good),
    ];
    let table = lookup::create_table(&mut env, &table_ixs);
    for (size, threshold, code) in [(17, 6, 5), (16, 7, 6)] {
        let t = with(&|t| {
            t.committee = many[..size].to_vec();
            t.threshold = threshold;
        });
        let i = create(&env, &gov.pubkey(), 1, &t);
        let tx = lookup::signed(&env, &[i], &[&gov], Some(&table));
        let err = lookup::send(&mut env, tx).unwrap_err();
        assert_eq!(err_name(&err), "BadTrustSet");
        assert_eq!(logged_code(&err.meta.logs), Some(code));
    }
    cases.push((6, with(&|t| t.threshold = 0)));
    cases.push((6, with(&|t| t.threshold = 4)));
    cases.push((7, with(&|t| t.watchdog = none)));
    cases.push((8, with(&|t| t.venue = none)));
    cases.push((9, with(&|t| t.venue = kp().pubkey())));
    for (want, t) in &cases {
        let i = create(&env, &gov.pubkey(), 1, t);
        let logs = env.fails("create (broken rule)", &[i], &[&gov], "BadTrustSet");
        assert_eq!(logged_code(&logs), Some(*want), "{t:?}");
    }
    // A sim set needs no workflow id or owner (rules 2 and 3 are production-only).
    let sim = with(&|t| {
        t.committee = many[..16].to_vec();
        t.threshold = 6;
        t.production = false;
        t.workflow_ids = [[0; 32]; 2];
        t.workflow_owner = [0; 20];
    });
    // Governance only.
    let i = create(&env, &stranger.pubkey(), 1, &good);
    env.fails("create (stranger)", &[i], &[&stranger], "Unauthorized");
    let c: OracleConfig = env.anchor(&config_pda());
    assert_eq!(
        (c.trust_set_count, c.active_trust_set_id),
        (0, 0),
        "refusals write nothing"
    );

    // Set 1 (production) and set 2 (sim), both naming the same watchdog.
    let t0 = env.now() as u64;
    let i = create(&env, &gov.pubkey(), 1, &good);
    env.ok("create_trust_set 1", &[i], &[&gov]);
    let i = create(&env, &gov.pubkey(), 2, &sim);
    let tx = lookup::signed(&env, &[i], &[&gov], Some(&table));
    lookup::send(&mut env, tx).expect("a 16-member, 6-signature trust set fits");
    assert_eq!(env.anchor::<TrustSet>(&set_pda(2)).cfg, sim);
    let s1: TrustSet = env.anchor(&set_pda(1));
    assert_eq!((s1.id, &s1.cfg, s1.created_at), (1, &good, t0));
    assert_eq!(
        (
            s1.workflow_id_revoked,
            s1.attestor_revoked,
            s1.watchdog_revoked,
            s1.member_revoked
        ),
        ([false; 2], false, false, 0)
    );
    let c: OracleConfig = env.anchor(&config_pda());
    assert_eq!(
        (c.trust_set_count, c.active_trust_set_id),
        (2, 0),
        "inactive until activated"
    );
    let w: Watchdog = env.anchor(&watchdog_pda(&wd.pubkey()));
    assert_eq!((w.key, w.sets, w.last_heartbeat), (wd.pubkey(), 2, 0));

    // Activation: governance only, an existing set only.
    let i = activate(&stranger.pubkey(), 1);
    env.fails("activate (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = activate(&gov.pubkey(), 3);
    assert!(env.send(&[i], &[&gov]).is_err(), "set 3 does not exist");
    let i = activate(&gov.pubkey(), 1);
    env.ok("activate_trust_set 1", &[i], &[&gov]);
    let c: OracleConfig = env.anchor(&config_pda());
    assert_eq!(c.active_trust_set_id, 1);

    // Heartbeats: the watchdog only.
    env.set_time(T0 + 100);
    let i = heartbeat(&stranger.pubkey());
    assert!(
        env.send(&[i], &[&stranger]).is_err(),
        "a stranger has no watchdog record"
    );
    let i = heartbeat(&wd.pubkey());
    env.ok("watchdog_heartbeat", &[i], &[&wd]);
    let w: Watchdog = env.anchor(&watchdog_pda(&wd.pubkey()));
    assert_eq!(w.last_heartbeat, (T0 + 100) as u64);

    // Revocations: the guardian only (not even governance).
    let i = revoke(&gov.pubkey(), 1, ixn::RevokeAttestor {});
    env.fails("revoke (governance)", &[i], &[&gov], "Unauthorized");
    let i = revoke(
        &guardian.pubkey(),
        1,
        ixn::RevokeWorkflowId {
            workflow_id: [0; 32],
        },
    );
    let logs = env.fails("revoke workflow 0", &[i], &[&guardian], "BadTrustSet");
    assert_eq!(logged_code(&logs), Some(2));
    let i = revoke(
        &guardian.pubkey(),
        1,
        ixn::RevokeWorkflowId {
            workflow_id: [8; 32],
        },
    );
    let logs = env.fails("revoke unknown workflow", &[i], &[&guardian], "BadTrustSet");
    assert_eq!(logged_code(&logs), Some(2));
    let i = revoke(
        &guardian.pubkey(),
        1,
        ixn::RevokeWorkflowId {
            workflow_id: [7; 32],
        },
    );
    env.ok("revoke_workflow_id", &[i], &[&guardian]);
    let i = revoke(&guardian.pubkey(), 1, ixn::RevokeAttestor {});
    env.ok("revoke_attestor", &[i], &[&guardian]);
    let i = revoke(
        &guardian.pubkey(),
        1,
        ixn::RevokeCommitteeMember {
            member: stranger.pubkey(),
        },
    );
    env.fails(
        "revoke non-member",
        &[i],
        &[&guardian],
        "NotCommitteeMember",
    );
    let member = good.committee[2];
    let i = revoke(&guardian.pubkey(), 1, ixn::RevokeCommitteeMember { member });
    env.ok("revoke_committee_member", &[i], &[&guardian]);
    let s1: TrustSet = env.anchor(&set_pda(1));
    assert_eq!(
        (
            s1.workflow_id_revoked,
            s1.attestor_revoked,
            s1.member_revoked
        ),
        ([true, false], true, 0b100),
        "member 2 of 3 (index 2) is bit 2"
    );

    // The watchdog: once per set; the key beats while set 2 still names it.
    let i = revoke_watchdog(&guardian.pubkey(), 1, &wd.pubkey());
    env.ok("revoke_watchdog 1", &[i], &[&guardian]);
    let i = revoke_watchdog(&guardian.pubkey(), 1, &wd.pubkey());
    env.ok("revoke_watchdog 1 (again)", &[i], &[&guardian]);
    let w: Watchdog = env.anchor(&watchdog_pda(&wd.pubkey()));
    assert_eq!(w.sets, 1, "a repeated revocation does not count twice");
    env.set_time(T0 + 200);
    let i = heartbeat(&wd.pubkey());
    env.ok("heartbeat (set 2 still names it)", &[i], &[&wd]);
    let i = revoke_watchdog(&guardian.pubkey(), 2, &wd.pubkey());
    env.ok("revoke_watchdog 2", &[i], &[&guardian]);
    let i = heartbeat(&wd.pubkey());
    env.fails("heartbeat (no set names it)", &[i], &[&wd], "Unauthorized");
    let w: Watchdog = env.anchor(&watchdog_pda(&wd.pubkey()));
    assert_eq!((w.sets, w.last_heartbeat), (0, (T0 + 200) as u64));

    // A revoked watchdog key named by a new set beats again.
    let again = input(&wd.pubkey());
    let i = create(&env, &gov.pubkey(), 3, &again);
    env.ok("create_trust_set 3", &[i], &[&gov]);
    let i = heartbeat(&wd.pubkey());
    env.ok("heartbeat (set 3)", &[i], &[&wd]);
}
