//! CP11 lifecycle projection, CP07 disputed resolution: watchdog_journey's
//! `a_watchdog_dispute_left_unanswered_ends_in_void_with_a_stuck_bond` on the private Agave validator with the
//! indexer attached. The journey's two long clock warps (to T, then to the void deadline) discard older RPC
//! history, so before each warp the indexer catches up and after it continues on a new scanner segment.
//! Results are printed for solana/indexer/test/workflows.test.ts, which checks them against a projection worked
//! out independently from this script and the oracle's rules.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    DISPUTE_SEED, LEDGER_WATCHDOG_FLOAT, RESOLUTION_SEED, TREASURY_SEED, TREASURY_TOKEN_SEED,
};
use serde_json::{json, Value};
use solana_signer::Signer;
use std::{cell::RefCell, rc::Rc};
use support::world::*;
use support::*;

const TEAM_BOND: u64 = 2_000_000;

fn cp11(v: &mut validator::Validator, request: Value) -> Value {
    v.call(json!({"op":"cp11", "request": request}))["result"].clone()
}

#[test]
#[ignore = "requires the private Agave validator (EROS_NATIVE_VALIDATOR=1) and the CP11 indexer packages"]
fn cp11_validator_dispute() {
    use std::os::unix::fs::PermissionsExt;
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_some());
    let dir = std::env::temp_dir().join(format!("eros-cp11-dispute-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // CP10's journal refuses a directory others can read.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let state = dir.to_string_lossy().to_string();
    let chain = 1; // a private local cluster

    let mut w = World::new();
    // Before each long warp: catch up on this segment; after it: a new segment (older history is gone).
    let segment = Rc::new(RefCell::new(0u32));
    let (seg, st) = (segment.clone(), state.clone());
    w.env.warp_hook = Some(Box::new(move |v, before| {
        if before {
            let s = *seg.borrow();
            let r = cp11(
                v,
                json!({"mode":"index","stateDir":st,"chainId":chain,"segment":s}),
            );
            println!("CP11_SEGMENT:{s}:{r}");
        } else {
            *seg.borrow_mut() += 1;
        }
    }));

    // World::proposed(1, 1) with the validator's setup allowance (real time passes while listing is staged,
    // as in CP08/CP09): listed without a feed, halted at T (L2Pending), the panel's YES recorded (Proposed).
    let now = w.env.now() as u64;
    let mut p = pack_for(&w, [1; 32], now);
    p.listing.has_feed = false;
    p.text.feed = Default::default();
    p.listing.tau += 900;
    p.listing.window_end = p.listing.tau;
    let l = w.list_live(&p);
    w.env.set_time(p.listing.tau as i64);
    w.halt(&l);
    w.propose_l2_auto(&l, 1);

    // watchdog_journey, verbatim in its steps.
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
    w.env.fund(stranger.pubkey(), 10_000_000_000);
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

    // Unanswered until the void deadline: Final INVALID, the team bond stuck.
    let r: eros_oracle::Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
    w.env.set_time(r.void_deadline as i64);
    w.env.ok(
        "void_market",
        &[w.outcome_ix(&l, none, tt, ixn::VoidMarket {})],
        &[],
    );
    let r: eros_oracle::Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
    assert_eq!((r.state, r.outcome, r.final_reason), (10, 3, 3));
    let m = w.env.ok("close_dispute", std::slice::from_ref(&close), &[]);
    assert_eq!(m.return_data.data, [1]);
    let i = dispute(&wd.pubkey());
    w.env.fails(
        "dispute after assertion expired",
        &[i],
        &[&wd],
        "NoLiveAssertion",
    );

    // The arbiter answers false later; the venue settles to the treasury; skim credits it.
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
    let settle = solana_instruction::Instruction {
        program_id: eros_venue::ID,
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_venue::accounts::Settle {
                venue: venue_key(&[eros_venue::VENUE_SEED]),
                escrow: venue_key(&[eros_venue::ESCROW_SEED]),
                bond_mint: usdc,
                assertion: venue_key(&[eros_venue::ASSERTION_SEED, &aid]),
                winner_token: tt,
                token_program: anchor_spl::token::ID,
                event_authority: venue_key(&[b"__event_authority"]),
                program: eros_venue::ID,
            },
            None,
        ),
        data: anchor_lang::InstructionData::data(&eros_venue::instruction::TrySettle {}),
    };
    w.env.ok("try_settle", &[settle], &[]);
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

    // The end: catch up on the last segment and dump the database.
    w.env.warp_hook = None;
    let s = *segment.borrow();
    let v = w.env.validator.as_mut().unwrap();
    let r = cp11(
        v,
        json!({"mode":"index","stateDir":state,"chainId":chain,"segment":s}),
    );
    println!("CP11_SEGMENT:{s}:{r}");
    let q = cp11(v, json!({"mode":"query","stateDir":state,"chainId":chain}));
    let hex = |b: &[u8]| {
        format!(
            "0x{}",
            b.iter().map(|x| format!("{x:02x}")).collect::<String>()
        )
    };
    println!(
        "CP11_DISPUTE:{}",
        json!({
            "segment": s, "tables": q["tables"], "graphql": q["graphql"],
            "marketId": hex(&l.id), "assertionId": hex(&aid), "teamBond": TEAM_BOND, "bond": BOND,
            "treasury": pda(&[TREASURY_SEED]).to_string(), "treasuryToken": tt.to_string(),
            "watchdog": wd.pubkey().to_string(), "payer": w.env.payer.pubkey().to_string(),
            "funder": w.funder.pubkey().to_string(), "arbiter": arb.pubkey().to_string(),
        })
    );
}
