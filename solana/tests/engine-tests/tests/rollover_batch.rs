//! `RolloverBatcher.rollover` as `roll_pages`: one permissionless call begins the rollover (when
//! the caller expects `work = 0`), runs up to `max_pages` pages of 32 accounts and finishes when
//! the sweep completes. The batcher's guards are kept: bounds (`InvalidBounds`), the caller's
//! snapshot of (epoch, work, cursor) (`StaleSnapshot`), and the progress checks. The market ends
//! in exactly the state the single-step path (`begin_rollover`, `roll_page` ×n,
//! `finish_rollover`) leaves on an identical deployment.
mod support;

use eros_engine::instruction as ixn;
use eros_engine::RolloverAdvanced;
use solana_instruction::Instruction;
use solana_signer::Signer;
use support::*;

/// A live market with 70 traders (three pages), two of them holding a position, at its first
/// epoch end. Deterministic: two calls build identical deployments.
fn at_epoch_end() -> (Env, MarketKeys) {
    let mut env = Env::new();
    env.init_global();
    let (k, ws) = env.live_market(1, 64, 70, 100);
    let id = env.rest_order(&ws[0], &k, place(2, false, 510, 100));
    assert_ne!(id, 0);
    let i = env.ix_place(&ws[1].pubkey(), &k, place(1, true, 510, 40));
    env.ok("place_order (take)", &[i], &[&ws[1]]);
    let end = env.engine(&k.market).acct.epoch.end as i64;
    env.set_time(end);
    (env, k)
}

fn keep(env: &Env, k: &MarketKeys, epoch: u64, work: u8, cursor: u64, pages: u8) -> Instruction {
    env.ix_keep(
        k,
        ixn::RollPages {
            expected_epoch: epoch,
            expected_work: work,
            expected_cursor: cursor,
            max_pages: pages,
        },
    )
}

#[test]
fn roll_pages_keeps_the_batcher_guards_and_matches_the_single_steps() {
    let (mut env, k) = at_epoch_end();
    let a = env.engine(&k.market).acct;
    let epoch = a.epoch.id;
    assert_eq!((a.work, a.cursor), (0, 0));
    let accounts = env.engine(&k.market).acct.participant_count;
    assert_eq!(accounts, 70);

    // Bounds: 1..=32 pages, expected work 0 or 1.
    for (w, p) in [(0, 0), (0, 33), (2, 1)] {
        let i = keep(&env, &k, epoch, w, 0, p);
        env.fails("roll_pages", &[i], &[], "InvalidBounds");
    }
    // A stale snapshot of epoch, work or cursor.
    for (e, w, c) in [(epoch + 1, 0, 0), (epoch, 1, 0), (epoch, 0, 1)] {
        let i = keep(&env, &k, e, w, c, 1);
        env.fails("roll_pages", &[i], &[], "StaleSnapshot");
    }

    // Begin and one page.
    let i = keep(&env, &k, epoch, 0, 0, 1);
    let m = env.ok("roll_pages", &[i], &[]);
    assert_eq!(returned(&m), [1, 0]);
    let ev = program_events::<RolloverAdvanced>(&m);
    assert_eq!(ev.len(), 1);
    let sweep = env.engine(&k.market).acct.sweep_count;
    assert_eq!(sweep, 70, "every registered account is swept");
    assert_eq!(
        (
            ev[0].engine,
            ev[0].epoch,
            ev[0].cursor,
            ev[0].count,
            ev[0].pages,
            ev[0].completed
        ),
        (k.market, epoch, 32, sweep, 1, false)
    );
    let a = env.engine(&k.market).acct;
    assert_eq!((a.work, a.cursor, a.epoch.id), (1, 32, epoch));
    // The same expectation again is stale now.
    env.next_slot();
    let i = keep(&env, &k, epoch, 0, 0, 1);
    env.fails("roll_pages", &[i], &[], "StaleSnapshot");

    // The rest and the finish in one call: two pages, completed, the next epoch open.
    let i = keep(&env, &k, epoch, 1, 32, 32);
    let m = env.ok("roll_pages", &[i], &[]);
    assert_eq!(returned(&m), [2, 1]);
    let ev = &program_events::<RolloverAdvanced>(&m)[0];
    assert_eq!(
        (ev.cursor, ev.count, ev.pages, ev.completed),
        (70, 70, 2, true)
    );
    let a = env.engine(&k.market).acct;
    assert_eq!((a.work, a.cursor, a.epoch.id), (0, 70, epoch + 1));

    // The single-step path on an identical deployment ends in the same state, byte for byte.
    let (mut twin, tk) = at_epoch_end();
    twin.roll(&tk);
    assert_eq!(env.data(&k.market), twin.data(&tk.market), "market state");
    assert_eq!(
        env.data(&k.traders.pubkey()),
        twin.data(&tk.traders.pubkey()),
        "trader rows"
    );
    // And the next rollover is refused until its epoch ends (the engine's own guard).
    let a = env.engine(&k.market).acct;
    let i = keep(&env, &k, a.epoch.id, 0, a.cursor, 1);
    env.fails("roll_pages", &[i], &[], "BadState");
}
