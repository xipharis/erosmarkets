//! CP05 lifecycle on the SBF build, for YES, NO and INVALID (the on-chain twin of the eros-risk
//! `lifecycle` test): seed and activate a 1x market → two traders → a trade through the book →
//! hourly rollovers → the wind-down stages → scheduled halt → snapshot chunks → resolution by the
//! resolution authority only → payout chunks → SPL claims, each exactly once → the LP's reserve
//! back after notice. Payouts are hand arithmetic: at YES one lot pays 1000 atoms. At the end
//! every atom is back in a wallet and the vault holds nothing.
mod support;

use solana_keypair::Keypair;
use solana_signer::Signer;
use support::*;

const DAY: i64 = 86_400;

struct Run {
    env: Env,
    k: MarketKeys,
    lp: (Keypair, Pk),
    a: (Keypair, Pk),
    b: (Keypair, Pk),
    t: i64,
}

/// Through the trade and the wind-down, to just before T.
fn traded() -> Run {
    let mut env = Env::new();
    env.init_global();
    let t0 = env.now();
    let t = t0 + DAY;
    let k = env.new_market_with(1, 256, |l| {
        l.scheduled_t = (t0 + DAY) as u64;
        l.deployment_cap_x = le(1);
        l.max_liq_lots_per_slot = 0;
    });
    let lp = env.wallet(10_000);
    let a = env.wallet(1_000);
    let b = env.wallet(1_000);
    let ixs = [
        env.ix_deposit(&lp.0.pubkey(), &lp.1, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.0.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp.0]);
    for w in [&a, &b] {
        let ixs = [
            env.ix_deposit(&w.0.pubkey(), &w.1, 1_000 * USDC),
            env.ix_allocate(&w.0.pubkey(), &k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[&w.0]);
    }
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    env.feed(&k, t0, t0 + 60, Q / 2);
    // Trader 1 buys 1000 lots at 0.540 from trader 2, both fully backed.
    let i = env.ix_place(&b.0.pubkey(), &k, place(2, false, 540, 1000));
    env.ok("place_order (rest)", &[i], &[&b.0]);
    let i = env.ix_place(&a.0.pubkey(), &k, place(1, true, 540, 1000));
    env.ok("place_order (take)", &[i], &[&a.0]);

    // T - 12 h: the floor sweep reconciles (nobody needs a takeover).
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    let i = env.ix_keep(
        &k,
        eros_engine::instruction::FloorSweep { max_accounts: 32 },
    );
    env.ok("floor_sweep", &[i], &[]);
    assert_eq!(env.engine(&k.market).risk.floor_takeovers, 0);
    // T - 1 h: reduce-only.
    env.advance(&k, t - 3_600);
    env.feed(&k, t - 3_600, t - 3_540, Q / 2);
    Run {
        env,
        k,
        lp,
        a,
        b,
        t,
    }
}

/// Halt, prepare, resolve, claim; returns (trader 1, trader 2) payouts in atoms.
fn settle(mut r: Run, outcome: Option<u8>) -> (u64, u64) {
    let (env, k) = (&mut r.env, &r.k);
    let i = env.ix_keep(k, eros_engine::instruction::MaterializeScheduledHalt {});
    env.fails(
        "materialize_scheduled_halt",
        &[i],
        &[],
        "ScheduledHaltNotYet",
    );
    env.set_time(r.t);
    let i = env.ix_keep(k, eros_engine::instruction::MaterializeScheduledHalt {});
    env.ok("materialize_scheduled_halt", &[i], &[]);
    loop {
        let i = env.ix_keep(
            k,
            eros_engine::instruction::PrepareSnapshotChunk { max_accounts: 1 },
        );
        let m = env.ok("prepare_snapshot_chunk", &[i], &[]);
        if returned(&m)[16] == 1 {
            break;
        }
    }
    // Only the resolution authority resolves; the program checks it against `Global` first.
    let stranger = Keypair::new();
    let i = env.ix_resolve(
        &stranger.pubkey(),
        k,
        eros_engine::instruction::Settle { outcome: 1 },
    );
    env.fails("settle", &[i], &[&stranger], "Unauthorized");
    let mut i = env.ix_resolve(
        &env.resolution.pubkey(),
        k,
        eros_engine::instruction::Settle { outcome: 1 },
    );
    i.accounts[0].is_signer = false;
    env.fails("settle", &[i], &[], "AccountNotSigner");
    let res = env.resolution.insecure_clone();
    match outcome {
        Some(y) => {
            let i = env.ix_resolve(
                &res.pubkey(),
                k,
                eros_engine::instruction::Settle { outcome: y },
            );
            let m = env.ok("settle", &[i], &[&res]);
            assert_eq!(returned(&m), [1]);
            env.next_slot();
            let i = env.ix_resolve(
                &res.pubkey(),
                k,
                eros_engine::instruction::Settle { outcome: 1 - y },
            );
            assert!(
                env.send("settle", &[i], &[&res]).is_err(),
                "conflicting outcome"
            );
        }
        None => {
            let i = env.ix_resolve(&res.pubkey(), k, eros_engine::instruction::SettleInvalid {});
            env.ok("settle_invalid", &[i], &[&res]);
            env.set_time(r.t + 3_600);
            let i = env.ix_keep(k, eros_engine::instruction::CaptureInvalidPrice {});
            let m = env.ok("capture_invalid_price", &[i], &[]);
            assert_eq!(returned(&m)[1], 1, "the listed 0.5 fallback is captured");
        }
    }
    loop {
        let i = env.ix_prepare_payout(k, 1);
        let m = env.ok("prepare_payout_chunk", &[i], &[]);
        if returned(&m)[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(k, eros_engine::instruction::FinishPreparation {});
    env.ok("finish_preparation", &[i], &[]);

    // Claims: anyone may deliver, only into the owner's token account, exactly once.
    let i = env.ix_claim(&r.a.0.pubkey(), &r.b.1, k);
    env.fails("claim", &[i], &[], "ConstraintTokenOwner");
    let mut paid = [0u64; 2];
    for (n, w) in [&r.a, &r.b].into_iter().enumerate() {
        let before = env.token_balance(&w.1);
        let i = env.ix_claim(&w.0.pubkey(), &w.1, k);
        env.ok("claim", &[i], &[]);
        paid[n] = env.token_balance(&w.1) - before;
        env.next_slot();
        let i = env.ix_claim(&w.0.pubkey(), &w.1, k);
        env.fails("claim", &[i], &[], "BadUnits");
    }
    // The LP's reserve after the notice period, then its claim.
    let lp = r.lp.0.insecure_clone();
    let i = env.ix_reserve(&lp.pubkey(), k, eros_engine::instruction::ReserveNotice {});
    env.ok("reserve_notice", &[i], &[&lp]);
    env.set_time(env.now() + 7 * DAY);
    let i = env.ix_reserve(&lp.pubkey(), k, eros_engine::instruction::RedeemReserve {});
    env.ok("redeem_reserve", &[i], &[&lp]);
    let i = env.ix_claim(&lp.pubkey(), &r.lp.1, k);
    env.ok("claim", &[i], &[]);
    assert_eq!(
        env.token_balance(&r.lp.1),
        10_000 * USDC,
        "the seed comes back exactly"
    );
    let i = env.ix_keep(k, eros_engine::instruction::WithdrawTreasury {});
    env.ok("withdraw_treasury", &[i], &[]);
    // Nothing remains: every atom is back in a wallet.
    assert_eq!(
        env.engine(&k.market).acct.allocation_q.get(),
        eros_math::U256::ZERO
    );
    assert_eq!(env.token_balance(&vault_token_pda()), 0);
    assert_eq!(env.recognized_atoms(), 0);
    let wallets: u64 = [&r.lp, &r.a, &r.b]
        .iter()
        .map(|w| env.token_balance(&w.1))
        .sum();
    assert_eq!(wallets, 12_000 * USDC);
    (paid[0], paid[1])
}

#[test]
fn yes_pays_the_long_a_thousand_atoms_per_lot() {
    // Trader 1 paid 540,000 atoms for 1000 lots that pay 1,000,000 at YES.
    let (a, b) = settle(traded(), Some(1));
    assert_eq!((a, b), (1000 * USDC + 460_000, 1000 * USDC - 460_000));
}

#[test]
fn no_leaves_the_short_its_sale_proceeds() {
    let (a, b) = settle(traded(), Some(0));
    assert_eq!((a, b), (1000 * USDC - 540_000, 1000 * USDC + 540_000));
}

#[test]
fn invalid_settles_at_the_disclosed_fallback_price() {
    // At 0.500 each lot is worth 500 atoms: trader 1 is down 40 atoms per lot.
    let (a, b) = settle(traded(), None);
    assert_eq!((a, b), (1000 * USDC - 40_000, 1000 * USDC + 40_000));
}
