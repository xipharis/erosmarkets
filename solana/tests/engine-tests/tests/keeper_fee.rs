//! CP05 review item 2: a keeper needs no collateral. A keeper that never deposited (so has no
//! vault account) liquidates a below-maintenance leveraged long, then withdraws its fee: the
//! vault account is opened on demand, whole atoms of the keeper's Q move to its free balance
//! (the fraction stays in its ledger, as `withdrawKeeper` on EVM), and it can withdraw them as
//! tokens. After every step the SPL balances and the engine ledgers agree.
//! The scenario is the eros-risk `a_below_maintenance_long_is_closed_into_the_book_and_pays_the_keeper`
//! one, on-chain: a calibrated 5x profile, a leveraged long, the index lowered 0.03 every 130 s.
mod support;

use eros_engine::instruction as ixn;
use eros_engine::state::*;
use solana_signer::Signer;
use support::leverage::{
    cancel_each, context, feed_sealed as feed, quote, rest, stage_calibrated_5x,
};
use support::*;

struct Wallets {
    owners: Vec<Pk>,
    tokens: Vec<Pk>,
    total: u64,
}

/// SPL balances and ledgers agree: the vault's tokens are the recognized atoms, which are every
/// owner's free atoms plus the market's atoms (no fee has been reclassified yet), and the atoms
/// across wallets and the vault never change.
fn check(env: &Env, w: &Wallets, k: &MarketKeys) {
    let vault = env.token_balance(&vault_token_pda());
    assert_eq!(
        u128::from(vault),
        env.recognized_atoms(),
        "tokens = recognized"
    );
    let free: u128 = w.owners.iter().map(|o| env.free_atoms(o)).sum();
    let market = words(bytemuck::cast(env.engine(&k.market).custody.market_atoms));
    assert_eq!(
        env.recognized_atoms(),
        free + market,
        "recognized = free + market atoms"
    );
    let wallets: u64 = w.tokens.iter().map(|t| env.token_balance(t)).sum();
    assert_eq!(wallets + vault, w.total, "atoms conserved");
}

fn keeper_ledger_q(env: &Env, k: &MarketKeys, keeper: &Pk) -> u128 {
    let l: KeeperLedger = env.zc(&keeper_pda(&k.market, keeper));
    words(l.keeper_q)
}

#[test]
fn a_keeper_with_no_deposit_liquidates_then_withdraws_its_fee() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 256);
    let (lp, lp_t) = env.wallet(100_000);
    let (a, a_t) = env.fast_wallet(1_000);
    let (b, b_t) = env.fast_wallet(1_000_000);
    let (mm, mm_t) = env.fast_wallet(1_000_000);
    let mut live: Vec<u32> = Vec::new();
    let keeper = kp();
    env.svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
    let mint = env.mint;
    let keeper_t = env.token_account(&mint, &keeper.pubkey(), 0);
    let w = Wallets {
        owners: vec![
            lp.pubkey(),
            a.pubkey(),
            b.pubkey(),
            mm.pubkey(),
            keeper.pubkey(),
        ],
        tokens: vec![lp_t, a_t, b_t, mm_t, keeper_t],
        total: (100_000 + 1_000 + 2_000_000) * USDC,
    };
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 100_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 100_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    for (who, t, usdc) in [
        (&a, a_t, 1_000),
        (&b, b_t, 1_000_000),
        (&mm, mm_t, 1_000_000),
    ] {
        let ixs = [
            env.ix_deposit(&who.pubkey(), &t, usdc * USDC),
            env.ix_allocate(&who.pubkey(), &k, usdc * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[who]);
    }
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    assert!(
        env.svm
            .get_account(&vault_account_pda(&keeper.pubkey()))
            .is_none(),
        "the keeper never deposited"
    );
    check(&env, &w, &k);

    // `leverage_on`: a minute of history, pricing on, the calibrated 5x profile staged and
    // activated at the first epoch end.
    // The first index point, then the market maker quotes (as in the eros-risk sampler test).
    let t0 = env.now();
    feed(&mut env, &k, t0, t0, Q / 2);
    quote(&mut env, &k, &mm, &mut live, 500, 5_000_000);
    // Pricing activates once the parallel history has a full minute of sealed captures; try
    // after every step, as the eros-risk sampler test does.
    let mut activated = None;
    let mut t = t0 + 10;
    while t <= t0 + 120 {
        feed(&mut env, &k, t, t, Q / 2);
        let i = env.ix_keep(&k, ixn::ActivatePricing {});
        if env.send("activate_pricing", &[i], &[]).is_ok() {
            activated = Some(t);
            break;
        }
        t += 10;
    }
    let activated = activated.expect("pricing activates within two minutes of history");
    stage_calibrated_5x(&mut env, &k);
    let end1 = env.engine(&k.market).acct.epoch.end as i64;
    feed(&mut env, &k, activated + 10, end1 - 10, Q / 2);
    // The rollover opens a new market order epoch, which invalidates resting orders without
    // removing them: the market maker takes its quotes off while the epoch is still live (at
    // its end only the rollover runs) and quotes again after it, or the captures find no depth
    // and the mark lapses.
    cancel_each(&mut env, &k, &mm, &mut live);
    feed(&mut env, &k, end1, end1, Q / 2);
    env.roll(&k);
    quote(&mut env, &k, &mm, &mut live, 500, 5_000_000);
    feed(&mut env, &k, end1 + 10, end1 + 70, Q / 2);

    // A leveraged long: trader `a` buys 20M lots at 0.500 from `b` with 1,000 USDC. A book change
    // discards the pending capture, so the mark needs captures sealed over the new book first
    // (the eros-risk feed records PERP points synchronously; on-chain they are sealed later).
    let i = env.ix_place(&b.pubkey(), &k, place(2, false, 500, 20_000_000));
    env.ok("place_order (rest)", &[i], &[&b]);
    let now = env.now();
    feed(&mut env, &k, now + 10, now + 80, Q / 2);
    let c = context(&env, &k);
    assert!(c.mark_ok, "the mark is live when the long opens");
    let row = |env: &Env| {
        let d = env.data(&k.traders.pubkey());
        let r: eros_risk::TraderRow =
            bytemuck::pod_read_unaligned(&d[HEADER_BYTES..HEADER_BYTES + ROW_BYTES]);
        r.acct.value
    };
    let lots = |env: &Env| row(env).lots.get();
    // Each request is sized to pass within the halving cap (SD-03a); buy until the NO endpoint is short of backing
    // (cash < 0), the condition the eros-risk fixture asserts for a leveraged long.
    for _ in 0..4 {
        if row(&env).cash_q.get() < eros_math::I256::ZERO {
            break;
        }
        let i = env.ix_place(&a.pubkey(), &k, place(1, true, 500, 4_000_000));
        env.ok("place_order (take)", &[i], &[&a]);
    }
    assert!(
        row(&env).cash_q.get() < eros_math::I256::ZERO,
        "a leveraged long ({} lots)",
        lots(&env)
    );
    check(&env, &w, &k);

    // Lower index and book together until the keeper's liquidation reduces the long.
    let liquidate = |env: &mut Env| {
        let i = ix(
            eros_engine::accounts::Liquidate {
                keeper: keeper.pubkey(),
                core: Env::core(&k),
                book: k.book.pubkey(),
                keeper_ledger: keeper_pda(&k.market, &keeper.pubkey()),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::Liquidate {
                trader: 1,
                max_lots: u64::MAX / 2,
                max_examinations: 1,
                partner: 0,
            },
        );
        let m = env.ok("liquidate", &[i], &[&keeper]);
        returned(&m)
    };
    let mut t = env.now() + 10;
    let mut p: u16 = 500;
    let before = lots(&env);
    loop {
        p -= 30;
        assert!(p > 50, "no price made the long liquidatable");
        quote(&mut env, &k, &mm, &mut live, p, 500);
        feed(&mut env, &k, t, t + 120, u128::from(p) * Q / 1000);
        t += 130;
        for n in 2..=5u16 {
            rest(
                &mut env,
                &k,
                &mm,
                &mut live,
                place(2, true, p - 10 * n, 5_000_000),
            );
        }
        let r = liquidate(&mut env);
        let book_lots = u64::from_le_bytes(r[10..18].try_into().unwrap());
        if book_lots > 0 {
            break;
        }
    }
    assert!(lots(&env) < before, "the long was reduced into the book");
    // Finding (SD-03, open): a close into the book costs too much compute for a larger budget;
    // at 2 examinations this liquidation exceeds the 1.4M CU transaction limit. The keeper
    // chooses its budget, so one examination per transaction is what fits today.
    println!("liquidate, 1 examination: {} CU", env.cu["liquidate"]);
    let q = keeper_ledger_q(&env, &k, &keeper.pubkey());
    assert!(q > 0, "the keeper earned a fee");
    assert!(env
        .svm
        .get_account(&vault_account_pda(&keeper.pubkey()))
        .is_none());
    check(&env, &w, &k);

    // The keeper withdraws: its vault account is opened; whole atoms move, the fraction stays.
    let i = ix(
        eros_engine::accounts::WithdrawKeeper {
            keeper: keeper.pubkey(),
            core: Env::core(&k),
            global: global_pda(),
            collateral_vault: vault_pda(),
            keeper_vault: vault_account_pda(&keeper.pubkey()),
            keeper_ledger: keeper_pda(&k.market, &keeper.pubkey()),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::WithdrawKeeper {},
    );
    let m = env.ok("withdraw_keeper", &[i], &[&keeper]);
    let whole = q / Q;
    assert!(whole > 0, "a fee of at least one atom ({q} Q)");
    assert_eq!(
        u128::from(u64::from_le_bytes(returned(&m)[..8].try_into().unwrap())),
        whole
    );
    assert_eq!(env.free_atoms(&keeper.pubkey()), whole);
    assert_eq!(keeper_ledger_q(&env, &k, &keeper.pubkey()), q % Q);
    let va: VaultAccount = env.zc(&vault_account_pda(&keeper.pubkey()));
    assert_eq!(va.owner, keeper.pubkey());
    check(&env, &w, &k);
    // And takes the atoms out as tokens.
    let i = env.ix_withdraw(&keeper.pubkey(), &keeper_t, whole as u64);
    env.ok("withdraw", &[i], &[&keeper]);
    assert_eq!(u128::from(env.token_balance(&keeper_t)), whole);
    assert_eq!(env.free_atoms(&keeper.pubkey()), 0);
    check(&env, &w, &k);
}
