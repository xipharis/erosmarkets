//! Shared CP07 official mock-forwarder setup; no assertions or test cases live here.
use super::{world::*, *};
use eros_oracle::{
    accounts, instruction as ixn, TrustSet, SIM_RELAYER_SEED, TRUST_SET_SEED, WATCHDOG_SEED,
};
use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta, Instruction};
use solana_signer::Signer;
use std::path::Path;

pub fn disc(name: &str) -> Vec<u8> {
    Sha256::digest(format!("global:{name}"))[..8].to_vec()
}

pub fn load_forwarder(w: &mut World) -> (Pk, Pk) {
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

pub fn initialize_state(w: &mut World, program: Pk) -> Pk {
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

pub fn set_key(n: u32) -> Pk {
    pda(&[TRUST_SET_SEED, &n.to_le_bytes()])
}

pub fn configure(w: &mut World, program: Pk, state: Pk, production: bool) {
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

pub fn pending(w: &mut World, n: u8) -> Live {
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
