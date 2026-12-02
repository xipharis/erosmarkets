//! CP05 market bootstrap journey: initialise the globals → create a market (registry only,
//! listing-hash check) → create its large accounts → initialise the engine and its book. Every
//! wrong authority, wrong PDA, wrong mint, wrong size and re-initialisation fails with its
//! error, and leaves no partial state behind.
#![allow(clippy::type_complexity)]
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::state::*;
use eros_engine::views::MarketDeployed;
use solana_keypair::Keypair;
use solana_signer::Signer;
use support::*;

#[test]
fn globals_bind_only_through_the_upgrade_authority() {
    let mut env = Env::new();
    let (mint, args) = (env.mint, env.global_args());
    let stranger = Keypair::new();
    env.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();

    // A signer that is not the program's upgrade authority cannot bind the globals.
    let i = env.ix_initialize_global(&stranger.pubkey(), &mint, args.clone());
    env.fails("initialize_global", &[i], &[&stranger], "Unauthorized");
    // The authority's key without its signature.
    let up = env.upgrade.pubkey();
    let mut i = env.ix_initialize_global(&up, &mint, args.clone());
    i.accounts[1].is_signer = false;
    env.fails("initialize_global", &[i], &[], "AccountNotSigner");
    // Missing dependencies (`InvalidDependency` in the factory constructor).
    for bad in [
        GlobalArgsEdit::Governance,
        GlobalArgsEdit::Treasury,
        GlobalArgsEdit::Registry,
        GlobalArgsEdit::Resolution,
        GlobalArgsEdit::Profile,
        GlobalArgsEdit::ClusterTag,
    ] {
        let i = env.ix_initialize_global(&up, &mint, bad.apply(args.clone()));
        let a = env.upgrade.insecure_clone();
        env.fails("initialize_global", &[i], &[&a], "InvalidDependency");
    }
    // Nothing was created by the failures.
    assert!(env.svm.get_account(&global_pda()).is_none());

    env.init_global();
    let g: Global = env.anchor(&global_pda());
    assert_eq!(
        (
            g.governance,
            g.mint,
            g.decimals,
            g.treasury,
            g.registry,
            g.resolution_authority
        ),
        (
            env.governance.pubkey(),
            env.mint,
            DECIMALS,
            env.treasury.pubkey(),
            env.registry.pubkey(),
            env.resolution.pubkey()
        )
    );
    assert_eq!((g.pricing_profile, g.version), (1, 1));
    // The vault's token account is the PDA, of the collateral mint, owned by the vault PDA.
    let t = env.svm.get_account(&vault_token_pda()).unwrap();
    let ta = <anchor_spl::token::spl_token::state::Account as solana_program_pack::Pack>::unpack(
        &t.data,
    )
    .unwrap();
    assert_eq!((ta.mint, ta.owner, ta.amount), (env.mint, vault_pda(), 0));
    let v: CollateralVault = env.zc(&vault_pda());
    assert_eq!((v.recognized_atoms, v.total_fee_escrow_q), ([0; 4], [0; 4]));

    // Re-initialisation is impossible, even by the authority.
    env.next_slot();
    let i = env.ix_initialize_global(&up, &mint, args);
    let a = env.upgrade.insecure_clone();
    env.fails("initialize_global", &[i], &[&a], "AlreadyInUse");
}

#[derive(Clone, Copy)]
enum GlobalArgsEdit {
    Governance,
    Treasury,
    Registry,
    Resolution,
    Profile,
    ClusterTag,
}

impl GlobalArgsEdit {
    fn apply(self, mut a: eros_engine::GlobalArgs) -> eros_engine::GlobalArgs {
        match self {
            Self::Governance => a.governance = Default::default(),
            Self::Treasury => a.treasury = Default::default(),
            Self::Registry => a.registry = Default::default(),
            Self::Resolution => a.resolution_authority = Default::default(),
            Self::Profile => a.pricing_profile = 2,
            Self::ClusterTag => a.cluster_tag = [0; 32],
        }
        a
    }
}

#[test]
fn a_market_is_created_by_the_registry_from_a_matching_listing() {
    let mut env = Env::new();
    env.init_global();
    let k = Env::new_market_keys(7);
    let good = env.listing(k.id);
    let hash = listing_hash(&good);
    let reg = env.registry.insecure_clone();
    let stranger = Keypair::new();

    // Only the registry may create markets (`msg.sender != registry`).
    let i = env.ix_create_market(&stranger.pubkey(), &k.market, good.clone(), hash, 256);
    env.fails("create_market", &[i], &[&stranger], "Unauthorized");
    let mut i = env.ix_create_market(&reg.pubkey(), &k.market, good.clone(), hash, 256);
    i.accounts[1].is_signer = false;
    env.fails("create_market", &[i], &[], "AccountNotSigner");

    // The listing must name this deployment (`InvalidListing`), including its collateral mint.
    let other_mint = env.new_mint(DECIMALS);
    let edits: Vec<Box<dyn Fn(&mut eros_engine::ListingArgs)>> = vec![
        Box::new(move |l| l.token = other_mint),
        Box::new(|l| l.registry = Keypair::new().pubkey()),
        Box::new(|l| l.resolution_authority = Keypair::new().pubkey()),
        Box::new(|l| l.governance = Keypair::new().pubkey()),
    ];
    for edit in &edits {
        let mut l = good.clone();
        edit(&mut l);
        let h = listing_hash(&l);
        let i = env.ix_create_market(&reg.pubkey(), &k.market, l, h, 256);
        env.fails("create_market", &[i], &[&reg], "InvalidListing");
    }
    // A zero market id is invalid (its PDA is derived from the zero id).
    let mut l = good.clone();
    l.market_id = [0; 32];
    let h = listing_hash(&l);
    let i = env.ix_create_market(&reg.pubkey(), &market_pda(&[0; 32]), l, h, 256);
    env.fails("create_market", &[i], &[&reg], "InvalidListing");

    // The engine constructor's own checks run before a market id is taken.
    let mut l = good.clone();
    l.funding_enabled = 1;
    let h = listing_hash(&l);
    let i = env.ix_create_market(&reg.pubkey(), &k.market, l, h, 256);
    env.fails("create_market", &[i], &[&reg], "UnsafeInitialConfiguration");
    let mut l = good.clone();
    l.scheduled_t = l.listed_at + 3600; // under the listing horizon
    let h = listing_hash(&l);
    let i = env.ix_create_market(&reg.pubkey(), &k.market, l, h, 256);
    env.fails("create_market", &[i], &[&reg], "BadListing");

    // The hash the registry committed to must be this listing's (`ListingHashMismatch`): any
    // changed field changes it.
    let mut other = good.clone();
    other.rules_hash = [9; 32];
    let i = env.ix_create_market(
        &reg.pubkey(),
        &k.market,
        good.clone(),
        listing_hash(&other),
        256,
    );
    env.fails("create_market", &[i], &[&reg], "ListingHashMismatch");

    // The market account must be this id's PDA.
    let i = env.ix_create_market(
        &reg.pubkey(),
        &market_pda(&[8; 32]),
        good.clone(),
        hash,
        256,
    );
    env.fails("create_market", &[i], &[&reg], "ConstraintSeeds");

    // The book capacity is bounded (SD-05).
    for cap in [0, MIN_BOOK_CAPACITY - 1, MAX_BOOK_CAPACITY + 1] {
        let i = env.ix_create_market(&reg.pubkey(), &k.market, good.clone(), hash, cap);
        env.fails("create_market", &[i], &[&reg], "BadCapacity");
    }
    assert!(
        env.svm.get_account(&k.market).is_none(),
        "no partial market"
    );

    let i = env.ix_create_market(&reg.pubkey(), &k.market, good.clone(), hash, 256);
    env.ok("create_market", &[i], &[&reg]);
    let m: MarketAccount = env.zc(&k.market);
    assert_eq!(
        (m.market_id, m.listing_hash, m.book_capacity, m.status),
        (k.id, hash, 256, STATUS_CREATED)
    );
    // One market per id (`MarketExists`; the PDA already exists).
    env.next_slot();
    let i = env.ix_create_market(&reg.pubkey(), &k.market, good, hash, 256);
    env.fails("create_market", &[i], &[&reg], "AlreadyInUse");
}

#[test]
fn the_large_accounts_are_checked_then_the_engine_and_book_open() {
    let mut env = Env::new();
    env.init_global();
    let k = Env::new_market_keys(3);
    let cap = 128;
    let l = env.listing(k.id);
    let hash = listing_hash(&l);
    let reg = env.registry.insecure_clone();

    // Before the market exists its accounts cannot be initialised: the market address is an
    // empty system account, not a program account.
    let mut ixs = env.ix_create_market_accounts(&k, cap);
    ixs.push(env.ix_init_market_accounts(&k));
    let signers = keys(&k);
    env.fails(
        "init_market_accounts",
        &ixs,
        &refs(&signers),
        "AccountOwnedByWrongProgram",
    );

    let i = env.ix_create_market(&reg.pubkey(), &k.market, l, hash, cap);
    env.ok("create_market", &[i], &[&reg]);

    // A book sized for another capacity.
    let mut ixs = env.ix_create_market_accounts(&k, cap);
    ixs[0] = env.ix_create_big(&k.book, book_bytes(cap + 1));
    ixs.push(env.ix_init_market_accounts(&k));
    env.fails("init_market_accounts", &ixs, &refs(&signers), "BadAccount");
    // Swapped roles: the observation store passed as the reserve.
    let mut ixs = env.ix_create_market_accounts(&k, cap);
    let mut init = env.ix_init_market_accounts(&k);
    init.accounts.swap(6, 7);
    ixs.push(init);
    env.fails("init_market_accounts", &ixs, &refs(&signers), "BadAccount");
    // An account owned by another program.
    let mut ixs = env.ix_create_market_accounts(&k, cap);
    ixs[1] = anchor_lang::solana_program::system_instruction::create_account(
        &env.payer.pubkey(),
        &k.traders.pubkey(),
        env.svm.minimum_balance_for_rent_exemption(table_bytes(0)),
        table_bytes(0) as u64,
        &anchor_lang::solana_program::system_program::ID,
    );
    ixs.push(env.ix_init_market_accounts(&k));
    env.fails(
        "init_market_accounts",
        &ixs,
        &refs(&signers),
        "AccountOwnedByWrongProgram",
    );
    // The same account in two roles: Anchor marks a `zero` account during validation, so its
    // second role already sees it initialised (the handler's own `distinct` check is a second
    // line of defence).
    let mut ixs = env.ix_create_market_accounts(&k, cap);
    ixs.truncate(3);
    let mut init = env.ix_init_market_accounts(&k);
    init.accounts[7].pubkey = k.observations.pubkey();
    ixs.push(init);
    env.fails(
        "init_market_accounts",
        &ixs,
        &refs(&signers[..3]),
        "ConstraintZero",
    );
    assert_eq!(env.zc::<MarketAccount>(&k.market).status, STATUS_CREATED);

    let mut ixs = env.ix_create_market_accounts(&k, cap);
    ixs.push(env.ix_init_market_accounts(&k));
    let meta = env.ok("init_market_accounts", &ixs, &refs(&signers));

    // MarketDeployed(marketId, engine, vault, listingHash).
    let dep: Vec<MarketDeployed> = program_events(&meta);
    assert_eq!(dep.len(), 1);
    assert_eq!(
        (
            dep[0].market_id,
            dep[0].engine,
            dep[0].vault,
            dep[0].listing_hash
        ),
        (k.id, k.market, vault_pda(), hash)
    );
    // `_initBook(8)`: the EVM value, which fits a transaction after the CP06 CU optimisation
    // (SD-03b).
    let ev = engine_events(&meta);
    assert!(
        ev.contains(&EngineEvent::MaxFillsSet { max_fills: 8 }),
        "{ev:?}"
    );

    let m: MarketAccount = env.zc(&k.market);
    assert_eq!(
        (m.status, m.book, m.traders, m.observations, m.reserve),
        (
            STATUS_LIVE,
            k.book.pubkey(),
            k.traders.pubkey(),
            k.observations.pubkey(),
            k.reserve.pubkey()
        )
    );
    let e = env.engine(&k.market);
    assert_eq!(e.cfg.initialized, 1);
    assert_eq!(e.cfg.listing_hash, hash);
    assert_eq!(e.cfg.market_key, k.market.to_bytes());
    assert_eq!(e.price.profile, 1, "FastTestnet (SD-19)");
    assert_eq!(
        e.cfg.max_halvings, 8,
        "the measured halving cap (SD-03a, owner 2026-11-30)"
    );
    assert_eq!(e.acct.active, 0, "activation is a separate step");
    for (acct, want) in [
        (&k.book, k.market),
        (&k.traders, k.market),
        (&k.observations, k.market),
        (&k.reserve, k.market),
    ] {
        let d = env.data(&acct.pubkey());
        assert_eq!(&d[8..40], want.as_ref(), "header names its market");
    }
    let b: BookAccount = env.zc(&k.book.pubkey());
    assert_eq!(b.capacity, cap);
    let d = env.data(&k.book.pubkey());
    let hdr: eros_book::BookHeader = bytemuck::pod_read_unaligned(
        &d[HEADER_BYTES..HEADER_BYTES + std::mem::size_of::<eros_book::BookHeader>()],
    );
    assert_eq!((hdr.initialized, hdr.max_fills, hdr.len), (1, 8, 1));

    // Re-initialisation: the same accounts are no longer zero; fresh ones meet a live market.
    env.next_slot();
    let i = env.ix_init_market_accounts(&k);
    env.fails("init_market_accounts", &[i], &[], "ConstraintZero");
    let k2 = MarketKeys {
        id: k.id,
        market: k.market,
        book: Keypair::new(),
        traders: Keypair::new(),
        observations: Keypair::new(),
        reserve: Keypair::new(),
    };
    let mut ixs = env.ix_create_market_accounts(&k2, cap);
    ixs.push(env.ix_init_market_accounts(&k2));
    let s2 = keys(&k2);
    env.fails("init_market_accounts", &ixs, &refs(&s2), "MarketExists");
    assert_eq!(env.zc::<MarketAccount>(&k.market).book, k.book.pubkey());
}

fn keys(k: &MarketKeys) -> Vec<Keypair> {
    vec![
        k.book.insecure_clone(),
        k.traders.insecure_clone(),
        k.observations.insecure_clone(),
        k.reserve.insecure_clone(),
    ]
}

fn refs(v: &[Keypair]) -> Vec<&Keypair> {
    v.iter().collect()
}
