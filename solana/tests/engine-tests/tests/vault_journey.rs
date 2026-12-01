//! CP05 vault journey: deposit → withdraw → seed the reserve → activate → traders allocate and
//! register. After every step the SPL balances and the ledgers agree: the vault's token
//! balance equals `recognizedAtoms`, which equals every owner's free atoms plus every market's
//! atoms, and the atoms across wallets and the vault never change. Each step's wrong-mint,
//! wrong-owner, unsigned and wrong-market variants fail first and change nothing.
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::state::*;
use solana_keypair::Keypair;
use solana_signer::Signer;
use support::*;

struct Book {
    owners: Vec<Pk>,
    tokens: Vec<Pk>,
    total: u64,
}

fn market_atoms(env: &Env, k: &MarketKeys) -> u128 {
    words(bytemuck::cast(env.engine(&k.market).custody.market_atoms))
}

/// The custody identities after a step.
fn check(env: &Env, b: &Book, markets: &[&MarketKeys]) {
    let vault_tokens = env.token_balance(&vault_token_pda());
    let recognized = env.recognized_atoms();
    assert_eq!(
        u128::from(vault_tokens),
        recognized,
        "INV-03: tokens = recognized"
    );
    let free: u128 = b.owners.iter().map(|o| env.free_atoms(o)).sum();
    let allocated: u128 = markets.iter().map(|k| market_atoms(env, k)).sum();
    assert_eq!(
        recognized,
        free + allocated,
        "recognized = free + market atoms"
    );
    let wallets: u64 = b.tokens.iter().map(|t| env.token_balance(t)).sum();
    assert_eq!(wallets + vault_tokens, b.total, "atoms conserved");
}

#[test]
fn deposits_reserve_seed_activation_and_registration_keep_custody_exact() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 128);
    let other = env.new_market(2, 64);
    let (lp, lp_t) = env.wallet(20_000);
    let (a, a_t) = env.wallet(1_000);
    let (b, b_t) = env.wallet(1_000);
    let book = Book {
        owners: vec![lp.pubkey(), a.pubkey(), b.pubkey()],
        tokens: vec![lp_t, a_t, b_t],
        total: 22_000 * USDC,
    };
    let markets = [&k, &other];
    check(&env, &book, &markets);

    // ---------------------------------------------------------------- deposit
    let foreign_mint = env.new_mint(DECIMALS);
    let foreign = env.token_account(&foreign_mint, &lp.pubkey(), 5 * USDC);
    let i = env.ix_deposit(&lp.pubkey(), &foreign, USDC);
    env.fails("deposit", &[i], &[&lp], "ConstraintTokenMint");
    let i = env.ix_deposit(&lp.pubkey(), &a_t, USDC); // someone else's tokens
    env.fails("deposit", &[i], &[&lp], "ConstraintTokenOwner");
    let mut i = env.ix_deposit(&lp.pubkey(), &lp_t, USDC);
    i.accounts[0].is_signer = false;
    env.fails("deposit", &[i], &[], "AccountNotSigner");
    let i = env.ix_deposit(&lp.pubkey(), &lp_t, 0);
    env.fails("deposit", &[i], &[&lp], "TransferFailed");
    // The vault's token account cannot be replaced by another account of the mint.
    let decoy = env.token_account(&env.mint.clone(), &lp.pubkey(), 0);
    let i = swap(env.ix_deposit(&lp.pubkey(), &lp_t, USDC), 3, decoy, None);
    env.fails("deposit", &[i], &[&lp], "ConstraintSeeds");
    check(&env, &book, &markets);
    assert!(env
        .svm
        .get_account(&vault_account_pda(&lp.pubkey()))
        .is_none());

    let i = env.ix_deposit(&lp.pubkey(), &lp_t, 12_000 * USDC);
    let m = env.ok("deposit", &[i], &[&lp]);
    assert_eq!(
        engine_events(&m),
        vec![EngineEvent::Deposit {
            owner: lp.pubkey(),
            atoms: le(12_000 * u128::from(USDC))
        }]
    );
    assert_eq!(env.token_balance(&lp_t), 8_000 * USDC);
    assert_eq!(env.free_atoms(&lp.pubkey()), 12_000 * u128::from(USDC));
    let va: VaultAccount = env.zc(&vault_account_pda(&lp.pubkey()));
    assert_eq!(va.owner, lp.pubkey());
    check(&env, &book, &markets);

    // ---------------------------------------------------------------- withdraw
    let i = env.ix_withdraw(&lp.pubkey(), &foreign, USDC);
    env.fails("withdraw", &[i], &[&lp], "ConstraintTokenMint");
    let i = env.ix_withdraw(&lp.pubkey(), &a_t, USDC); // to someone else's account
    env.fails("withdraw", &[i], &[&lp], "ConstraintTokenOwner");
    // Another signer cannot spend the LP's vault account: its PDA is the signer's.
    let i = swap(
        env.ix_withdraw(&a.pubkey(), &a_t, USDC),
        7,
        vault_account_pda(&lp.pubkey()),
        None,
    );
    env.fails("withdraw", &[i], &[&a], "ConstraintSeeds");
    let i = env.ix_withdraw(&lp.pubkey(), &lp_t, 12_000 * USDC + 1);
    env.fails("withdraw", &[i], &[&lp], "Arith");
    check(&env, &book, &markets);
    let i = env.ix_withdraw(&lp.pubkey(), &lp_t, 2_000 * USDC);
    env.ok("withdraw", &[i], &[&lp]);
    assert_eq!(env.token_balance(&lp_t), 10_000 * USDC);
    assert_eq!(env.free_atoms(&lp.pubkey()), 10_000 * u128::from(USDC));
    check(&env, &book, &markets);

    // ---------------------------------------------------------------- reserve seed + activation
    // A 5x listing cannot open before its reserve is seeded.
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.fails("activate_market", &[i], &[&gov], "ReserveSeedRequired");
    // Allocating from a vault account that holds less.
    let i = env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC + 1);
    env.fails("allocate_reserve", &[i], &[&lp], "Arith");
    // Another market's reserve vault.
    let mut i = env.ix_allocate_reserve(&lp.pubkey(), &k, USDC);
    i.accounts[4].pubkey = other.reserve.pubkey();
    env.fails("allocate_reserve", &[i], &[&lp], "BadAccount");
    let i = env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC);
    let m = env.ok("allocate_reserve", &[i], &[&lp]);
    assert!(engine_events(&m).contains(&EngineEvent::Allocation {
        market: k.market,
        owner: lp.pubkey(),
        atoms: le(10_000 * u128::from(USDC)),
        reserve: true,
    }));
    assert_eq!(market_atoms(&env, &k), 10_000 * u128::from(USDC));
    assert_eq!(env.free_atoms(&lp.pubkey()), 0);
    check(&env, &book, &markets);

    let stranger = Keypair::new();
    let i = env.ix_activate_market(&stranger.pubkey(), &k);
    env.fails("activate_market", &[i], &[&stranger], "RiskUnauthorized");
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    let m = env.ok("activate_market", &[i], &[&gov]);
    assert!(engine_events(&m)
        .iter()
        .any(|e| matches!(e, EngineEvent::EpochOpened { .. })));
    assert_eq!(env.engine(&k.market).acct.active, 1);

    // ---------------------------------------------------------------- traders register
    for (w, t) in [(&a, a_t), (&b, b_t)] {
        let i = env.ix_deposit(&w.pubkey(), &t, 1_000 * USDC);
        env.ok("deposit", &[i], &[w]);
    }
    // Another market's trader table.
    let mut i = env.ix_allocate(&a.pubkey(), &k, 600 * USDC);
    i.accounts[2].pubkey = other.traders.pubkey();
    env.fails("allocate", &[i], &[&a], "BadAccount");
    // Someone else's trader index.
    let i = swap(
        env.ix_allocate(&a.pubkey(), &k, 600 * USDC),
        7,
        trader_pda(&k.market, &b.pubkey()),
        None,
    );
    env.fails("allocate", &[i], &[&a], "ConstraintSeeds");
    assert_eq!(env.zc::<TraderTable>(&k.traders.pubkey()).rows, 0);

    let i = env.ix_allocate(&a.pubkey(), &k, 600 * USDC);
    let m = env.ok("allocate", &[i], &[&a]);
    let ev = engine_events(&m);
    // `AccountRegistered(owner, index)` carries the zero-based registry index (as on EVM, where
    // the differential replay checks it); the trader id is index + 1.
    assert!(
        ev.contains(&EngineEvent::AccountRegistered {
            owner: a.pubkey(),
            index: 0
        }),
        "{ev:?}"
    );
    let ti: TraderIndex = env.anchor(&trader_pda(&k.market, &a.pubkey()));
    assert_eq!((ti.market, ti.owner, ti.id), (k.market, a.pubkey(), 1));
    let table = env.data(&k.traders.pubkey());
    assert_eq!(table.len(), table_bytes(1));
    assert_eq!(env.zc::<TraderTable>(&k.traders.pubkey()).rows, 1);
    // The trader's row: its owner, and the 600 USDC in Q.
    let row: eros_risk::TraderRow = bytemuck::pod_read_unaligned(&table[HEADER_BYTES..]);
    assert_eq!(row.acct.owner, a.pubkey().to_bytes());
    assert_eq!(row.acct.registered, 1);
    let cash = row.acct.value.cash_q.get();
    assert_eq!(cash, eros_math::I256::from(600 * u128::from(USDC) * Q));
    check(&env, &book, &markets);

    // A second allocation reuses the row: no growth, same id.
    let i = env.ix_allocate(&a.pubkey(), &k, 100 * USDC);
    env.ok("allocate", &[i], &[&a]);
    assert_eq!(env.data(&k.traders.pubkey()).len(), table_bytes(1));
    let i = env.ix_allocate(&b.pubkey(), &k, 1_000 * USDC);
    env.ok("allocate", &[i], &[&b]);
    let ti: TraderIndex = env.anchor(&trader_pda(&k.market, &b.pubkey()));
    assert_eq!(ti.id, 2);
    assert_eq!(env.zc::<TraderTable>(&k.traders.pubkey()).rows, 2);
    assert_eq!(env.free_atoms(&a.pubkey()), 300 * u128::from(USDC));
    assert_eq!(
        market_atoms(&env, &k),
        (10_000 + 700 + 1_000) * u128::from(USDC)
    );
    check(&env, &book, &markets);
    // The other market saw none of it.
    assert_eq!(market_atoms(&env, &other), 0);
    assert_eq!(env.engine(&other.market).acct.participant_count, 0);
}
