//! CP07 piece 2c: assertions and outcomes on listed, halted markets with live engine markets.
//! - True: a recorded L2_AUTO proposal cannot be asserted until governance sets the per-market
//!   cap; then the treasury funds the bond (max(2 USDC minimum bond, 1 USDC venue minimum, 0 at
//!   zero OI) = 2,000,000 atoms) and the venue holds it with the reviewed liveness (the watchdog
//!   never beat). A truthful dispute pays the treasury 1.5 bonds; finalization settles YES and
//!   releases the listing commitment, and skim credits the surplus to WATCHDOG_FLOAT.
//! - Void: deadline expiry or rejection of both YES and NO ends in Final INVALID.
//!
//! The CRE retry journey separately continues through committee review to a truthful outcome.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use anchor_lang::AccountSerialize;
use eros_oracle::instruction as ixn;
use eros_oracle::{
    Commitment, Resolution, Treasury, COMMITMENT_SEED, RESOLUTION_SEED, TREASURY_SEED,
    TREASURY_TOKEN_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

const TEAM_BOND: u64 = 2_000_000;

fn res(w: &World, l: &Live) -> Resolution {
    w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]))
}

fn treasury(w: &World) -> Treasury {
    w.env.anchor(&pda(&[TREASURY_SEED]))
}

fn run(
    w: &mut World,
    name: &str,
    f: impl FnOnce(&World) -> solana_instruction::Instruction,
) -> Result<u8, String> {
    let i = f(w);
    w.env.next_slot();
    match w.env.send(&[i], &[]) {
        Ok(m) => Ok(m.return_data.data.first().copied().unwrap_or(0)),
        Err(e) => Err(format!("{name}: {}", err_name(&e))),
    }
}

fn adjudicate(w: &mut World, l: &Live, payer: &solana_keypair::Keypair, token: Pk, truthful: bool) {
    use anchor_lang::{InstructionData, ToAccountMetas};
    let r = res(w, l);
    let assertion = venue_key(&[eros_venue::ASSERTION_SEED, &r.assertion_id]);
    let dispute = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: eros_venue::accounts::Dispute {
            payer: payer.pubkey(),
            payer_token: token,
            venue: venue_key(&[eros_venue::VENUE_SEED]),
            escrow: venue_key(&[eros_venue::ESCROW_SEED]),
            assertion,
            token_program: anchor_spl::token::ID,
            event_authority: venue_key(&[b"__event_authority"]),
            program: eros_venue::ID,
        }
        .to_account_metas(None),
        data: eros_venue::instruction::Dispute {
            disputer: payer.pubkey(),
        }
        .data(),
    };
    w.env.ok("dispute", &[dispute], &[payer]);
    let arbiter = w.arbiter.insecure_clone();
    let resolve = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: eros_venue::accounts::ArbiterResolve {
            arbiter: arbiter.pubkey(),
            venue: venue_key(&[eros_venue::VENUE_SEED]),
            assertion,
            event_authority: venue_key(&[b"__event_authority"]),
            program: eros_venue::ID,
        }
        .to_account_metas(None),
        data: eros_venue::instruction::ArbiterResolve { truthful }.data(),
    };
    w.env.ok("arbiter_resolve", &[resolve], &[&arbiter]);
}

#[test]
fn a_true_assertion_finalizes_the_market_and_returns_the_bond() {
    let mut w = World::new();
    let l = w.proposed(1, 1);
    let none = solana_sdk_ids::system_program::id();
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    assert_eq!(
        run(&mut w, "assert", |w| w.assert_ix(&l, none)),
        Err("assert: PerMarketCapExceeded".into())
    );
    w.set_limits(3 * BOND);
    // Explicit boundary fixtures for inherited defensive guards. Normal rejection of both
    // YES and NO finalizes INVALID before a fourth attempt can be proposed.
    let key = pda(&[RESOLUTION_SEED, &l.id]);
    let saved = w.env.svm.get_account(&key).unwrap();
    let mut capped = saved.clone();
    let mut record = res(&w, &l);
    record.attempts = 3;
    record
        .try_serialize(&mut capped.data.as_mut_slice())
        .unwrap();
    w.env.svm.set_account(key, capped).unwrap();
    let i = w.assert_ix(&l, none);
    w.env.fails("assert at A_MAX", &[i], &[], "MaxAttempts");
    w.env.svm.set_account(key, saved).unwrap();
    let key = pda(&[TREASURY_SEED]);
    let saved = w.env.svm.get_account(&key).unwrap();
    let mut short = saved.clone();
    let mut record = treasury(&w);
    record.ledgers[0] = TEAM_BOND - 1;
    record
        .try_serialize(&mut short.data.as_mut_slice())
        .unwrap();
    w.env.svm.set_account(key, short).unwrap();
    let i = w.assert_ix(&l, none);
    let logs = w
        .env
        .fails("assert with one atom short", &[i], &[], "TreasuryShort");
    assert!(logs
        .iter()
        .any(|l| l.contains("TreasuryShort(2000000, 1999999)")));
    w.env.svm.set_account(key, saved).unwrap();
    let pending = w.assert_ix(&l, none);
    // An unrelated payer can name the treasury as asserter, but cannot reserve its id.
    let stranger = kp();
    w.env
        .svm
        .airdrop(&stranger.pubkey(), 10_000_000_000)
        .unwrap();
    let mint = w.env.usdc;
    let token = w
        .env
        .token_account(&mint, &stranger.pubkey(), 2 * TEAM_BOND);
    let unrelated = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_venue::accounts::AssertOutcome {
                rent_payer: stranger.pubkey(),
                payer: stranger.pubkey(),
                payer_token: token,
                venue: venue_key(&[eros_venue::VENUE_SEED]),
                escrow: venue_key(&[eros_venue::ESCROW_SEED]),
                assertion: venue_key(&[
                    eros_venue::ASSERTION_SEED,
                    &keccak(&[&l.id, stranger.pubkey().as_ref(), &0u64.to_le_bytes()]),
                ]),
                token_program: anchor_spl::token::ID,
                system_program: none,
                event_authority: venue_key(&[b"__event_authority"]),
                program: eros_venue::ID,
            },
            None,
        ),
        data: anchor_lang::InstructionData::data(&eros_venue::instruction::AssertOutcome {
            market_id: l.id,
            nonce: 0,
            claim: b"unrelated claim".to_vec(),
            asserter: pda(&[TREASURY_SEED]),
            liveness: 300,
            bond: TEAM_BOND,
        }),
    };
    let venue = venue_key(&[eros_venue::VENUE_SEED]);
    for i in [&pending, &unrelated] {
        assert!(
            !i.accounts
                .iter()
                .find(|a| a.pubkey == venue)
                .unwrap()
                .is_writable
        );
    }
    w.env.ok("unrelated assertion", &[unrelated], &[&stranger]);
    assert_eq!(
        w.env.ok("pending assert", &[pending], &[]).return_data.data,
        [1]
    );
    let r = res(&w, &l);
    assert_eq!((r.attempts, r.bond, r.state), (1, TEAM_BOND, 7));
    let c: Commitment = w.env.anchor(&pda(&[COMMITMENT_SEED, &l.id]));
    assert_eq!(
        (c.outstanding, c.funded_total),
        ([TEAM_BOND, 0, 0], TEAM_BOND)
    );
    let t = treasury(&w);
    assert_eq!(
        (t.ledgers[0], t.total_outstanding),
        (BOND - TEAM_BOND, TEAM_BOND)
    );
    assert_eq!(
        run(&mut w, "assert again", |w| w.assert_ix(&l, none)),
        Ok(0),
        "already live"
    );

    assert_eq!(
        run(&mut w, "finalize", |w| w.outcome_ix(
            &l,
            none,
            tt,
            ixn::FinalizeMarket {}
        )),
        Ok(0),
        "liveness running"
    );
    adjudicate(&mut w, &l, &stranger, token, true);
    let balance = |w: &World| u64::from_le_bytes(w.env.data(&tt)[64..72].try_into().unwrap());
    let before = balance(&w);
    assert_eq!(
        run(&mut w, "finalize", |w| w.outcome_ix(
            &l,
            none,
            tt,
            ixn::FinalizeMarket {}
        )),
        Ok(1),
        "FINAL"
    );
    let r = res(&w, &l);
    assert_eq!((r.state, r.outcome, r.final_reason), (10, 1, 1));
    let t = treasury(&w);
    assert_eq!(
        (t.ledgers[0], t.total_outstanding, t.total_committed),
        (BOND, 0, 0),
        "returned and released"
    );
    let c: Commitment = w.env.anchor(&pda(&[COMMITMENT_SEED, &l.id]));
    assert_eq!((c.state, c.amount, c.outstanding), (2, 0, [0; 3]));
    assert_eq!(
        balance(&w) - before,
        3 * TEAM_BOND / 2,
        "the truthful asserter wins 1.5 bonds"
    );
    let skim = ix(
        eros_oracle::accounts::Skim {
            treasury: pda(&[TREASURY_SEED]),
            treasury_token: tt,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::Skim {},
    );
    assert_eq!(
        w.env
            .ok("skim truthful dispute surplus", &[skim], &[])
            .return_data
            .data,
        (TEAM_BOND / 2).to_le_bytes()
    );
    assert_eq!(treasury(&w).ledgers, [BOND, TEAM_BOND / 2, 0]);
}

#[test]
fn halted_markets_void_at_deadline_or_after_yes_and_no_rejection() {
    let mut w = World::new();
    let l = w.proposed(1, 1);
    let none = solana_sdk_ids::system_program::id();
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    let r = res(&w, &l);
    w.env.set_time((r.void_deadline - 1) as i64);
    let i = w.assert_ix(&l, none);
    w.env.fails(
        "assert expires after void deadline",
        &[i],
        &[],
        "ExpiryAfterVoidDeadline",
    );
    assert_eq!(
        run(&mut w, "void", |w| w.outcome_ix(
            &l,
            none,
            tt,
            ixn::VoidMarket {}
        )),
        Ok(0)
    );
    w.env.set_time(r.void_deadline as i64);
    assert_eq!(
        run(&mut w, "void", |w| w.outcome_ix(
            &l,
            none,
            tt,
            ixn::VoidMarket {}
        )),
        Ok(1)
    );
    let r = res(&w, &l);
    assert_eq!(
        (r.state, r.outcome, r.final_reason, r.voided),
        (10, 3, 3, true),
        "Final INVALID"
    );
    assert_eq!(treasury(&w).total_committed, 0, "released");
    assert_eq!(
        run(&mut w, "void", |w| w.outcome_ix(
            &l,
            none,
            tt,
            ixn::VoidMarket {}
        )),
        Ok(0),
        "once"
    );

    // A separate market reaches the other void reason by rejecting YES and then NO.
    let l = w.proposed(2, 1);
    w.set_limits(3 * BOND);
    let disputer = kp();
    w.env
        .svm
        .airdrop(&disputer.pubkey(), 10_000_000_000)
        .unwrap();
    let mint = w.env.usdc;
    let token = w
        .env
        .token_account(&mint, &disputer.pubkey(), 2 * TEAM_BOND);
    w.env
        .ok("assert before rejection", &[w.assert_ix(&l, none)], &[]);
    for outcome in [1, 2] {
        adjudicate(&mut w, &l, &disputer, token, false);
        assert_eq!(
            run(&mut w, "reject", |w| w.outcome_ix(
                &l,
                none,
                token,
                ixn::FinalizeMarket {}
            )),
            Ok(2)
        );
        if outcome == 1 {
            let r = res(&w, &l);
            assert_eq!((r.state, r.rejected_mask), (5, 2));
            w.env.set_time(r.retry_opens_at as i64);
            w.env.ok(
                "open after rejection",
                &[World::progress(&l, ixn::OpenAfterDeadline {})],
                &[],
            );
            let uri = b"ipfs://retry".to_vec();
            let propose = |w: &World, outcome| {
                w.assert_step(
                    &l,
                    none,
                    disputer.pubkey(),
                    token,
                    ixn::ProposePermissionless {
                        outcome,
                        evidence_uri: uri.clone(),
                        evidence_hash: [3; 32],
                    },
                )
            };
            let i = propose(&w, 1);
            w.env.fails(
                "repropose rejected YES",
                &[i],
                &[&disputer],
                "OutcomeNotAllowed",
            );
            let i = propose(&w, 2);
            w.env.ok("permissionless NO", &[i], &[&disputer]);
        }
    }
    let r = res(&w, &l);
    assert_eq!(
        (
            r.state,
            r.outcome,
            r.final_reason,
            r.voided,
            r.rejected_mask
        ),
        (10, 3, 2, true, 6)
    );
}
