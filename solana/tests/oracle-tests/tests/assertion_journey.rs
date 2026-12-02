//! CP07 piece 2c: assertions and outcomes on listed, halted markets with live engine markets.
//! - True: a recorded L2_AUTO proposal cannot be asserted until governance sets the per-market
//!   cap; then the treasury funds the bond (max(2 USDC minimum bond, 1 USDC venue minimum, 0 at
//!   zero OI) = 2,000,000 atoms) and the venue holds it with the reviewed liveness (the watchdog
//!   never beat); after liveness `finalize_market` settles the venue (the bond back to the
//!   treasury), finalizes YES, settles the engine and releases the listing commitment.
//! - Void: a halted market with no assertion reaches Final INVALID at its void deadline.
//!
//! The rejected-assertion journey lives in cre_journey.rs and continues through committee review.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    Commitment, Resolution, Treasury, COMMITMENT_SEED, RESOLUTION_SEED, TREASURY_SEED,
    TREASURY_TOKEN_SEED,
};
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
    let t0 = w.env.now() as u64;
    assert_eq!(run(&mut w, "assert", |w| w.assert_ix(&l, none)), Ok(1));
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
    w.env.set_time((t0 + 300) as i64); // the reviewed liveness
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
}

#[test]
fn a_halted_market_without_an_outcome_is_voided_at_its_deadline() {
    let mut w = World::new();
    let l = w.proposed(1, 1);
    let none = solana_sdk_ids::system_program::id();
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    let r = res(&w, &l);
    w.env.set_time((r.void_deadline - 1) as i64);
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
}
