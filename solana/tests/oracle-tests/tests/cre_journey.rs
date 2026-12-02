//! The official CRE simulator forwarder delivers a bare Borsh ReportV1 via signed CPI.
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
mod support;
use eros_oracle::{
    accounts, instruction as ixn, MarketCore, OracleConfig, Resolution, TrustSet, MARKET_CORE_SEED,
    RESOLUTION_SEED, SIM_RELAYER_SEED, TREASURY_SEED, TREASURY_TOKEN_SEED, TRUST_SET_SEED,
    WATCHDOG_SEED,
};
use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta, Instruction};
use solana_signer::Signer;
use std::path::Path;
use support::{world::*, *};

fn disc(name: &str) -> Vec<u8> {
    Sha256::digest(format!("global:{name}"))[..8].to_vec()
}

fn load_forwarder(w: &mut World) -> (Pk, Pk) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy");
    let program = std::fs::read_to_string(dir.join("mock_forwarder.pubkey"))
        .expect("run solana/scripts/cre/build-forwarder.sh")
        .trim()
        .parse()
        .unwrap();
    w.env
        .svm
        .add_program(
            program,
            &std::fs::read(dir.join("mock_forwarder.so")).unwrap(),
        )
        .unwrap();
    (program, initialize_state(w, program))
}

fn initialize_state(w: &mut World, program: Pk) -> Pk {
    let state = kp();
    let i = Instruction {
        program_id: program,
        accounts: vec![
            AccountMeta::new(state.pubkey(), true),
            AccountMeta::new(w.env.payer.pubkey(), true),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
        ],
        data: disc("initialize"),
    };
    w.env.ok("forwarder initialize", &[i], &[&state]);
    state.pubkey()
}

fn set_key(n: u32) -> Pk {
    pda(&[TRUST_SET_SEED, &n.to_le_bytes()])
}

fn configure(w: &mut World, program: Pk, state: Pk, production: bool) {
    let gov = w.env.governance.insecure_clone();
    let mut t = w.env.anchor::<TrustSet>(&set_key(1)).cfg;
    t.production = production;
    t.forwarder = program;
    t.forwarder_state = state;
    t.workflow_ids = [[7; 32], [8; 32]];
    t.workflow_name = [4; 10];
    let common = accounts::Governed {
        governance: gov.pubkey(),
        config: config_pda(),
        event_authority: event_authority(),
        program: id(),
    };
    let relayer = w.env.payer.pubkey();
    let set = ix(
        accounts::CreateTrustSet {
            governance: gov.pubkey(),
            config: config_pda(),
            trust_set: set_key(2),
            watchdog: pda(&[WATCHDOG_SEED, t.watchdog.as_ref()]),
            venue_config: venue_pda(),
            system_program: solana_sdk_ids::system_program::ID,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::CreateTrustSet { t },
    );
    let activate = ix(
        accounts::ActivateTrustSet {
            governance: gov.pubkey(),
            config: config_pda(),
            trust_set: set_key(2),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::ActivateTrustSet {},
    );
    w.env.ok("pin receiver trust", &[set, activate], &[&gov]);
    if !production {
        let forwarder = ix(
            common,
            ixn::SetSimForwarder {
                forwarder: program,
                forwarder_state: state,
            },
        );
        let allow = ix(
            accounts::SetSimRelayer {
                governance: gov.pubkey(),
                config: config_pda(),
                sim_relayer: pda(&[SIM_RELAYER_SEED, relayer.as_ref()]),
                system_program: solana_sdk_ids::system_program::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetSimRelayer {
                relayer,
                allowed: true,
            },
        );
        w.env
            .ok("allow sim transmitter", &[forwarder, allow], &[&gov]);
    }
}

fn pending(w: &mut World, n: u8) -> Live {
    let p = pack_for(w, [n; 32], w.env.now() as u64);
    let l = w.list_live(&p);
    w.env.set_time(p.listing.tau as i64);
    w.halt(&l);
    w.env.set_time((p.listing.tau + 300) as i64);
    assert_eq!(
        w.step(
            "request",
            World::halt_step(&l, 1, ixn::RequestResolution {})
        ),
        1
    );
    l
}

fn report(w: &World, l: &Live, outcome: u8) -> Vec<u8> {
    let c = w.env.anchor::<MarketCore>(&pda(&[MARKET_CORE_SEED, &l.id]));
    let selector = w
        .env
        .anchor::<OracleConfig>(&config_pda())
        .cre_chain_selector;
    [
        &[1][..],
        &selector.to_le_bytes(),
        &l.id,
        &[outcome],
        &(w.env.now() as u64).to_le_bytes(),
        &[6; 32],
        &c.spec_hash,
    ]
    .concat()
}

fn deliver(
    w: &World,
    l: &Live,
    fw: (Pk, Pk),
    metadata: &[u8],
    report: &[u8],
    sim: bool,
) -> Instruction {
    let (program, state) = fw;
    let auth = Pk::find_program_address(&[b"forwarder", state.as_ref(), id().as_ref()], &program).0;
    let payer = w.env.payer.pubkey();
    let ro = |k| AccountMeta::new_readonly(k, false);
    let mut a = vec![
        ro(state),
        AccountMeta::new(payer, true),
        ro(auth),
        ro(id()),
        ro(solana_sdk_ids::system_program::ID),
        ro(config_pda()),
        ro(pda(&[MARKET_CORE_SEED, &l.id])),
        AccountMeta::new(pda(&[RESOLUTION_SEED, &l.id]), false),
        ro(set_key(2)),
        ro(solana_sdk_ids::sysvar::instructions::ID),
        ro(event_authority()),
        ro(id()),
    ];
    if sim {
        a.push(ro(pda(&[SIM_RELAYER_SEED, payer.as_ref()])))
    }
    let mut hash = Sha256::new();
    for k in [state, auth]
        .into_iter()
        .chain(a[5..].iter().map(|m| m.pubkey))
    {
        hash.update(k.as_ref());
    }
    let raw = [
        &[0; 46][..],
        metadata,
        &hash.finalize(),
        &(report.len() as u32).to_le_bytes(),
        report,
        &[0; 96],
    ]
    .concat();
    // CRE CLI v1.36.0 caps the raw report at 265 bytes; the unsigned-signature count
    // and report context sit outside that report. Keep the local fixture within the same cap.
    assert!(
        raw.len() <= 1 + 265 + 96,
        "CRE Solana report exceeds 265 bytes"
    );
    let data = [
        disc("report"),
        (raw.len() as u32).to_le_bytes().to_vec(),
        raw,
    ]
    .concat();
    Instruction {
        program_id: program,
        accounts: a,
        data,
    }
}

fn payouts_open(w: &mut World, l: &Live, outcome: u8) {
    use anchor_lang::{AnchorDeserialize, InstructionData, ToAccountMetas};
    use eros_engine::{accounts as ea, instruction as ei, state as es};
    let core = || ea::MarketCore {
        market: l.market,
        traders: l.traders,
        observations: l.observations,
        reserve: l.reserve,
    };
    let auth = engine_pda(&[b"__event_authority"]);
    let keep = || {
        ea::Keep {
            core: core(),
            event_authority: auth,
            program: eros_engine::ID,
        }
        .to_account_metas(None)
    };
    let global = engine_pda(&[es::GLOBAL_SEED]);
    let treasury = w.env.anchor::<es::Global>(&global).treasury;
    let payout = ea::PreparePayout {
        core: core(),
        global,
        collateral_vault: engine_pda(&[es::VAULT_SEED]),
        treasury_vault: engine_pda(&[es::VAULT_ACCOUNT_SEED, treasury.as_ref()]),
        event_authority: auth,
        program: eros_engine::ID,
    };
    for (accounts, data) in [
        (keep(), ei::PrepareSnapshotChunk { max_accounts: 32 }.data()),
        (
            payout.to_account_metas(None),
            ei::PreparePayoutChunk { max_accounts: 32 }.data(),
        ),
        // The empty trader table still has separate scan and allocation passes.
        (
            payout.to_account_metas(None),
            ei::PreparePayoutChunk { max_accounts: 32 }.data(),
        ),
        (keep(), ei::FinishPreparation {}.data()),
    ] {
        w.env.ok(
            "prepare engine payouts",
            &[Instruction {
                program_id: eros_engine::ID,
                accounts,
                data,
            }],
            &[],
        );
    }
    let m = w.env.ok(
        "read settlement",
        &[Instruction {
            program_id: eros_engine::ID,
            accounts: keep(),
            data: ei::ViewSettlementStatus {}.data(),
        }],
        &[],
    );
    let settlement =
        eros_engine::generated::SettlementView::try_from_slice(&m.return_data.data).unwrap();
    assert!(settlement.claims_enabled && settlement.oracle_finality_accepted);
    assert_eq!(settlement.final_outcome, if outcome == 1 { 2 } else { 1 });
}

#[test]
fn simulated_yes_and_no_finalize_via_the_engine() {
    let mut w = World::new();
    let fw = load_forwarder(&mut w);
    configure(&mut w, fw.0, fw.1, false);
    w.set_limits(3 * BOND);
    for outcome in [1, 2] {
        let l = pending(&mut w, outcome);
        let payload = report(&w, &l, outcome);
        let i = deliver(&w, &l, fw, &[0; 64], &payload, true);
        if outcome == 1 {
            // A transaction signer cannot substitute for the forwarder's signer PDA.
            let direct = ix(
                accounts::OnReport {
                    forwarder_state: fw.1,
                    forwarder_authority: w.env.payer.pubkey(),
                    config: config_pda(),
                    core: pda(&[MARKET_CORE_SEED, &l.id]),
                    resolution: pda(&[RESOLUTION_SEED, &l.id]),
                    trust_set: set_key(2),
                    instructions: solana_sdk_ids::sysvar::instructions::ID,
                    event_authority: event_authority(),
                    program: id(),
                },
                ixn::OnReport {
                    metadata: vec![0; 64],
                    report: payload.clone(),
                },
            );
            assert_eq!(
                err_name(&w.env.send(&[direct], &[]).unwrap_err()),
                "Unauthorized"
            );
            let other = kp();
            w.env.svm.airdrop(&other.pubkey(), 10_000_000).unwrap();
            let mut wrong_signer = i.clone();
            wrong_signer.accounts[1].pubkey = other.pubkey();
            assert_eq!(
                err_name(&w.env.send(&[wrong_signer], &[&other]).unwrap_err()),
                "Unauthorized"
            );
        }
        w.env.ok("sim report", std::slice::from_ref(&i), &[]);
        let r = w.env.anchor::<Resolution>(&pda(&[RESOLUTION_SEED, &l.id]));
        assert_eq!(
            (r.state, r.path, r.proposed, r.evidence_hash, r.value_hash),
            (7, 1, outcome, keccak(&[&payload]), [6; 32])
        );
        assert_eq!(err_name(&w.env.send(&[i], &[]).unwrap_err()), "WrongState");
        let none = solana_sdk_ids::system_program::ID;
        let assert = w.assert_ix(&l, none);
        assert_eq!(w.step("assert", assert), 1);
        w.env.set_time(w.env.now() + 300);
        let finish = w.outcome_ix(
            &l,
            none,
            pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
            ixn::FinalizeMarket {},
        );
        assert_eq!(w.step("finalize", finish), 1);
        let r = w.env.anchor::<Resolution>(&pda(&[RESOLUTION_SEED, &l.id]));
        assert_eq!((r.state, r.outcome), (10, outcome));
        payouts_open(&mut w, &l, outcome);
    }

    let pending_market = pending(&mut w, 4);
    let payload = report(&w, &pending_market, 1);
    let sim = deliver(&w, &pending_market, fw, &[0; 64], &payload, true);
    let gov = w.env.governance.insecure_clone();
    let activate = ix(
        accounts::ActivateTrustSet {
            governance: gov.pubkey(),
            config: config_pda(),
            trust_set: set_key(1),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::ActivateTrustSet {},
    );
    let lock = ix(
        accounts::LockProduction {
            governance: gov.pubkey(),
            config: config_pda(),
            trust_set: Some(set_key(1)),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::LockProduction {},
    );
    w.env.ok("production lockdown", &[activate, lock], &[&gov]);
    assert_eq!(
        err_name(&w.env.send(&[sim], &[]).unwrap_err()),
        "ProductionSetRequired"
    );
}

#[test]
fn disputed_cre_no_is_rejected_then_two_committee_members_finalize_yes() {
    use eros_oracle::{ReviewedProposal, Treasury, RESOLUTION_SIGNER_SEED, REVIEWED_PURPOSE};
    let mut w = World::new();
    let fw = load_forwarder(&mut w);
    configure(&mut w, fw.0, fw.1, false);
    let l = pending(&mut w, 6);
    let report = deliver(&w, &l, fw, &[0; 64], &report(&w, &l, 2), true);
    w.env.ok("CRE proposes NO", &[report], &[]);
    w.set_limits(3 * BOND);
    let none = solana_sdk_ids::system_program::ID;
    let aid = w.next_assertion(&l.id);
    assert_eq!(w.step("assert NO", w.assert_ix(&l, none)), 1);
    assert_eq!(w.step("sync before dispute", w.sync_ix(&l)), 0);
    // A disputer disputes on the venue directly.
    let d = kp();
    w.env.svm.airdrop(&d.pubkey(), 10_000_000_000).unwrap();
    let usdc = w.env.usdc;
    let dt = w.env.token_account(&usdc, &d.pubkey(), 10_000_000);
    let i = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_venue::accounts::Dispute {
                payer: d.pubkey(),
                payer_token: dt,
                venue: venue_key(&[eros_venue::VENUE_SEED]),
                escrow: venue_key(&[eros_venue::ESCROW_SEED]),
                assertion: venue_key(&[eros_venue::ASSERTION_SEED, &aid]),
                token_program: anchor_spl::token::ID,
                event_authority: venue_key(&[b"__event_authority"]),
                program: eros_venue::ID,
            },
            None,
        ),
        data: anchor_lang::InstructionData::data(&eros_venue::instruction::Dispute {
            disputer: d.pubkey(),
        }),
    };
    w.env.ok("dispute", &[i], &[&d]);

    assert_eq!(w.step("sync disputed", w.sync_ix(&l)), 1);
    let resolution = pda(&[RESOLUTION_SEED, &l.id]);
    assert_eq!(w.env.anchor::<Resolution>(&resolution).state, 8);
    assert_eq!(
        w.step(
            "unanswered dispute",
            w.outcome_ix(&l, none, dt, ixn::FinalizeMarket {})
        ),
        3
    );
    let arb = w.arbiter.insecure_clone();
    let i = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_venue::accounts::ArbiterResolve {
                arbiter: arb.pubkey(),
                venue: venue_key(&[eros_venue::VENUE_SEED]),
                assertion: venue_key(&[eros_venue::ASSERTION_SEED, &aid]),
                event_authority: venue_key(&[b"__event_authority"]),
                program: eros_venue::ID,
            },
            None,
        ),
        data: anchor_lang::InstructionData::data(&eros_venue::instruction::ArbiterResolve {
            truthful: false,
        }),
    };
    w.env.ok("arbiter_resolve", &[i], &[&arb]);

    let rejected_at = w.env.now() as u64;
    assert_eq!(
        w.step(
            "reject NO",
            w.outcome_ix(&l, none, dt, ixn::FinalizeMarket {})
        ),
        2
    );
    let r = w.env.anchor::<Resolution>(&resolution);
    let retry = rejected_at + u64::from(testnet_globals().retry_window_secs);
    assert_eq!(
        (
            r.state,
            r.rejected_mask,
            r.proposed,
            r.assertion_id,
            r.retry_opens_at
        ),
        (5, 1 << 2, 0, [0; 32], retry)
    );
    let tr = w.env.anchor::<Treasury>(&pda(&[TREASURY_SEED]));
    assert_eq!(
        (tr.ledgers[0], tr.total_outstanding),
        (BOND - 2_000_000, 0),
        "first team bond lost"
    );
    let open = || World::progress(&l, ixn::OpenAfterDeadline {});
    w.env.set_time((retry - 1) as i64);
    assert_eq!(w.step("retry window closed", open()), 0);
    w.env.set_time(retry as i64);
    assert_eq!(w.step("retry opens", open()), 1);
    let uri = b"ipfs://committee-review";
    let p = ReviewedProposal {
        market_id: l.id,
        outcome: 1,
        evidence_hash: [8; 32],
        evidence_uri_hash: keccak(&[uri]),
        note_hash: [9; 32],
        attempt: 1,
        rejected_mask: 1 << 2,
        early: false,
        trust_set_id: 2,
        deadline: retry + 600,
    };
    let msg = sd08_message(REVIEWED_PURPOSE, &p, &CLUSTER_TAG);
    let sigs = ed25519_ix(&msg, &[&w.committee[0], &w.committee[1]]);
    let submit = ix(
        accounts::Reviewed {
            config: config_pda(),
            core: pda(&[MARKET_CORE_SEED, &l.id]),
            resolution,
            trust_set: set_key(2),
            group: none,
            instructions: solana_sdk_ids::sysvar::instructions::ID,
            resolution_signer: pda(&[RESOLUTION_SIGNER_SEED]),
            engine: World::engine_accounts(&l),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SubmitReviewedProposal {
            p,
            evidence_uri: uri.to_vec(),
        },
    );
    w.env.ok("committee proposes YES", &[sigs, submit], &[]);
    let r = w.env.anchor::<Resolution>(&resolution);
    assert_eq!((r.state, r.proposed, r.path), (7, 1, 3));
    assert_eq!(w.step("assert reviewed YES", w.assert_ix(&l, none)), 1);
    w.env.set_time((retry + 300) as i64);
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    assert_eq!(
        w.step(
            "finalize reviewed YES",
            w.outcome_ix(&l, none, tt, ixn::FinalizeMarket {})
        ),
        1
    );
    let r = w.env.anchor::<Resolution>(&resolution);
    assert_eq!(
        (r.state, r.outcome, r.attempts, r.rejected_mask),
        (10, 1, 2, 1 << 2)
    );
    payouts_open(&mut w, &l, 1);
}

// Exercise receiver-side production authentication with the upstream simulator as transport.
// The mock verifies account bindings but supplies unsigned metadata.
#[test]
fn pinned_workflow_rotation_and_all_report_fields_gate_the_proposal() {
    let mut w = World::new();
    let fw = load_forwarder(&mut w);
    configure(&mut w, fw.0, fw.1, true);
    let l = pending(&mut w, 3);
    let payload = report(&w, &l, 2);
    let mut meta = [[7u8; 32].as_slice(), &[4; 10], &[9; 20], &[0, 1]].concat();
    // Re-route the original envelope to another executable using its own valid signer PDA.
    // The upstream account-hash check must reject the change before invoking the receiver.
    let mut redirected = deliver(&w, &l, fw, &meta, &payload, false);
    let other = eros_venue::ID;
    redirected.accounts[2].pubkey =
        Pk::find_program_address(&[b"forwarder", fw.1.as_ref(), other.as_ref()], &fw.0).0;
    redirected.accounts[3].pubkey = other;
    assert_eq!(
        err_name(&w.env.send(&[redirected], &[]).unwrap_err()),
        "InvalidAccountHash"
    );
    // Initializing another state under the same forwarder gives a valid signer PDA for
    // that state. Only the one pinned at the halt is trusted.
    let other_state = initialize_state(&mut w, fw.0);
    let wrong = deliver(&w, &l, (fw.0, other_state), &meta, &payload, false);
    assert_eq!(
        err_name(&w.env.send(&[wrong], &[]).unwrap_err()),
        "Unauthorized"
    );
    for offset in [0, 32, 42] {
        let mut wrong = meta.clone();
        wrong[offset] ^= 1;
        let i = deliver(&w, &l, fw, &wrong, &payload, false);
        let e = w.env.send(&[i], &[]).unwrap_err();
        assert_eq!(err_name(&e), "WrongWorkflow", "{:?}", e.meta.logs);
    }
    let mut another_market = payload.clone();
    another_market[9] ^= 1;
    let wrong = deliver(&w, &l, fw, &meta, &another_market, false);
    assert_eq!(
        err_name(&w.env.send(&[wrong], &[]).unwrap_err()),
        "BadArgument"
    );
    for (offset, code) in [(0, 1), (1, 2), (41, 4), (82, 5)] {
        let mut wrong = payload.clone();
        wrong[offset] ^= 0xff;
        let i = deliver(&w, &l, fw, &meta, &wrong, false);
        let e = w.env.send(&[i], &[]).unwrap_err();
        assert_eq!(logged(&e.meta.logs, "BadReport"), Some(code));
    }
    for time in [0, u64::MAX] {
        let mut wrong = payload.clone();
        wrong[42..50].copy_from_slice(&time.to_le_bytes());
        let i = deliver(&w, &l, fw, &meta, &wrong, false);
        let e = w.env.send(&[i], &[]).unwrap_err();
        assert_eq!(logged(&e.meta.logs, "BadReport"), Some(6));
    }
    let i = deliver(&w, &l, fw, &meta, &payload[..113], false);
    let e = w.env.send(&[i], &[]).unwrap_err();
    assert_eq!(logged(&e.meta.logs, "BadReport"), Some(1));
    let revoke = ix(
        accounts::Revoke {
            guardian: w.env.guardian.pubkey(),
            config: config_pda(),
            trust_set: set_key(2),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::RevokeWorkflowId {
            workflow_id: [7; 32],
        },
    );
    let guardian = w.env.guardian.insecure_clone();
    w.env.ok("revoke pending workflow", &[revoke], &[&guardian]);
    let i = deliver(&w, &l, fw, &meta, &payload, false);
    assert_eq!(
        err_name(&w.env.send(&[i], &[]).unwrap_err()),
        "WrongWorkflow"
    );
    meta[..32].fill(8);
    let i = deliver(&w, &l, fw, &meta, &payload, false);
    w.env.ok("unrevoked workflow", &[i], &[]);
}

/// Local-validator genesis fixture for scripts/cre/simulate.sh. List, halt and request via SBF
/// before exporting only the accounts the CLI delivery needs.
#[test]
#[ignore = "invoked by scripts/cre/simulate.sh with a disposable validator and transmitter"]
fn export_pending_local_validator_market() {
    use serde_json::json;
    use std::{
        env, fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/cre-validator");
    fs::create_dir_all(&dir).unwrap();
    let mut w = World::new();
    let (fw, initialized) = load_forwarder(&mut w);
    let state: Pk = env::var("CRE_LOCAL_FORWARDER_STATE")
        .unwrap()
        .parse()
        .unwrap();
    let state_account = w.env.svm.get_account(&initialized).unwrap();
    w.env.svm.set_account(state, state_account).unwrap();
    let key_path = env::var("CRE_SOLANA_PRIVATE_KEY").unwrap();
    let bytes: Vec<u8> = serde_json::from_slice(&fs::read(key_path).unwrap()).unwrap();
    w.env.payer = solana_keypair::Keypair::try_from(bytes.as_slice()).unwrap();
    w.env
        .svm
        .airdrop(&w.env.payer.pubkey(), 10_000_000_000)
        .unwrap();
    configure(&mut w, fw, state, false);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // The committed observation window must already be open on a wall-clock validator.
    w.env.set_time(wall as i64 - 87_000);
    let l = pending(&mut w, 5);
    let payload = report(&w, &l, 1);
    let i = deliver(&w, &l, (fw, state), &[0; 64], &payload, true);
    let metas = [&i.accounts[0], &i.accounts[2]]
        .into_iter()
        .chain(&i.accounts[5..]);
    let accounts: Vec<_> = metas
        .map(|a| json!({"key":a.pubkey.to_string(),"writable":a.is_writable}))
        .collect();
    let config = json!({"receiver":id().to_string(),"payload":payload,"accounts":accounts});
    fs::write(dir.join("config.json"), config.to_string()).unwrap();
    let resolution = pda(&[RESOLUTION_SEED, &l.id]);
    let mut genesis = Vec::new();
    for key in [
        state,
        w.env.payer.pubkey(),
        config_pda(),
        pda(&[MARKET_CORE_SEED, &l.id]),
        resolution,
        set_key(2),
        pda(&[SIM_RELAYER_SEED, w.env.payer.pubkey().as_ref()]),
    ] {
        let a = w.env.svm.get_account(&key).unwrap();
        genesis.push(json!({"pubkey":key.to_string(),"account":{"lamports":a.lamports,"owner":a.owner.to_string(),"data":a.data,"executable":a.executable,"rentEpoch":a.rent_epoch}}));
    }
    fs::write(dir.join("genesis.json"), json!(genesis).to_string()).unwrap();
    w.env.ok("reference local report", &[i], &[]);
    fs::write(
        dir.join("expected.bin"),
        w.env.svm.get_account(&resolution).unwrap().data,
    )
    .unwrap();
}
