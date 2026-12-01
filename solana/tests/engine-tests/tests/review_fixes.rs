//! CP05 review fixes, each a workflow on the SBF build:
//! - D2: `claim` is `CollateralVault.claim`: `Unauthorized` while claims are closed (EVM
//!   `if (!engines[engine] || !claimsEnabled()) revert Unauthorized()`); `claim_trader` is
//!   `ClaimEscrow.claimTrader`: `BadState` (EVM `if (!claimsEnabled) revert BadState()`).
//! - D3: `redeemReserve(owner)` has no caller check on EVM; the escrow goes to `owner`.
//! - Item 5: `#[account(zero)]` does not require the large accounts to sign, so a front-runner
//!   could bind accounts the creator created in an earlier transaction. Only the creator may.
//! - Item 2: a keeper with no deposit (hence no vault account) can withdraw its fee.
mod support;

use solana_signer::Signer;
use support::*;

/// A seeded, activated 1x market with one funded trader, the index fed.
fn live(env: &mut Env) -> (MarketKeys, solana_keypair::Keypair, Pk) {
    env.init_global();
    let k = env.new_market(1, 64);
    let (lp, lp_t) = env.wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    let (a, a_t) = env.wallet(1_000);
    let ixs = [
        env.ix_deposit(&a.pubkey(), &a_t, 1_000 * USDC),
        env.ix_allocate(&a.pubkey(), &k, 1_000 * USDC),
    ];
    env.ok("deposit+allocate", &ixs, &[&a]);
    let t0 = env.now();
    env.feed(&k, t0, t0 + 60, Q / 2);
    (k, a, a_t)
}

#[test]
fn claims_before_they_open_fail_with_the_evm_errors() {
    let mut env = Env::new();
    let (k, a, a_t) = live(&mut env);
    let i = env.ix_claim(&a.pubkey(), &a_t, &k);
    env.fails("claim", &[i], &[], "Unauthorized");
    let mut i = env.ix_claim(&a.pubkey(), &a_t, &k);
    i.data = anchor_lang::InstructionData::data(&eros_engine::instruction::ClaimTrader {});
    env.fails("claim_trader", &[i], &[], "BadState");
}

#[test]
fn a_front_runner_cannot_bind_a_markets_precreated_accounts() {
    let mut env = Env::new();
    env.init_global();
    let k = Env::new_market_keys(4);
    let l = env.listing(k.id);
    let h = listing_hash(&l);
    let reg = env.registry.insecure_clone();
    let i = env.ix_create_market(&reg.pubkey(), &k.market, l, h, 64);
    env.ok("create_market", &[i], &[&reg]);
    // The creator (the harness payer) creates the large accounts in one transaction ...
    let ixs = env.ix_create_market_accounts(&k, 64);
    let signers = [
        k.book.insecure_clone(),
        k.traders.insecure_clone(),
        k.observations.insecure_clone(),
        k.reserve.insecure_clone(),
    ];
    let refs: Vec<_> = signers.iter().collect();
    env.ok("create accounts", &ixs, &refs);
    // ... and a front-runner, paying its own fee, tries to initialise the market with them:
    let front = kp();
    env.svm.airdrop(&front.pubkey(), 10_000_000_000).unwrap();
    // naming the creator without the creator's signature,
    let mut i = env.ix_init_market_accounts(&k);
    i.accounts[0].is_signer = false;
    let e = env
        .send_from(&front, &[i], &[])
        .expect_err("front-run with the creator unsigned");
    assert_eq!(err_name(&e), "AccountNotSigner");
    // or as the creator itself.
    let i = swap(
        env.ix_init_market_accounts(&k),
        0,
        front.pubkey(),
        Some(true),
    );
    let e = env
        .send_from(&front, &[i], &[&front])
        .expect_err("front-run as creator");
    assert_eq!(err_name(&e), "Unauthorized");
    assert_eq!(
        env.zc::<eros_engine::state::MarketAccount>(&k.market)
            .status,
        0
    );
    // The creator binds them.
    let i = env.ix_init_market_accounts(&k);
    env.ok("init_market_accounts", &[i], &[]);
    let m: eros_engine::state::MarketAccount = env.zc(&k.market);
    assert_eq!(
        (m.status, m.book, m.creator),
        (1, k.book.pubkey(), env.payer.pubkey())
    );
}

const DAY: i64 = 86_400;

/// A wallet and its token account.
type Wallet = (solana_keypair::Keypair, Pk);

/// A 1x market seeded by `lp`, traders `a` and `b` allocated, resolved YES and prepared: claims
/// are open. Returns (market, lp, a, b), each wallet with its token account.
fn settled(env: &mut Env) -> (MarketKeys, Wallet, Wallet, Wallet) {
    use eros_engine::instruction as ixn;
    env.init_global();
    let t0 = env.now();
    let t = t0 + DAY;
    let k = env.new_market_with(1, 64, |l| {
        l.scheduled_t = t as u64;
        l.deployment_cap_x = le(1);
        l.max_liq_lots_per_slot = 0;
    });
    let lp = env.wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.0.pubkey(), &lp.1, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.0.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp.0]);
    let (a, b) = (env.wallet(1_000), env.wallet(1_000));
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
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: 32 });
    env.ok("floor_sweep", &[i], &[]);
    env.advance(&k, t);
    let i = env.ix_keep(&k, ixn::MaterializeScheduledHalt {});
    env.ok("materialize_scheduled_halt", &[i], &[]);
    loop {
        let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: 8 });
        if returned(&env.ok("prepare_snapshot_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(&res.pubkey(), &k, ixn::Settle { outcome: 1 });
    env.ok("settle", &[i], &[&res]);
    loop {
        let i = env.ix_prepare_payout(&k, 8);
        if returned(&env.ok("prepare_payout_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(&k, ixn::FinishPreparation {});
    env.ok("finish_preparation", &[i], &[]);
    (k, lp, a, b)
}

/// The owner's claimable atoms in a market (`claimAtoms(engine, owner)`), by simulation.
fn claimable(env: &mut Env, k: &MarketKeys, owner: &Pk) -> u64 {
    let i = env.ix_keep(
        k,
        eros_engine::instruction::ViewClaimAtoms { owner: *owner },
    );
    let m = env.ok("view_claim_atoms", &[i], &[]);
    let d = returned(&m);
    assert!(d[8..].iter().all(|x| *x == 0));
    u64::from_le_bytes(d[..8].try_into().unwrap())
}

#[test]
fn both_claim_paths_pay_once_claims_are_open() {
    let mut env = Env::new();
    let (k, _lp, a, b) = settled(&mut env);
    // Nobody traded: each trader is owed exactly what it allocated.
    let i = env.ix_claim(&a.0.pubkey(), &a.1, &k);
    env.ok("claim", &[i], &[]);
    assert_eq!(env.token_balance(&a.1), 1_000 * USDC);
    let mut i = env.ix_claim(&b.0.pubkey(), &b.1, &k);
    i.data = anchor_lang::InstructionData::data(&eros_engine::instruction::ClaimTrader {});
    env.ok("claim_trader", &[i], &[]);
    assert_eq!(env.token_balance(&b.1), 1_000 * USDC);
    // A second claim of either kind finds nothing (`BadUnits`, EVM `if (atoms == 0) revert`).
    env.next_slot();
    let i = env.ix_claim(&a.0.pubkey(), &a.1, &k);
    env.fails("claim", &[i], &[], "BadUnits");
}

#[test]
fn anyone_may_redeem_a_holders_reserve_and_it_goes_to_the_holder() {
    let mut env = Env::new();
    let (k, lp, _a, _b) = settled(&mut env);
    let stranger = kp();
    env.svm.airdrop(&stranger.pubkey(), 10_000_000_000).unwrap();
    let stranger_t = env.token_account(&env.mint.clone(), &stranger.pubkey(), 0);
    // The notice still needs the holder's own signature.
    let mut i = env.ix_reserve(
        &lp.0.pubkey(),
        &k,
        eros_engine::instruction::ReserveNotice {},
    );
    i.accounts[0].is_signer = false;
    env.fails("reserve_notice", &[i], &[], "AccountNotSigner");
    let i = env.ix_reserve(
        &lp.0.pubkey(),
        &k,
        eros_engine::instruction::ReserveNotice {},
    );
    env.ok("reserve_notice", &[i], &[&lp.0]);
    env.set_time(env.now() + 7 * DAY);
    // The caller naming itself as the owner holds no shares: `Locked` (EVM `consume`).
    let i = env.ix_redeem(&stranger.pubkey(), &k);
    let e = env
        .send_from(&stranger, &[i], &[])
        .expect_err("a non-holder redeems");
    assert_eq!(err_name(&e), "Locked");
    // The stranger redeems the LP's reserve: the escrow is the LP's, never the caller's.
    let i = env.ix_redeem(&lp.0.pubkey(), &k);
    env.send_from(&stranger, &[i], &[])
        .expect("third-party redeem");
    assert_eq!(claimable(&mut env, &k, &lp.0.pubkey()), 10_000 * USDC);
    assert_eq!(claimable(&mut env, &k, &stranger.pubkey()), 0);
    // A token account of the caller cannot receive it; the LP's can, and only once.
    let i = env.ix_claim(&lp.0.pubkey(), &stranger_t, &k);
    env.fails("claim", &[i], &[], "ConstraintTokenOwner");
    let i = env.ix_claim(&lp.0.pubkey(), &lp.1, &k);
    env.ok("claim", &[i], &[]);
    assert_eq!(env.token_balance(&lp.1), 10_000 * USDC);
    assert_eq!(env.token_balance(&stranger_t), 0);
    env.next_slot();
    let i = env.ix_redeem(&lp.0.pubkey(), &k);
    env.fails("redeem_reserve", &[i], &[], "Locked");
}
