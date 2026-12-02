//! A confirmed failure on one market must leave its neighbours free to commit.
mod support;

use eros_keeper_client::{
    assert_many, finalize_many, halt_and_request, FinalizeStatus, Receipt, Step,
};
use eros_oracle::{
    instruction as ixn, Resolution, RESOLUTION_SEED, TREASURY_SEED, TREASURY_TOKEN_SEED,
};
use solana_instruction::Instruction;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use support::{world::World, *};

fn send(w: &mut World, step: Step, ix: Instruction) -> Result<Receipt, String> {
    let routed = step.instruction(ix.accounts);
    assert_eq!(routed.data, ix.data);
    w.env.next_slot();
    let budget = Instruction::new_with_bytes(
        solana_sdk_ids::compute_budget::id(),
        &[&[2u8][..], &CU_LIMIT.to_le_bytes()].concat(),
        vec![],
    );
    let msg = Message::new(&[budget, routed], Some(&w.env.payer.pubkey()));
    let tx = Transaction::new(&[&w.env.payer], msg, w.env.svm.latest_blockhash());
    let bytes = 1 + 64 * tx.signatures.len() + tx.message.serialize().len();
    assert!(bytes <= 1232);
    match w.env.svm.send_transaction(tx) {
        Ok(m) => {
            println!("{step:?}: {bytes} bytes, {} CU", m.compute_units_consumed);
            assert!(m.compute_units_consumed <= 1_260_000);
            Ok(Receipt::Returned {
                program: m.return_data.program_id,
                data: m.return_data.data,
            })
        }
        Err(e) => {
            println!(
                "{step:?} failure: {} ({bytes} bytes, {} CU)",
                err_name(&e),
                e.meta.compute_units_consumed
            );
            if step == Step::Finalize {
                assert_eq!(
                    err_name(&e),
                    "BadArgument",
                    "the winner must own its token account"
                );
                assert!(e
                    .meta
                    .logs
                    .iter()
                    .any(|s| s.starts_with(&format!("Program {} failed:", eros_venue::ID))));
            }
            if e.meta.logs.iter().any(|s| s.contains(" failed: ")) {
                Ok(Receipt::Reverted)
            } else {
                Err(format!("{:?}", e.err))
            }
        }
    }
}

#[test]
fn each_market_commits_independently_and_failed_request_preserves_halt() {
    let mut w = World::new();
    let (a, tau) = w.listed_no_feed(1, [0; 32]);
    w.env.set_time(i64::try_from(tau).unwrap());
    // The same two steps in a single validator transaction roll back the successful halt.
    w.env.fails(
        "atomic halt and request",
        &[
            World::halt_step(&a, 1, ixn::HaltScheduled {}),
            World::halt_step(&a, 1, ixn::RequestResolution {}),
        ],
        &[],
        "NoFeed",
    );
    let before: Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &a.id]));
    assert_eq!(before.state, 0);
    let ran = halt_and_request(a.id, |id, step| {
        assert_eq!(id, a.id);
        let ix = match step {
            Step::Halt => World::halt_step(&a, 1, ixn::HaltScheduled {}),
            Step::Request => World::halt_step(&a, 1, ixn::RequestResolution {}),
            _ => unreachable!(),
        };
        send(&mut w, step, ix)
    });
    assert_eq!(ran, (Ok(true), Ok(false)));
    w.propose_l2_auto(&a, 1);
    let b = w.proposed(2, 1);
    let none = solana_sdk_ids::system_program::id();
    w.set_limits(3 * support::world::BOND);
    let asserted = assert_many(&[a.id, b.id], |id, step| {
        let ix = w.assert_ix(if id == a.id { &a } else { &b }, none);
        send(&mut w, step, ix)
    });
    assert_eq!(asserted, [Ok(true), Ok(true)]);
    w.env.set_time(w.env.now() + 300);
    let treasury_token = pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]);
    // The first winner account is a real USDC token account owned by someone else.
    // Venue settlement rejects it. The second market still settles and returns its bond.
    let finalized = finalize_many(&[a.id, b.id], |id, step| {
        let (live, winner) = if id == a.id {
            (&a, w.funder_token)
        } else {
            (&b, treasury_token)
        };
        let ix = w.outcome_ix(live, none, winner, ixn::FinalizeMarket {});
        send(&mut w, step, ix)
    });
    assert_eq!(
        finalized,
        [
            Ok((FinalizeStatus::NotReady, true)),
            Ok((FinalizeStatus::Final, false))
        ]
    );
    let get = |market| w.env.anchor::<Resolution>(&pda(&[RESOLUTION_SEED, market]));
    assert_eq!((get(&a.id).state, get(&b.id).state), (7, 10));
}
