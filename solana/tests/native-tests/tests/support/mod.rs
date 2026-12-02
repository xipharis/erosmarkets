//! Reuse the CP07 real-program harness; add native custody and the exact devnet DEX binary.
// Each test binary uses the part of this shared harness needed for its workflow.
#![allow(dead_code)]
pub mod dex;
#[path = "../../../oracle-tests/tests/support/mod.rs"]
pub mod oracle;
pub mod perp;
pub mod substitution;
pub mod vault;

use sha2::{Digest, Sha256};
use solana_signer::Signer;
use std::path::PathBuf;

pub fn load_native_and_dex(env: &mut oracle::Env) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let native = std::fs::read(root.join("target/deploy/eros_native.so"))
        .expect("build eros_native before running CP08 tests");
    env.svm
        .add_program(eros_native::ID, &native)
        .expect("load native SBF");
    let pd = oracle::programdata_of(&eros_native::ID);
    let mut account = env.svm.get_account(&pd).expect("native programdata");
    account.data[12] = 1;
    account.data[13..45].copy_from_slice(env.upgrade.pubkey().as_ref());
    env.svm.set_account(pd, account).unwrap();
    let pins: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/openbook-pin.json")).unwrap();
    let dex = std::fs::read(root.join("tests/fixtures/openbook_v2.so"))
        .expect("run bash solana/scripts/fetch_dex.sh; mocks do not satisfy CP08");
    let digest = format!("{:x}", Sha256::digest(&dex));
    assert!(
        pins["executables"].as_object().unwrap().values().any(|p| {
            p["sha256"].as_str() == Some(digest.as_str())
                && p["bytes"].as_u64() == Some(u64::try_from(dex.len()).unwrap())
        }),
        "run fetch_dex.sh: unrecognized OpenBook executable"
    );
    env.svm
        .add_program(eros_dex::ID, &dex)
        .expect("load pinned OpenBook SBF");
}

pub fn native_pda(seeds: &[&[u8]]) -> oracle::Pk {
    oracle::Pk::find_program_address(seeds, &eros_native::ID).0
}

pub fn native_ix(
    accounts: impl anchor_lang::ToAccountMetas,
    data: impl anchor_lang::InstructionData,
) -> solana_instruction::Instruction {
    solana_instruction::Instruction {
        program_id: eros_native::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

pub fn init_native(env: &mut oracle::Env) {
    let upgrade = env.upgrade.insecure_clone();
    let i = native_ix(
        eros_native::accounts::InitializeNative {
            payer: env.payer.pubkey(),
            upgrade_authority: upgrade.pubkey(),
            program: eros_native::ID,
            program_data: oracle::programdata_of(&eros_native::ID),
            config: native_pda(&[eros_native::CONFIG_SEED]),
            oracle_program: eros_oracle::ID,
            collateral: env.usdc,
            system_program: solana_sdk_ids::system_program::id(),
        },
        eros_native::instruction::InitializeNative {
            governance: env.governance.pubkey(),
        },
    );
    env.ok("initialize_native", &[i], &[&upgrade]);
}
