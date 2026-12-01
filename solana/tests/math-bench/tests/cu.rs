//! Compute units per eros-math workload, measured in LiteSVM 0.18.2 (Agave 4.3 runtime) against
//! the SBF build of `eros-math-bench`. Build it first:
//!     cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml
//! Prints a markdown table (copied into docs_port/CAPACITY.md) and fails if any workload errors
//! or exceeds the 1.4M CU transaction cap.

use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::path::PathBuf;

const TX_CAP: u64 = 1_400_000;

#[test]
fn every_kernel_workload_fits_and_reports_compute_units() {
    let so =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy/eros_math_bench.so");
    let bytes = std::fs::read(&so)
        .unwrap_or_else(|_| panic!("build the bench program first: missing {}", so.display()));
    let mut svm = LiteSVM::new();
    let program = Address::new_unique();
    svm.add_program(program, &bytes).expect("load program");
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000).unwrap();

    println!("| # | workload | CU |\n|---|---|---|");
    for &(id, name) in eros_math_bench::CASES {
        // Native run first: the same code must succeed off-chain.
        eros_math_bench::run_case(id)
            .unwrap_or_else(|c| panic!("case {id} errored natively ({c})"));
        let budget = solana_instruction::Instruction::new_with_bytes(
            Address::from_str_const("ComputeBudget111111111111111111111111111111"),
            &[&[2u8][..], &1_400_000u32.to_le_bytes()].concat(),
            vec![],
        );
        let ix = Instruction::new_with_bytes(program, &[id], vec![]);
        let msg = Message::new(&[budget, ix], Some(&payer.pubkey()));
        let tx = Transaction::new(&[&payer], msg, svm.latest_blockhash());
        let result = svm.send_transaction(tx);
        if eros_math_bench::OVER_BUDGET.contains(&id) {
            // Pinned finding (SD-03a): must run out of compute, not fail some other way.
            let e = result.expect_err("expected to exceed the transaction compute budget");
            assert!(
                e.meta.logs.iter().any(|l| l.contains("exceeded CUs meter")),
                "case {id}: {:?}",
                e.meta.logs
            );
            println!("| {id} | {name} | > {TX_CAP} (exceeds) |");
            svm.expire_blockhash();
            continue;
        }
        let meta = result.unwrap_or_else(|e| {
            panic!(
                "case {id} ({name}) failed on-chain: {:?}\nlogs: {:#?}",
                e.err, e.meta.logs
            )
        });
        let cu = meta.compute_units_consumed;
        println!("| {id} | {name} | {cu} |");
        assert!(
            cu < TX_CAP,
            "case {id} ({name}) uses {cu} CU, above the transaction cap"
        );
        svm.expire_blockhash();
    }
}
