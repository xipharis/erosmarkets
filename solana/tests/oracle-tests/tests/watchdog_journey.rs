//! CP07 piece 5 (watchdog disputes) with 2c's void: on a market whose team YES is live, only the
//! pinned watchdog can dispute it through the treasury, with WATCHDOG_FLOAT; the arbiter never
//! answers, so at the void deadline the market is Final INVALID and the live team bond is written
//! off as stuck; the dispute record then closes. When the arbiter answers false later, the
//! treasury's winnings (both bonds less the burned half) arrive as plain USDC and `skim` credits
//! them to WATCHDOG_FLOAT.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    Resolution, Treasury, DISPUTE_SEED, LEDGER_WATCHDOG_FLOAT, RESOLUTION_SEED, TREASURY_SEED,
    TREASURY_TOKEN_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

const TEAM_BOND: u64 = 2_000_000;

#[test]
fn a_watchdog_dispute_left_unanswered_ends_in_void_with_a_stuck_bond() {
    let mut w = World::new();
    let l = w.proposed(1, 1);
    w.set_limits(3 * BOND);
    let none = solana_sdk_ids::system_program::id();
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    let aid = w.next_assertion(&l.id);
    w.env.ok("assert", &[w.assert_ix(&l, none)], &[]);
    let close = ix(
        eros_oracle::accounts::CloseDispute {
            record: pda(&[DISPUTE_SEED, &aid]),
            payer: w.watchdog.pubkey(),
            resolution: pda(&[RESOLUTION_SEED, &l.id]),
            treasury: pda(&[TREASURY_SEED]),
            venue_assertion: venue_key(&[eros_venue::ASSERTION_SEED, &aid]),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::CloseDispute {},
    );
    let m = w.env.ok(
        "close_dispute (unrecorded)",
        std::slice::from_ref(&close),
        &[],
    );
    assert_eq!(m.return_data.data, [0]);
    w.deposit(LEDGER_WATCHDOG_FLOAT, TEAM_BOND);
    let dispute = |who: &Pk| {
        ix(
            eros_oracle::accounts::WatchdogDispute {
                watchdog: *who,
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                trust_set: pda(&[eros_oracle::state::TRUST_SET_SEED, &1u32.to_le_bytes()]),
                treasury: pda(&[TREASURY_SEED]),
                treasury_token: tt,
                record: pda(&[DISPUTE_SEED, &aid]),
                venue: World::venue_accounts(aid),
                token_program: anchor_spl::token::ID,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::DisputeViaVenue {},
        )
    };
    let stranger = kp();
    w.env
        .svm
        .airdrop(&stranger.pubkey(), 10_000_000_000)
        .unwrap();
    let i = dispute(&stranger.pubkey());
    w.env
        .fails("dispute (stranger)", &[i], &[&stranger], "Unauthorized");
    let wd = w.watchdog.insecure_clone();
    let gov = w.env.governance.insecure_clone();
    let limit = ix(
        eros_oracle::accounts::SetLimits {
            governance: gov.pubkey(),
            config: config_pda(),
            treasury: pda(&[TREASURY_SEED]),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SetLimits {
            max_per_market: 3 * BOND,
            max_open_disputes: 0,
        },
    );
    w.env.ok("disable new disputes", &[limit], &[&gov]);
    let i = dispute(&wd.pubkey());
    w.env
        .fails("dispute at open limit", &[i], &[&wd], "TooManyOpenDisputes");
    w.set_limits(3 * BOND);
    let i = dispute(&wd.pubkey());
    w.env.ok("dispute_via_venue", &[i], &[&wd]);
    let m = w.env.ok(
        "close_dispute (unanswered)",
        std::slice::from_ref(&close),
        &[],
    );
    assert_eq!(m.return_data.data, [0]);
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!(
        (t.ledgers[1], t.open_disputes, t.open_dispute_bonds),
        (0, 1, TEAM_BOND)
    );

    // Unanswered until the void deadline: Final INVALID, the team bond stuck.
    let r: Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
    w.env.set_time(r.void_deadline as i64);
    w.env.ok(
        "void_market",
        &[w.outcome_ix(&l, none, tt, ixn::VoidMarket {})],
        &[],
    );
    let r: Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
    assert_eq!((r.state, r.outcome, r.final_reason), (10, 3, 3));
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!(
        (t.total_outstanding, t.ledgers[0]),
        (0, BOND - TEAM_BOND),
        "written off, not credited"
    );

    let m = w.env.ok("close_dispute", std::slice::from_ref(&close), &[]);
    assert_eq!(m.return_data.data, [1]);
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!((t.open_disputes, t.open_dispute_bonds), (0, 0));
    let m = w.env.ok("close_dispute (again)", &[close], &[]);
    assert_eq!(m.return_data.data, [0]);
    let i = dispute(&wd.pubkey());
    w.env.fails(
        "dispute after assertion expired",
        &[i],
        &[&wd],
        "NoLiveAssertion",
    );

    // The arbiter answers false later: the treasury's winnings arrive as plain USDC; skim them.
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
    let usdc = w.env.usdc;
    let settle = |winner_token: Pk| solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_venue::accounts::Settle {
                venue: venue_key(&[eros_venue::VENUE_SEED]),
                escrow: venue_key(&[eros_venue::ESCROW_SEED]),
                bond_mint: usdc,
                assertion: venue_key(&[eros_venue::ASSERTION_SEED, &aid]),
                winner_token,
                token_program: anchor_spl::token::ID,
                event_authority: venue_key(&[b"__event_authority"]),
                program: eros_venue::ID,
            },
            None,
        ),
        data: anchor_lang::InstructionData::data(&eros_venue::instruction::TrySettle {}),
    };
    // Another token account the treasury owns would strand the winnings (SD-11a).
    let stray = w.env.token_account(&usdc, &pda(&[TREASURY_SEED]), 0);
    w.env
        .fails("try_settle (stray)", &[settle(stray)], &[], "BadArgument");
    w.env.ok("try_settle", &[settle(tt)], &[]);
    let skim = ix(
        eros_oracle::accounts::Skim {
            treasury: pda(&[TREASURY_SEED]),
            treasury_token: tt,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::Skim {},
    );
    let m = w.env.ok("skim", &[skim], &[]);
    assert_eq!(
        m.return_data.data,
        (2 * TEAM_BOND - TEAM_BOND / 2).to_le_bytes()
    );
}
