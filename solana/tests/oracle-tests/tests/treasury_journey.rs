//! CP07 piece 5 (governance and keeper parts): with one market listed (bond 222,400,000 atoms
//! committed), governance withdraws from the ASSERTION ledger only down to the commitments
//! (`BelowCommitments`) and from the others down to zero (`InsufficientLedger`); `skim` credits
//! USDC that no ledger accounts for to WATCHDOG_FLOAT, once; `set_limits` is governance's.
#![allow(clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    Treasury, LEDGER_ASSERTION, LEDGER_WATCHDOG_FLOAT, TREASURY_SEED, TREASURY_TOKEN_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

fn treasury(w: &World) -> Treasury {
    w.env.anchor(&pda(&[TREASURY_SEED]))
}

#[test]
fn ledgers_are_withdrawn_within_commitments_and_skim_credits_the_float() {
    let mut w = World::new();
    let now = w.env.now() as u64;
    let p = pack_for(&w, [1; 32], now);
    w.list_live(&p); // deposits BOND to ASSERTION and commits it
    w.deposit(LEDGER_ASSERTION, 1_000);
    w.deposit(LEDGER_WATCHDOG_FLOAT, 500);
    let gov = w.env.governance.insecure_clone();
    let usdc = w.env.usdc;
    let to = w.env.token_account(&usdc, &gov.pubkey(), 0);
    let withdraw = |ledger: u8, amount: u64, signer: &Pk| {
        ix(
            eros_oracle::accounts::Withdraw {
                governance: *signer,
                config: config_pda(),
                treasury: pda(&[TREASURY_SEED]),
                treasury_token: pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
                to,
                token_program: anchor_spl::token::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::Withdraw { ledger, amount },
        )
    };
    let stranger = kp();
    w.env
        .svm
        .airdrop(&stranger.pubkey(), 10_000_000_000)
        .unwrap();
    let i = withdraw(LEDGER_ASSERTION, 1, &stranger.pubkey());
    w.env
        .fails("withdraw (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = withdraw(LEDGER_ASSERTION, 1_001, &gov.pubkey());
    let logs = w.env.fails(
        "withdraw (into commitments)",
        &[i],
        &[&gov],
        "BelowCommitments",
    );
    assert!(logs.iter().any(|l| l.contains(&format!(
        "BelowCommitments({}, {})",
        BOND + 1_001,
        BOND + 1_000
    ))));
    let i = withdraw(LEDGER_ASSERTION, 1_000, &gov.pubkey());
    w.env.ok("withdraw (the free part)", &[i], &[&gov]);
    let i = withdraw(LEDGER_WATCHDOG_FLOAT, 501, &gov.pubkey());
    w.env.fails(
        "withdraw (more than held)",
        &[i],
        &[&gov],
        "InsufficientLedger",
    );
    let i = withdraw(LEDGER_WATCHDOG_FLOAT, 500, &gov.pubkey());
    w.env.ok("withdraw (all of it)", &[i], &[&gov]);
    let t = treasury(&w);
    assert_eq!(t.ledgers, [BOND, 0, 0]);

    // USDC sent straight to the treasury token account is credited to WATCHDOG_FLOAT, once.
    let (f, ft) = (w.funder.insecure_clone(), w.funder_token);
    let i = anchor_spl::token::spl_token::instruction::transfer(
        &anchor_spl::token::ID,
        &ft,
        &pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
        &f.pubkey(),
        &[],
        777,
    )
    .unwrap();
    w.env.ok("plain transfer", &[i], &[&f]);
    let skim = ix(
        eros_oracle::accounts::Skim {
            treasury: pda(&[TREASURY_SEED]),
            treasury_token: pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::Skim {},
    );
    let m = w.env.ok("skim", std::slice::from_ref(&skim), &[]);
    assert_eq!(m.return_data.data, 777u64.to_le_bytes());
    w.env.next_slot();
    let m = w.env.ok("skim (again)", &[skim], &[]);
    assert_eq!(m.return_data.data, 0u64.to_le_bytes());
    assert_eq!(treasury(&w).ledgers, [BOND, 777, 0]);

    // Limits: governance only.
    let limits = |signer: &Pk| {
        ix(
            eros_oracle::accounts::SetLimits {
                governance: *signer,
                config: config_pda(),
                treasury: pda(&[TREASURY_SEED]),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetLimits {
                max_per_market: 3 * BOND,
                max_open_disputes: 20,
            },
        )
    };
    w.env.fails(
        "set_limits (stranger)",
        &[limits(&stranger.pubkey())],
        &[&stranger],
        "Unauthorized",
    );
    w.env.ok("set_limits", &[limits(&gov.pubkey())], &[&gov]);
    let t = treasury(&w);
    assert_eq!((t.max_per_market, t.max_open_disputes), (3 * BOND, 20));
}
