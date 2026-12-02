//! The CP05-owned spec-delta tests (SD-01, SD-04, SD-06, SD-09, SD-13, SD-14, SD-17, SD-19):
//! each proves the Solana mechanism the delta chose, on the SBF build.
mod support;

use anchor_spl::token::spl_token;
use eros_engine::instruction as ixn;
use eros_engine::state::*;
use solana_message::Message;
use solana_program_pack::Pack;
use solana_signer::Signer;
use solana_transaction::Transaction;
use support::*;

fn market_atoms(env: &Env, k: &MarketKeys) -> u128 {
    words(bytemuck::cast(env.engine(&k.market).custody.market_atoms))
}

/// SD-01: at most one book capture per slot; the next slot may capture again.
#[test]
fn second_book_sample_in_same_slot_is_rejected() {
    let mut env = Env::new();
    let (k, ws) = env.trading_market(1, 64);
    let i = env.ix_place(&ws[0].pubkey(), &k, place(2, true, 490, 10));
    env.ok("place_order (rest)", &[i], &[&ws[0]]);
    env.next_slot();
    let i = env.ix_sample_perp(&k);
    env.ok("sample_perp", &[i], &[]);
    let i = env.ix_sample_perp(&k);
    env.fails("sample_perp (same slot)", &[i], &[], "SameBlockBookSample");
    env.next_slot();
    let i = env.ix_sample_perp(&k);
    env.ok("sample_perp (next slot)", &[i], &[]);
}

/// SD-04: `create_market` creates a market only for the listing whose hash the registry
/// supplied; a mismatch leaves no market account behind.
#[test]
fn create_market_rejects_listing_hash_mismatch() {
    let mut env = Env::new();
    env.init_global();
    let k = Env::new_market_keys(7);
    let l = env.listing(k.id);
    let mut wrong = listing_hash(&l);
    wrong[0] ^= 1;
    let reg = env.registry.insecure_clone();
    let i = env.ix_create_market(&reg.pubkey(), &k.market, l.clone(), wrong, 64);
    env.fails(
        "create_market (wrong hash)",
        &[i],
        &[&reg],
        "ListingHashMismatch",
    );
    assert!(
        env.svm.get_account(&k.market).is_none(),
        "no market account"
    );
    // An edited listing under the original hash is refused the same way.
    let mut edited = l.clone();
    edited.rules_hash = [9; 32];
    let i = env.ix_create_market(&reg.pubkey(), &k.market, edited, listing_hash(&l), 64);
    env.fails(
        "create_market (edited listing)",
        &[i],
        &[&reg],
        "ListingHashMismatch",
    );
    let i = env.ix_create_market(&reg.pubkey(), &k.market, l.clone(), listing_hash(&l), 64);
    env.ok("create_market", &[i], &[&reg]);
    assert_eq!(
        env.zc::<MarketAccount>(&k.market).listing_hash,
        listing_hash(&l)
    );
}

/// SD-06: the first allocation registers the trader: one new table row (the owner pays its
/// rent) and a `TraderIndex` PDA with the trader id; a later allocation adds no row.
#[test]
fn first_allocate_registers_trader_and_grows_table() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 64);
    let (w, t) = env.wallet(100);
    let i = env.ix_deposit(&w.pubkey(), &t, 100 * USDC);
    env.ok("deposit", &[i], &[&w]);
    assert_eq!(env.data(&k.traders.pubkey()).len(), table_bytes(0));
    let lamports = env.svm.get_account(&w.pubkey()).unwrap().lamports;
    let i = env.ix_allocate(&w.pubkey(), &k, 40 * USDC);
    env.ok("allocate (register)", &[i], &[&w]);
    assert_eq!(env.data(&k.traders.pubkey()).len(), table_bytes(1));
    assert_eq!(env.zc::<TraderTable>(&k.traders.pubkey()).rows, 1);
    let ti: TraderIndex = env.anchor(&trader_pda(&k.market, &w.pubkey()));
    assert_eq!((ti.market, ti.owner, ti.id), (k.market, w.pubkey(), 1));
    let row_rent = env.svm.minimum_balance_for_rent_exemption(table_bytes(1))
        - env.svm.minimum_balance_for_rent_exemption(table_bytes(0));
    let paid = lamports - env.svm.get_account(&w.pubkey()).unwrap().lamports;
    assert!(paid >= row_rent, "the owner paid the row's rent");
    assert_eq!(env.engine(&k.market).acct.participant_count, 1);
    let i = env.ix_allocate(&w.pubkey(), &k, 60 * USDC);
    env.ok("allocate (again)", &[i], &[&w]);
    assert_eq!(
        env.data(&k.traders.pubkey()).len(),
        table_bytes(1),
        "no new row"
    );
    assert_eq!(env.engine(&k.market).acct.participant_count, 1);
}

/// SD-09: `allocate` moves atoms from the owner's free balance into the market in one
/// instruction: both ledgers change together, recognized custody does not, and a refused
/// allocation changes neither.
#[test]
fn allocate_updates_vault_and_market_ledgers_atomically() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 64);
    let (w, t) = env.wallet(100);
    let i = env.ix_deposit(&w.pubkey(), &t, 100 * USDC);
    env.ok("deposit", &[i], &[&w]);
    let recognized = env.recognized_atoms();
    let i = env.ix_allocate(&w.pubkey(), &k, 30 * USDC);
    env.ok("allocate", &[i], &[&w]);
    assert_eq!(env.free_atoms(&w.pubkey()), u128::from(70 * USDC));
    assert_eq!(market_atoms(&env, &k), u128::from(30 * USDC));
    assert_eq!(env.recognized_atoms(), recognized, "custody unchanged");
    // More than the free balance: refused, and neither ledger moves.
    let i = env.ix_allocate(&w.pubkey(), &k, 71 * USDC);
    assert!(env.send("allocate (too much)", &[i], &[&w]).is_err());
    assert_eq!(env.free_atoms(&w.pubkey()), u128::from(70 * USDC));
    assert_eq!(market_atoms(&env, &k), u128::from(30 * USDC));
}

/// SD-13: a deposit moves tokens only with the owner's signature. An SPL allowance gives a
/// delegate nothing here: the delegate can neither deposit the owner's tokens as itself nor
/// make the owner deposit without signing.
#[test]
fn deposit_requires_owner_signature_not_allowance() {
    let mut env = Env::new();
    env.init_global();
    let (owner, t) = env.wallet(100);
    let delegate = kp();
    env.svm.airdrop(&delegate.pubkey(), 1_000_000_000).unwrap();
    let approve = spl_token::instruction::approve(
        &spl_token::ID,
        &t,
        &delegate.pubkey(),
        &owner.pubkey(),
        &[],
        100 * USDC,
    )
    .unwrap();
    env.ok("spl:approve", &[approve], &[&owner]);
    // The delegate as the depositor, from the owner's token account.
    let i = env.ix_deposit(&delegate.pubkey(), &t, 10 * USDC);
    assert!(env.send("deposit (delegate)", &[i], &[&delegate]).is_err());
    // The owner named but not signing.
    let mut i = env.ix_deposit(&owner.pubkey(), &t, 10 * USDC);
    i.accounts[0].is_signer = false;
    env.fails("deposit (unsigned)", &[i], &[], "AccountNotSigner");
    assert_eq!(env.token_balance(&t), 100 * USDC, "nothing moved");
    let i = env.ix_deposit(&owner.pubkey(), &t, 10 * USDC);
    env.ok("deposit", &[i], &[&owner]);
    assert_eq!(env.free_atoms(&owner.pubkey()), u128::from(10 * USDC));
}

/// SD-14: the largest `batch` fits one 1,232-byte transaction and the compute limit; one more
/// action is refused. The book bounds a batch at `maxBatchActions = min(maxFills, 32)` (as EVM
/// `Book.maxBatchActions`), so with `maxFills` = 4 (SD-03b) that is 4 actions.
#[test]
fn max_size_batch_fits_one_transaction() {
    let mut env = Env::new();
    let (k, ws) = env.trading_market(1, 256);
    let w = &ws[0];
    let n = usize::from(DEFAULT_MAX_FILLS);
    let places: Vec<eros_engine::PlaceArgs> =
        (0..n).map(|i| place(2, true, 480 + i as u16, 1)).collect();
    let i = env.ix_trade(
        &w.pubkey(),
        &k,
        ixn::Batch {
            cancels: vec![],
            places: places.clone(),
        },
    );
    let msg = Message::new(
        &[compute_budget(CU_LIMIT), i.clone()],
        Some(&env.payer.pubkey()),
    );
    let tx = Transaction::new_unsigned(msg);
    let size = bincode_size(&tx);
    println!("batch of {n}: {size} bytes");
    assert!(size <= 1232, "{size} bytes");
    let m = env.ok("batch (max)", &[i], &[w]);
    println!("batch of {n}: {} CU", m.compute_units_consumed);
    assert!(m.compute_units_consumed < u64::from(CU_LIMIT));
    let mut more = places;
    more.push(place(2, true, 470, 1));
    let i = env.ix_trade(
        &w.pubkey(),
        &k,
        ixn::Batch {
            cancels: vec![],
            places: more,
        },
    );
    env.fails("batch (max + 1)", &[i], &[w], "BatchActionLimit");
}

/// Wire size of a transaction with its signatures (`bincode` of `Transaction`): one 64-byte
/// signature per required signer.
fn bincode_size(tx: &Transaction) -> usize {
    let sigs = usize::from(tx.message.header.num_required_signatures);
    let msg = tx.message.serialize().len();
    // compact-u16 signature count (1 byte below 128) + signatures + message.
    1 + 64 * sigs + msg
}

/// SD-17: collateral is a classic SPL Token mint; a Token-2022 mint cannot be bound.
#[test]
fn token_2022_collateral_mint_is_rejected() {
    let mut env = Env::new();
    let mint22 = kp().pubkey();
    let m = spl_token::state::Mint {
        mint_authority: anchor_lang::solana_program::program_option::COption::Some(
            env.mint_auth.pubkey(),
        ),
        supply: 0,
        decimals: DECIMALS,
        is_initialized: true,
        freeze_authority: anchor_lang::solana_program::program_option::COption::None,
    };
    let mut data = vec![0u8; spl_token::state::Mint::LEN];
    spl_token::state::Mint::pack(m, &mut data).unwrap();
    let lamports = env.svm.minimum_balance_for_rent_exemption(data.len());
    env.svm
        .set_account(
            mint22,
            solana_account::Account {
                lamports,
                data,
                owner: anchor_spl::token_2022::ID,
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();
    let up = env.upgrade.insecure_clone();
    let i = env.ix_initialize_global(&up.pubkey(), &mint22, env.global_args());
    env.fails(
        "initialize_global (Token-2022 mint)",
        &[i],
        &[&up],
        "AccountOwnedByWrongProgram",
    );
    assert!(env.svm.get_account(&global_pda()).is_none());
}

/// SD-19: the pricing profile is set once, when `Global` is initialised, and every market takes
/// it from there; `Global` cannot be initialised again to change it.
#[test]
fn pricing_profile_is_fixed_at_initialisation() {
    for profile in [0u8, 1] {
        let mut env = Env::new();
        let mut args = env.global_args();
        args.pricing_profile = profile;
        let up = env.upgrade.insecure_clone();
        let i = env.ix_initialize_global(&up.pubkey(), &env.mint, args.clone());
        env.ok("initialize_global", &[i], &[&up]);
        let k = env.new_market(1, 64);
        assert_eq!(env.engine(&k.market).price.profile, profile);
        args.pricing_profile = 1 - profile;
        let i = env.ix_initialize_global(&up.pubkey(), &env.mint, args);
        assert!(env.send("initialize_global (again)", &[i], &[&up]).is_err());
        let g: Global = env.anchor(&global_pda());
        assert_eq!(g.pricing_profile, profile, "unchanged");
        let k2 = env.new_market(2, 64);
        assert_eq!(env.engine(&k2.market).price.profile, profile);
    }
}
