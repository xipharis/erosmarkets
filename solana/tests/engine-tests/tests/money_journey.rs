//! CP05 trader money journey on the SBF build: deposit → allocate → rest a quote → get filled
//! by a taker → cancel the remainder → release → withdraw. After every step the SPL balances
//! and the engine ledgers agree, and the atoms across wallets and the vault are constant.
//! Expected values are hand arithmetic: one lot is 0.001 claim, so 600 lots at 0.540 cost
//! 600 × 540 = 324,000 atoms; there are no fees (`BookRiskEngine` fee hooks are zero).
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::state::*;
use solana_signer::Signer;
use support::*;

fn row(env: &Env, k: &MarketKeys, id: u32) -> eros_risk::TraderRow {
    let d = env.data(&k.traders.pubkey());
    let off = HEADER_BYTES + (id as usize - 1) * ROW_BYTES;
    bytemuck::pod_read_unaligned(&d[off..off + ROW_BYTES])
}

fn cash_atoms_q(r: &eros_risk::TraderRow) -> eros_math::I256 {
    r.acct.value.cash_q.get()
}

struct Ledger {
    tokens: Vec<Pk>,
    owners: Vec<Pk>,
    total: u64,
}

fn check(env: &Env, l: &Ledger, k: &MarketKeys) {
    let vault = env.token_balance(&vault_token_pda());
    assert_eq!(
        u128::from(vault),
        env.recognized_atoms(),
        "tokens = recognized"
    );
    let free: u128 = l.owners.iter().map(|o| env.free_atoms(o)).sum();
    let market = words(bytemuck::cast(env.engine(&k.market).custody.market_atoms));
    assert_eq!(
        env.recognized_atoms(),
        free + market,
        "recognized = free + market"
    );
    // The engine's allocation equals the market's atoms (no fees, no claims yet).
    let alloc = env.engine(&k.market).acct.allocation_q.get();
    assert_eq!(
        alloc,
        eros_math::U256::from(market) * eros_math::U256::from(Q),
        "allocation_q"
    );
    let wallets: u64 = l.tokens.iter().map(|t| env.token_balance(t)).sum();
    assert_eq!(wallets + vault, l.total, "atoms conserved");
}

#[test]
fn deposit_allocate_trade_release_withdraw_conserves_atoms() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 256);
    let (lp, lp_t) = env.wallet(10_000);
    let (a, a_t) = env.wallet(1_000);
    let (b, b_t) = env.wallet(1_000);
    let l = Ledger {
        tokens: vec![lp_t, a_t, b_t],
        owners: vec![lp.pubkey(), a.pubkey(), b.pubkey()],
        total: 12_000 * USDC,
    };
    let i = env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC);
    env.ok("deposit", &[i], &[&lp]);
    let i = env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC);
    env.ok("allocate_reserve", &[i], &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    for (w, t) in [(&a, a_t), (&b, b_t)] {
        let ixs = [
            env.ix_deposit(&w.pubkey(), &t, 1_000 * USDC),
            env.ix_allocate(&w.pubkey(), &k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[w]);
    }
    check(&env, &l, &k);

    // The index: observations signed by the listing's index signer, every 10 s for a minute.
    let t0 = env.now();
    env.feed(&k, t0, t0 + 60, Q / 2);
    // A signature by anyone else is refused (`BadSignature`).
    let seq = env.engine(&k.market).price.source_last_sequence + 1;
    let o = env.observation(&k, seq, (t0 + 60) as u64, Q / 2);
    let imposter = solana_keypair::Keypair::new();
    let ixs = env.ix_observe(&k, o, &imposter);
    env.fails("submit_observation", &ixs, &[], "BadSignature");
    // The submission without its ed25519 instruction.
    let o = env.observation(&k, seq, (t0 + 60) as u64, Q / 2);
    let s = env.index_signer.insecure_clone();
    let ixs = env.ix_observe(&k, o, &s);
    env.fails(
        "submit_observation",
        &ixs[1..],
        &[],
        "BadSignatureInstruction",
    );

    // B rests an ask of 1000 lots at 0.540.
    let i = env.ix_place(&b.pubkey(), &k, place(2, false, 540, 1000));
    let m = env.ok("place_order (rest)", &[i], &[&b]);
    let ask = u32::from_le_bytes(returned(&m)[..4].try_into().unwrap());
    assert_ne!(ask, 0, "the quote rests");
    check(&env, &l, &k);

    // A takes 600 of it (IOC).
    let i = env.ix_place(&a.pubkey(), &k, place(1, true, 540, 600));
    let m = env.ok("place_order (take)", &[i], &[&a]);
    let fills: Vec<_> = engine_events(&m)
        .into_iter()
        .filter(|e| matches!(e, EngineEvent::Fill { .. }))
        .collect();
    assert_eq!(fills.len(), 1);
    assert!(
        matches!(fills[0], EngineEvent::Fill { maker_order, maker: 2, taker: 1, tick: 540, size: 600, .. } if maker_order == ask)
    );
    let (ra, rb) = (row(&env, &k, 1), row(&env, &k, 2));
    assert_eq!(
        (ra.acct.value.lots.get(), rb.acct.value.lots.get()),
        (600, -600)
    );
    let q = |atoms: i128| eros_math::I256::from(atoms) * eros_math::I256::from(Q as i128);
    assert_eq!(cash_atoms_q(&ra), q(1_000 * USDC as i128 - 324_000));
    assert_eq!(cash_atoms_q(&rb), q(1_000 * USDC as i128 + 324_000));
    check(&env, &l, &k);

    // B cancels the remaining 400.
    let i = env.ix_trade(
        &b.pubkey(),
        &k,
        eros_engine::instruction::Cancel { order_id: ask },
    );
    let m = env.ok("cancel", &[i], &[&b]);
    assert!(engine_events(&m)
        .iter()
        .any(|e| matches!(e, EngineEvent::OrderCancelled { id, size: 400, .. } if *id == ask)));
    // Nobody else can cancel B's orders: A's cancel of the same id fails.
    let i = env.ix_place(&b.pubkey(), &k, place(2, false, 545, 10));
    let m = env.ok("place_order (rest)", &[i], &[&b]);
    let other = u32::from_le_bytes(returned(&m)[..4].try_into().unwrap());
    let i = env.ix_trade(
        &a.pubkey(),
        &k,
        eros_engine::instruction::Cancel { order_id: other },
    );
    env.fails("cancel", &[i], &[&a], "NotOwner");
    let i = env.ix_trade(&b.pubkey(), &k, eros_engine::instruction::CancelAll {});
    env.ok("cancel_all", &[i], &[&b]);
    check(&env, &l, &k);

    // Both release 100 USDC and withdraw it.
    for (w, t) in [(&a, a_t), (&b, b_t)] {
        let i = env.ix_release(&w.pubkey(), &k, 100 * USDC);
        let m = env.ok("release", &[i], &[w]);
        assert!(engine_events(&m).contains(&EngineEvent::Released {
            market: k.market,
            owner: w.pubkey(),
            atoms: le(100 * u128::from(USDC)),
        }));
        assert_eq!(env.free_atoms(&w.pubkey()), 100 * u128::from(USDC));
        check(&env, &l, &k);
        let i = env.ix_withdraw(&w.pubkey(), &t, 100 * USDC);
        env.ok("withdraw", &[i], &[w]);
        assert_eq!(env.token_balance(&t), 100 * USDC);
        check(&env, &l, &k);
    }
    // Full backing (1x): a long needs E0 = c >= 0 and a short E1 = c - 1000 atoms per lot >= 0.
    // A holds 1000 USDC - 324,000 atoms - 100 USDC = 899,676,000 atoms and may release all of
    // it. B holds 1000 USDC + 324,000 - 100 USDC = 900,324,000 and owes 600,000 at YES, so it
    // may release 899,724,000 atoms and not one more.
    let i = env.ix_release(&b.pubkey(), &k, 899_724_001);
    env.fails("release", &[i], &[&b], "Rejected");
    let i = env.ix_release(&b.pubkey(), &k, 899_724_000);
    env.ok("release", &[i], &[&b]);
    let i = env.ix_release(&a.pubkey(), &k, 899_676_001);
    env.fails("release", &[i], &[&a], "Rejected");
    let i = env.ix_release(&a.pubkey(), &k, 899_676_000);
    env.ok("release", &[i], &[&a]);
    assert_eq!(env.free_atoms(&a.pubkey()), 899_676_000);
    assert_eq!(env.free_atoms(&b.pubkey()), 899_724_000);
    assert_eq!(cash_atoms_q(&row(&env, &k, 1)), eros_math::I256::ZERO);
    assert_eq!(cash_atoms_q(&row(&env, &k, 2)), q(600_000));
    check(&env, &l, &k);
}
