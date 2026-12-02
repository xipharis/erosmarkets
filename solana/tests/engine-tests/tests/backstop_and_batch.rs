//! CP05: `backstop_fund` (`BackstopPool.fund`) and `roll_pages` (`RolloverBatcher.rollover`).
//!
//! Backstop: only the configured allocator funds; the atoms leave the allocator's token account
//! for the backstop's own token account and are earmarked to that market, separately per market.
//! They are not recognized collateral (the collateral vault's ledger and tokens don't change).
//!
//! Batch: one instruction begins a rollover, rolls pages and finishes it, guarded by the caller's
//! expected (epoch, work, cursor) exactly as the EVM helper: a stale expectation is refused, a
//! partial batch reports its progress and the next batch finishes it, and the market's state is
//! the same as after the single-step instructions.
mod support;

use eros_engine::state::*;
use solana_keypair::Keypair;
use solana_program_pack::Pack;
use solana_signer::Signer;
use support::*;

fn earmarked(env: &Env, k: &MarketKeys) -> u64 {
    let l: BackstopLedger = env.zc(&pda(&[BACKSTOP_SEED, k.market.as_ref()]));
    l.earmarked_atoms
}

#[test]
fn backstop_fund_earmarks_atoms_per_market_outside_custody() {
    let mut env = Env::new();
    env.init_global();
    let k1 = env.new_market(1, 64);
    let k2 = env.new_market(2, 64);
    // `Global.backstop_allocator` is the test governance key.
    let alloc = env.governance.insecure_clone();
    let mint = env.mint;
    let from = env.token_account(&mint, &alloc.pubkey(), 1_000 * USDC);
    let recognized = env.recognized_atoms();
    let vault = env.token_balance(&vault_token_pda());
    let custody = [
        env.engine(&k1.market).custody,
        env.engine(&k2.market).custody,
    ];

    let i = env.ix_backstop_fund(&alloc.pubkey(), &from, &k1, 300 * USDC);
    env.ok("backstop_fund", &[i], &[&alloc]);
    let i = env.ix_backstop_fund(&alloc.pubkey(), &from, &k1, 200 * USDC);
    env.ok("backstop_fund", &[i], &[&alloc]);
    let i = env.ix_backstop_fund(&alloc.pubkey(), &from, &k2, 50 * USDC);
    env.ok("backstop_fund", &[i], &[&alloc]);
    assert_eq!(earmarked(&env, &k1), 500 * USDC);
    assert_eq!(earmarked(&env, &k2), 50 * USDC);
    assert_eq!(env.token_balance(&from), 450 * USDC);
    let bt = pda(&[BACKSTOP_SEED, VAULT_TOKEN_SEED]);
    assert_eq!(
        env.token_balance(&bt),
        550 * USDC,
        "the backstop holds them"
    );
    assert_eq!(
        env.recognized_atoms(),
        recognized,
        "not recognized collateral"
    );
    assert_eq!(env.token_balance(&vault_token_pda()), vault);
    assert!(env.engine(&k1.market).custody == custody[0]);
    assert!(env.engine(&k2.market).custody == custody[1]);
    let pool = anchor_spl::token::spl_token::state::Account::unpack(&env.data(&bt)).unwrap();
    assert_eq!((pool.owner, pool.mint), (pda(&[BACKSTOP_SEED]), mint));

    // Only the allocator: anyone else is refused, even with their own tokens.
    let (stranger, s_t) = env.wallet(100);
    let i = env.ix_backstop_fund(&stranger.pubkey(), &s_t, &k1, USDC);
    env.fails(
        "backstop_fund (stranger)",
        &[i],
        &[&stranger],
        "Unauthorized",
    );
    // A token account of another mint is refused.
    let other = env.new_mint(DECIMALS);
    let f_t = env.token_account(&other, &alloc.pubkey(), USDC);
    let i = env.ix_backstop_fund(&alloc.pubkey(), &f_t, &k1, USDC);
    assert!(env
        .send("backstop_fund (foreign mint)", &[i], &[&alloc])
        .is_err());
    let i = env.ix_backstop_fund(&alloc.pubkey(), &from, &k1, 0);
    env.fails("backstop_fund (0)", &[i], &[&alloc], "BadArgument");
    let i = env.ix_backstop_fund(&alloc.pubkey(), &from, &k1, 450 * USDC + 1);
    assert!(env
        .send("backstop_fund (short balance)", &[i], &[&alloc])
        .is_err());
    assert_eq!(earmarked(&env, &k1), 500 * USDC, "nothing else changed");
}

/// (epoch id, work, cursor, sweep count) of a market.
fn progress(env: &Env, k: &MarketKeys) -> (u64, u8, u64, u64) {
    let e = env.engine(&k.market);
    (
        e.acct.epoch.id,
        e.acct.work() as u8,
        e.acct.cursor,
        e.acct.sweep_count,
    )
}

/// A market with `n` registered traders, two holding a position, at its first epoch end.
fn at_epoch_end(env: &mut Env, n: usize) -> (MarketKeys, Vec<Keypair>) {
    let (k, ws) = env.trading_market(n, 256);
    let i = env.ix_place(&ws[0].pubkey(), &k, place(2, false, 510, 100));
    env.ok("place_order (rest before rollover)", &[i], &[&ws[0]]);
    let i = env.ix_place(&ws[1].pubkey(), &k, place(1, true, 510, 40));
    env.ok("place_order (take before rollover)", &[i], &[&ws[1]]);
    assert_eq!(
        env.engine(&k.market).acct.oi_all_lots.get(),
        eros_math::U256::from(40u64)
    );
    let end = env.engine(&k.market).acct.epoch.end as i64;
    env.set_time(end);
    (k, ws)
}

#[test]
fn roll_pages_batches_a_rollover_under_stale_snapshot_guards() {
    let mut env = Env::new();
    let (k, _) = at_epoch_end(&mut env, 40);
    let (epoch, work, cursor, _) = progress(&env, &k);
    assert_eq!(work, 0, "ready");

    // Stale expectations and bad bounds are refused before any work.
    for (e, w, c, p, want) in [
        (epoch + 1, 0, cursor, 1, "StaleSnapshot"),
        (epoch, 1, cursor, 1, "StaleSnapshot"),
        (epoch, 0, cursor + 1, 1, "StaleSnapshot"),
        (epoch, 0, cursor, 0, "InvalidBounds"),
        (epoch, 0, cursor, MAX_ROLL_PAGES + 1, "InvalidBounds"),
        (epoch, 2, cursor, 1, "InvalidBounds"),
    ] {
        let i = Env::ix_roll_pages(&k, e, w, c, p);
        env.fails("roll_pages (refused)", &[i], &[], want);
    }
    assert_eq!(progress(&env, &k).1, 0, "nothing began");

    // One page: the rollover begins and 32 of the 40 participants are rolled.
    let i = Env::ix_roll_pages(&k, epoch, 0, cursor, 1);
    let m = env.ok("roll_pages (1 page)", &[i], &[]);
    assert_eq!(returned(&m), [1, 0], "1 page, not completed");
    assert_eq!(progress(&env, &k), (epoch, 1, 32, 40));
    // The next batch expects the sweep in progress, finishes it and opens the next epoch.
    let i = Env::ix_roll_pages(&k, epoch, 0, 32, MAX_ROLL_PAGES);
    env.fails("roll_pages (stale work)", &[i], &[], "StaleSnapshot");
    let i = Env::ix_roll_pages(&k, epoch, 1, 32, MAX_ROLL_PAGES);
    let m = env.ok("roll_pages (finish)", &[i], &[]);
    assert_eq!(returned(&m), [1, 1], "1 page, completed");
    assert_eq!(progress(&env, &k), (epoch + 1, 0, 40, 40));
    let ev = program_events::<eros_engine::RolloverAdvanced>(&m);
    assert_eq!(ev.len(), 1);
    assert_eq!(
        (
            ev[0].engine,
            ev[0].epoch,
            ev[0].cursor,
            ev[0].count,
            ev[0].pages,
            ev[0].completed
        ),
        (k.market, epoch, 40, 40, 1, true)
    );
    let i = Env::ix_roll_pages(&k, epoch + 1, 0, 40, 1);
    env.fails(
        "roll_pages (before the next epoch end)",
        &[i],
        &[],
        "BadState",
    );
}

#[test]
fn roll_pages_leaves_the_same_market_state_as_single_steps() {
    // Twin deployments (same keys, same clock): one rolled by single instructions, one batched.
    // 64 participants: the batch runs `MAX_ROLL_PAGES` full pages of 32 (SD-03d).
    let run = |batched: bool| {
        let mut env = Env::new();
        let (k, _) = at_epoch_end(&mut env, 64);
        if batched {
            let (epoch, _, cursor, _) = progress(&env, &k);
            let i = Env::ix_roll_pages(&k, epoch, 0, cursor, MAX_ROLL_PAGES);
            let m = env.ok("roll_pages", &[i], &[]);
            assert_eq!(returned(&m), [2, 1], "two full pages, completed");
            println!(
                "roll_pages, 2 x 32 accounts: {} CU",
                m.compute_units_consumed
            );
            assert!(m.compute_units_consumed < u64::from(CU_LIMIT));
        } else {
            env.roll(&k);
        }
        (env.data(&k.market), env.data(&k.traders.pubkey()))
    };
    let (m1, t1) = run(false);
    let (m2, t2) = run(true);
    assert_eq!(t1, t2, "every trader row is the same");
    // The market differs only in the action counters each instruction bumps; compare the
    // accounting state and the epoch.
    let e = |d: &[u8]| -> eros_risk::Market {
        bytemuck::pod_read_unaligned(&d[ENGINE_OFFSET..ENGINE_OFFSET + ENGINE_BYTES])
    };
    let (a, b) = (e(&m1), e(&m2));
    assert_eq!(bytemuck::bytes_of(&a.acct), bytemuck::bytes_of(&b.acct));
}
