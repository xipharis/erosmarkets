//! Governance rotates simulation credentials and permanently locks against an active production set.
mod support;

use eros_oracle::{accounts, instruction as ixn, state::*, SimRelayer, SIM_RELAYER_SEED};
use solana_instruction::Instruction;
use solana_signer::Signer;
use support::*;

fn set(id: u32) -> Pk {
    pda(&[TRUST_SET_SEED, &id.to_le_bytes()])
}

fn lock(gov: Pk, active: Option<Pk>) -> Instruction {
    ix(
        accounts::LockProduction {
            governance: gov,
            config: config_pda(),
            trust_set: active,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::LockProduction {},
    )
}

fn forwarder(gov: Pk, program: Pk, state: Pk) -> Instruction {
    ix(
        accounts::Governed {
            governance: gov,
            config: config_pda(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SetSimForwarder {
            forwarder: program,
            forwarder_state: state,
        },
    )
}

fn relayer(gov: Pk, key: Pk, allowed: bool) -> Instruction {
    ix(
        accounts::SetSimRelayer {
            governance: gov,
            config: config_pda(),
            sim_relayer: pda(&[SIM_RELAYER_SEED, key.as_ref()]),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SetSimRelayer {
            relayer: key,
            allowed,
        },
    )
}

#[test]
fn lock_requires_current_live_production_workflow_and_permanently_seals_sim_settings() {
    let mut env = Env::new();
    env.initialize();
    let gov = env.governance.insecure_clone();
    let guardian = env.guardian.insecure_clone();
    let g = gov.pubkey();
    let key = kp().pubkey();
    let record = pda(&[SIM_RELAYER_SEED, key.as_ref()]);
    let mock = kp().pubkey();
    let state = kp().pubkey();
    env.fails(
        "no active set",
        &[lock(g, None)],
        &[&gov],
        "ProductionSetRequired",
    );
    env.fails(
        "guardian cannot enable mock",
        &[forwarder(guardian.pubkey(), mock, state)],
        &[&guardian],
        "Unauthorized",
    );
    env.fails(
        "guardian cannot allow relayer",
        &[relayer(guardian.pubkey(), key, true)],
        &[&guardian],
        "Unauthorized",
    );
    env.ok("set mock", &[forwarder(g, mock, state)], &[&gov]);
    let cfg: OracleConfig = env.anchor(&config_pda());
    assert!(cfg.sim_mode);
    assert_eq!((cfg.sim_forwarder, cfg.sim_forwarder_state), (mock, state));
    for allowed in [true, false, true] {
        env.ok("rotate relayer", &[relayer(g, key, allowed)], &[&gov]);
        assert_eq!(env.anchor::<SimRelayer>(&record).allowed, allowed);
    }
    let mint = env.usdc;
    env.init_venue(&mint, &kp().pubkey(), 0);
    let venue = Pk::find_program_address(&[eros_venue::VENUE_SEED], &eros_venue::ID).0;
    let wd = kp().pubkey();
    for (set_id, production) in [(1, false), (2, true), (3, true)] {
        let t = TrustSetInput {
            forwarder: kp().pubkey(),
            forwarder_state: kp().pubkey(),
            production,
            workflow_ids: [[1; 32], [2; 32]],
            workflow_owner: [3; 20],
            runner_attestor: key,
            committee: vec![key],
            threshold: 1,
            watchdog: wd,
            venue: eros_venue::ID,
            ..Default::default()
        };
        env.ok(
            "create",
            &[ix(
                accounts::CreateTrustSet {
                    governance: g,
                    config: config_pda(),
                    trust_set: set(set_id),
                    watchdog: pda(&[WATCHDOG_SEED, wd.as_ref()]),
                    venue_config: venue,
                    system_program: solana_sdk_ids::system_program::id(),
                    event_authority: event_authority(),
                    program: id(),
                },
                ixn::CreateTrustSet { t },
            )],
            &[&gov],
        );
        if set_id == 2 {
            env.fails(
                "inactive production set cannot authorize lock",
                &[lock(g, Some(set(2)))],
                &[&gov],
                "ConstraintSeeds",
            );
        }
        env.ok(
            "activate",
            &[ix(
                accounts::ActivateTrustSet {
                    governance: g,
                    config: config_pda(),
                    trust_set: set(set_id),
                    event_authority: event_authority(),
                    program: id(),
                },
                ixn::ActivateTrustSet {},
            )],
            &[&gov],
        );
        if !production {
            env.fails(
                "sim set",
                &[lock(g, Some(set(set_id)))],
                &[&gov],
                "ProductionSetRequired",
            );
            continue;
        }
        for slot in 1..=if set_id == 2 { 2 } else { 1 } {
            env.ok(
                "revoke workflow",
                &[ix(
                    accounts::Revoke {
                        guardian: guardian.pubkey(),
                        config: config_pda(),
                        trust_set: set(set_id),
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::RevokeWorkflowId {
                        workflow_id: [slot; 32],
                    },
                )],
                &[&guardian],
            );
        }
        if set_id == 2 {
            env.fails(
                "all workflows revoked",
                &[lock(g, Some(set(set_id)))],
                &[&gov],
                "ProductionSetRequired",
            );
        }
    }
    env.fails(
        "guardian cannot lock",
        &[lock(guardian.pubkey(), Some(set(3)))],
        &[&guardian],
        "Unauthorized",
    );
    for _ in 0..2 {
        env.ok(
            "lock on live second workflow",
            &[lock(g, Some(set(3)))],
            &[&gov],
        );
    }
    let cfg: OracleConfig = env.anchor(&config_pda());
    assert!(!cfg.sim_mode);
    assert_eq!(
        (cfg.sim_forwarder, cfg.sim_forwarder_state),
        (Pk::default(), Pk::default())
    );
    env.fails(
        "forwarder sealed",
        &[forwarder(g, mock, state)],
        &[&gov],
        "SimModeOff",
    );
    env.fails(
        "relayers sealed",
        &[relayer(g, key, false)],
        &[&gov],
        "SimModeOff",
    );
    assert!(env.anchor::<SimRelayer>(&record).allowed);
}

#[test]
fn deployment_without_devnet_selector_starts_with_sim_sealed() {
    let mut env = Env::new();
    let mut args = env.oracle_args();
    args.cre_chain_selector = 1;
    let up = env.upgrade.insecure_clone();
    let init = env.ix_initialize(&up.pubkey(), args);
    env.ok("initialize with other selector", &[init], &[&up]);
    let gov = env.governance.insecure_clone();
    env.fails(
        "sealed from initialization",
        &[forwarder(gov.pubkey(), kp().pubkey(), kp().pubkey())],
        &[&gov],
        "SimModeOff",
    );
    assert!(!env.anchor::<OracleConfig>(&config_pda()).sim_mode);
}
