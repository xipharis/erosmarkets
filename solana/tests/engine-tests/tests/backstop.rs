//! `BackstopPool.fund(engine, atoms)`: only the backstop allocator funds; the tokens move into
//! the pool's token account (owned by the pool PDA, not the collateral vault) and are earmarked
//! to one market irrevocably. They are not recognized cover: the collateral vault's ledger and
//! the market's custody do not move. Earmarks accumulate per market and stay separate.
mod support;

use eros_engine::state::*;
use solana_signer::Signer;
use support::ops::*;
use support::*;

fn earmark(env: &Env, k: &MarketKeys) -> (u128, u128) {
    let l: BackstopLedger = env.zc(&backstop_ledger_pda(&k.market));
    assert_eq!(l.market, k.market);
    (words(l.earmarked_atoms), words(l.spent_atoms))
}

#[test]
fn only_the_allocator_funds_and_each_markets_earmark_is_separate() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 64);
    let d = env.new_market(2, 64);
    // `global_args` names governance as the backstop allocator.
    let alloc = env.governance.insecure_clone();
    let mint = env.mint;
    let alloc_t = env.token_account(&mint, &alloc.pubkey(), 5_000 * USDC);
    let (stranger, stranger_t) = env.wallet(5_000);
    let foreign_mint = env.new_mint(DECIMALS);
    let foreign = env.token_account(&foreign_mint, &alloc.pubkey(), 5_000 * USDC);
    let recognized = env.recognized_atoms();
    let custody = |env: &Env, k: &MarketKeys| env.engine(&k.market).custody;
    let (ck, cd) = (custody(&env, &k), custody(&env, &d));

    // `msg.sender != allocator`.
    let i = env.ix_backstop_fund(&stranger.pubkey(), &stranger_t, &k, USDC);
    env.fails("backstop_fund", &[i], &[&stranger], "Unauthorized");
    // Unsigned, a foreign-mint source, someone else's tokens, a wrong ledger PDA.
    let mut i = env.ix_backstop_fund(&alloc.pubkey(), &alloc_t, &k, USDC);
    i.accounts[0].is_signer = false;
    env.fails("backstop_fund", &[i], &[], "AccountNotSigner");
    let i = env.ix_backstop_fund(&alloc.pubkey(), &foreign, &k, USDC);
    env.fails("backstop_fund", &[i], &[&alloc], "ConstraintTokenMint");
    let i = env.ix_backstop_fund(&alloc.pubkey(), &stranger_t, &k, USDC);
    env.fails("backstop_fund", &[i], &[&alloc], "ConstraintTokenOwner");
    let mut i = env.ix_backstop_fund(&alloc.pubkey(), &alloc_t, &k, USDC);
    i.accounts[3].pubkey = backstop_ledger_pda(&d.market);
    env.fails("backstop_fund", &[i], &[&alloc], "ConstraintSeeds");
    assert!(
        env.svm.get_account(&backstop_token_pda()).is_none(),
        "nothing was created"
    );

    // Fund market k twice and market d once.
    for (m, atoms) in [(&k, 1_000 * USDC), (&d, 250 * USDC), (&k, 500 * USDC)] {
        let i = env.ix_backstop_fund(&alloc.pubkey(), &alloc_t, m, atoms);
        env.ok("backstop_fund", &[i], &[&alloc]);
        env.next_slot();
    }
    assert_eq!(earmark(&env, &k), (u128::from(1_500 * USDC), 0));
    assert_eq!(earmark(&env, &d), (u128::from(250 * USDC), 0));
    assert_eq!(env.token_balance(&backstop_token_pda()), 1_750 * USDC);
    assert_eq!(env.token_balance(&alloc_t), 3_250 * USDC);
    let pool =
        anchor_spl::token::spl_token::state::Account::unpack(&env.data(&backstop_token_pda()))
            .unwrap();
    assert_eq!((pool.owner, pool.mint), (backstop_pda(), mint));
    // Not cover: the vault's recognized atoms and both markets' custody are unchanged.
    assert_eq!(env.recognized_atoms(), recognized);
    assert_eq!(env.token_balance(&vault_token_pda()) as u128, recognized);
    assert!(custody(&env, &k) == ck && custody(&env, &d) == cd);

    // More than the allocator holds fails as a whole.
    let i = env.ix_backstop_fund(&alloc.pubkey(), &alloc_t, &k, 3_250 * USDC + 1);
    assert!(env.send("backstop_fund", &[i], &[&alloc]).is_err());
    assert_eq!(earmark(&env, &k), (u128::from(1_500 * USDC), 0));
}

use solana_program_pack::Pack;
