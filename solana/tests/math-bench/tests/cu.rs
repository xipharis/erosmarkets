//! Compute units per eros-math workload, measured in LiteSVM 0.15.2 (Agave 4.1.2 runtime) against
//! the SBF build of `eros-math-bench`. Build it first:
//!     cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml
//! Prints a markdown table (copied into docs_port/CAPACITY.md) and fails if any workload errors
//! or violates its budget classification (case 12 fits; the 64-halving case still exceeds it).

use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::path::PathBuf;

const TX_CAP: u64 = 1_400_000;
const OVER_BUDGET: &[u8] = &[13];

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
        if OVER_BUDGET.contains(&id) {
            let err = result.expect_err("64 halvings must exceed the transaction cap");
            assert_eq!(err.meta.compute_units_consumed, TX_CAP, "{err:?}");
            assert!(
                err.meta
                    .logs
                    .iter()
                    .any(|line| line.contains("exceeded CUs meter")),
                "{err:?}"
            );
            println!("| {id} | {name} | >{TX_CAP} |");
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
