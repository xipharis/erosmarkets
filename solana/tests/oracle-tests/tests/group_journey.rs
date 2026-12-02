//! CP07 piece 2c: exclusive groups (D6, ORC-7) and permissionless proposals, on three markets of
//! one exclusive group (no feed, halted at T) under globals v2 (proposer reward 5 USDC).
//! - A's team YES is asserted and takes the group's YES lock.
//! - B is Open: a permissionless YES is `GroupYesTaken`; a permissionless NO is recorded and
//!   asserted with the proposer's own bond, and after liveness B is Final NO: the venue returns the
//!   proposer's bond, and the reward, with PROPOSER_REWARD empty, becomes an IOU that the proposer
//!   claims once the ledger is funded.
//! - A is Final YES (the lock is kept as the group's Final YES); C's YES then meets the Final YES
//!   and goes back to Review without using an attempt.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::{
    Group, Owed, Resolution, GROUP_SEED, LEDGER_PROPOSER_REWARD, OWED_SEED, RESOLUTION_SEED,
    TREASURY_SEED, TREASURY_TOKEN_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

const GROUP: [u8; 32] = [77; 32];
const REWARD: u64 = 5_000_000;

fn res(w: &World, l: &Live) -> Resolution {
    w.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]))
}

fn run(
    w: &mut World,
    signer: Option<&solana_keypair::Keypair>,
    i: solana_instruction::Instruction,
) -> Result<Vec<u8>, String> {
    w.env.next_slot();
    let signers: Vec<&solana_keypair::Keypair> = signer.into_iter().collect();
    w.env
        .send(&[i], &signers)
        .map(|m| m.return_data.data)
        .map_err(|e| err_name(&e))
}

#[test]
fn exclusive_groups_hold_one_yes_and_permissionless_proposals_earn_rewards() {
    let mut w = World::new();
    let gov = w.env.governance.insecure_clone();
    let mut g2 = testnet_globals();
    g2.proposer_reward_atoms = u128::from(REWARD);
    let i = w.env.ix_set_globals(&gov.pubkey(), 2, g2);
    w.env.ok("set_globals v2", &[i], &[&gov]);
    w.set_limits(3 * BOND);
    let gp = pda(&[GROUP_SEED, &GROUP]);
    // A rent-exempt empty system account still needs a rent top-up for Group's data.
    w.env
        .svm
        .airdrop(
            &gp,
            anchor_lang::prelude::Rent::default().minimum_balance(0),
        )
        .unwrap();
    let tt = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    let (a, tau) = w.listed_no_feed(1, GROUP);
    let (b, _) = w.listed_no_feed(2, GROUP);
    let (c, _) = w.listed_no_feed(3, GROUP);
    w.env.set_time(tau as i64);
    for l in [&a, &b, &c] {
        w.halt(l);
    }

    // A: a team YES takes the lock.
    w.propose_l2_auto(&a, 1);
    let t0 = w.env.now() as u64;
    let i = writable(w.assert_ix(&a, gp), &gp);
    assert_eq!(run(&mut w, None, i), Ok(vec![1]));
    let g: Group = w.env.anchor(&gp);
    assert_eq!(g.yes_lock_holder, a.id);

    // B: Open, then permissionless proposals by P with P's own bond.
    let rb = res(&w, &b);
    let l2 = 600u64; // the listing's l2DeadlineSecs
    w.env.set_time((rb.l2_started_at + l2) as i64);
    assert_eq!(
        run(&mut w, None, World::progress(&b, ixn::OpenAfterDeadline {})),
        Ok(vec![1])
    );
    let p = kp();
    w.env.svm.airdrop(&p.pubkey(), 10_000_000_000).unwrap();
    w.env
        .svm
        .airdrop(&pda(&[OWED_SEED, p.pubkey().as_ref()]), 2_000_000)
        .unwrap();
    let usdc = w.env.usdc;
    let pt = w.env.token_account(&usdc, &p.pubkey(), 10_000_000);
    let uri = b"ipfs://bafy-permissionless".to_vec();
    let propose = |w: &World, outcome: u8| {
        writable(
            w.assert_step(
                &b,
                gp,
                p.pubkey(),
                pt,
                ixn::ProposePermissionless {
                    outcome,
                    evidence_uri: uri.clone(),
                    evidence_hash: [3; 32],
                },
            ),
            &gp,
        )
    };
    let i = propose(&w, 1);
    assert_eq!(run(&mut w, Some(&p), i), Err("GroupYesTaken".into()));
    let i = propose(&w, 2);
    run(&mut w, Some(&p), i).unwrap();
    let r = res(&w, &b);
    assert_eq!(
        (r.state, r.path, r.proposer, r.reward_atoms, r.attempts),
        (7, 4, p.pubkey(), REWARD, 1)
    );
    let tb = w.env.now() as u64;
    w.env.set_time((tb + 300) as i64); // the reviewed liveness
    let i = w.outcome_ix(&b, gp, pt, ixn::FinalizeMarket {});
    assert_eq!(
        run(&mut w, None, writable(i, &gp)),
        Ok(vec![1]),
        "B Final NO"
    );
    let ow: Owed = w.env.anchor(&pda(&[OWED_SEED, p.pubkey().as_ref()]));
    assert_eq!(ow.amount, REWARD, "PROPOSER_REWARD was empty: an IOU");
    let bal = |w: &World, t: &Pk| u64::from_le_bytes(w.env.data(t)[64..72].try_into().unwrap());
    assert_eq!(
        bal(&w, &pt),
        10_000_000,
        "the proposer's bond came back from the venue"
    );
    w.deposit(LEDGER_PROPOSER_REWARD, REWARD);
    let claim = ix(
        eros_oracle::accounts::ClaimOwed {
            proposer: p.pubkey(),
            owed: pda(&[OWED_SEED, p.pubkey().as_ref()]),
            treasury: pda(&[TREASURY_SEED]),
            treasury_token: tt,
            to: pt,
            token_program: anchor_spl::token::ID,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::ClaimOwed {},
    );
    run(&mut w, Some(&p), claim).unwrap();
    assert_eq!(bal(&w, &pt), 10_000_000 + REWARD);

    // A: Final YES keeps the lock as the group's Final YES.
    w.env.set_time((t0 + 300) as i64);
    let i = w.outcome_ix(&a, gp, tt, ixn::FinalizeMarket {});
    assert_eq!(
        run(&mut w, None, writable(i, &gp)),
        Ok(vec![1]),
        "A Final YES"
    );
    let g: Group = w.env.anchor(&gp);
    assert_eq!((g.yes_lock_holder, g.final_yes), (a.id, a.id));

    // C: a YES after the group's Final YES goes back to Review; no attempt is used.
    w.propose_l2_auto(&c, 1);
    let i = writable(w.assert_ix(&c, gp), &gp);
    assert_eq!(run(&mut w, None, i), Ok(vec![0]));
    let r = res(&w, &c);
    assert_eq!((r.state, r.proposed, r.attempts), (5, 0, 0), "Review");
}
