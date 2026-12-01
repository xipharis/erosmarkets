//! CP04g audit regressions (contracts/test/audit/findings), ported with their scenarios and
//! expected values:
//! - A-F01: allocations made before activation can still exit after T.
//! - A-F02: premium = ceil(exact cumulative) - posted. A kernel property, covered by
//!   `eros-math` `premium_cumulative_matches_reference_exactly` on the same 32 vectors.
//! - A-F03: protocol fees stay separately classified (vault fee escrow), never folded into the
//!   reserve treasury dust.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_math::types::ClearingPhase;
use eros_risk::collateral;
use eros_risk::pod::U256s;
use eros_risk::sampler::EngineSettings;
use support::*;

const T0: u64 = 1_000_000;
const USDC: u128 = 1_000_000;

/// `CombinedBase._deploy(1, seed)` without activation: a 1x listing, the LP seed, then trader 1.
fn unactivated(seed_usdc: u128, trader_usdc: u128) -> Sim {
    let mut s = Sim::new(4, T0);
    let mut l = listing(T0);
    l.deployment_cap_x = U256s::of(u(1));
    l.max_liq_lots_per_slot = 0;
    s.run(|e| e.init_engine(&addr(TREASURY), &l, &EngineSettings::default()))
        .unwrap();
    s.custody();
    s.deposit_and_allocate(&addr(LP), seed_usdc * USDC);
    s.run(|e| e.on_reserve_allocate(&addr(LP), u(seed_usdc * USDC)))
        .unwrap();
    s.deposit_and_allocate(&trader(1), trader_usdc * USDC);
    s.run(|e| e.on_allocate(&trader(1), u(trader_usdc * USDC)).map(|_| ()))
        .unwrap();
    s
}

#[test]
fn af01_pre_activation_allocations_can_exit_after_t() {
    let mut s = unactivated(1000, 100);
    s.run(|e| e.rv_notice(&addr(LP))).unwrap();
    assert_eq!(s.m.acct.active, 0);
    s.custody_check();
    let t = s.m.acct.scheduled_t;
    s.host.now = t + 3 * 86_400;
    s.run(|e| e.materialize_scheduled_halt()).unwrap();
    let h = &s.m.res;
    assert_eq!((h.halted, h.economic_halt_at, h.accrual_cutoff), (1, t, t));
    assert_eq!(s.m.acct.accrual_cutoff, t);
    assert_eq!((h.oi_halt_lots.get(), h.frozen_account_count), (u(0), 1));
    // `oracle.finalize(2)` is the oracle's NO, i.e. `settle(0)`.
    assert!(s.run(|e| e.settle(&addr(ORACLE), 0)).unwrap());
    assert_eq!(s.m.acct.claims_enabled, 0);
    assert!(s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done);
    assert!(!s.run(|e| e.prepare_payout_chunk(1)).unwrap().done);
    assert!(s.run(|e| e.prepare_payout_chunk(1)).unwrap().done);
    assert!(s.run(|e| e.finish_preparation()).unwrap());
    assert_eq!(s.rows[0].settle.trader_atoms.get(), u(100 * USDC));
    assert_eq!(s.m.settle.reserve_residual_q.get(), u(1000 * USDC * Q));
    assert_eq!(
        s.run(|e| e.claim_trader(&trader(1))).unwrap(),
        u(100 * USDC)
    );
    assert_eq!(
        s.run(|e| e.redeem_reserve(&addr(LP))).unwrap(),
        u(1000 * USDC)
    );
    assert_eq!(
        s.run(|e| e.claim_trader(&addr(LP))).unwrap(),
        u(1000 * USDC)
    );
    let market_atoms = s.m.custody.market_atoms.get();
    let c = s.custody();
    assert_eq!(
        (
            market_atoms,
            c.vault.recognized_atoms.get(),
            c.token_balance
        ),
        (u(0), u(0), u(0))
    );
    assert_eq!(s.m.acct.allocation_q.get(), u(0));
    assert_eq!(s.run(|e| Ok(e.phase())).unwrap(), ClearingPhase::Complete);
    assert_eq!(s.m.acct.active, 0);
}

#[test]
fn af03_protocol_fee_stays_separately_classified() {
    // Reserve 100,000 USDC; alice 120 USDC, bob 100 USDC; a trade carrying 2 atoms of fees.
    let mut s = Sim::new(4, 86_400);
    s.run(|e| e.init_storage(&addr(TREASURY), 86_400 + 10 * 86_400, false, false))
        .unwrap();
    s.custody();
    let (alice, bob) = (addr(0xA11CE), addr(0xB0B));
    for (w, usdc, reserve) in [
        (addr(LP), 100_000u128, true),
        (alice, 120, false),
        (bob, 100, false),
    ] {
        s.deposit_and_allocate(&w, usdc * USDC);
        s.run(|e| {
            let q = u(usdc * USDC * Q);
            e.m.acct.allocation_q.set(e.m.acct.allocation_q.get() + q);
            if reserve {
                e.m.acct
                    .reserve
                    .cash_q
                    .set(e.m.acct.reserve.cash_q.get() + q.as_i256());
                return e.rv_mint_seed(&w, u(usdc * USDC));
            }
            let r = e.register(&w)?;
            e.acct_mut(r).value.cash_q.set(q.as_i256());
            e.replace_deficits(r)
        })
        .unwrap();
    }
    s.run(|e| {
        e.m.acct.active = 1;
        let base = e.m.acct.reserve.cash_q.get().as_u256();
        e.m.acct.reserve_cap_base_q.set(base);
        e.rv_activate()?;
        e.open_epoch(i(0), Default::default(), u64::MAX / 2)
    })
    .unwrap();
    // `h.trade(alice, bob, 1_000_000, 600, 1.5e18, 0.5e18)`: 2 atoms of protocol fee in Q.
    s.run(|e| e.post_pair(0, 1, 1_000_000, 600, u(3 * Q / 2), u(Q / 2)))
        .unwrap();
    assert_eq!(s.m.acct.protocol_fee_q.get(), u(2 * Q));
    s.run(|e| e.freeze(86_400, u64::MAX / 2).map(|_| ()))
        .unwrap();
    s.run(|e| e.accept_settlement_price(u(0), [1; 32]).map(|_| ()))
        .unwrap();
    while s.m.settle.snapshot_complete == 0 {
        s.run(|e| e.snapshot_page(32).map(|_| ())).unwrap();
    }
    while s.m.settle.payout_scan_complete == 0 {
        s.run(|e| e.scan_payout_page(32).map(|_| ())).unwrap();
    }
    while s.m.settle.payouts_allocated == 0 {
        s.run(|e| e.allocate_payout_page(32).map(|_| ())).unwrap();
    }
    let reserve_dust_q = s.m.settle.reserve_residual_q.get() % u(Q);
    while s.m.acct.claims_enabled == 0 {
        s.run(|e| e.prepare_reserve_page(32).map(|_| ())).unwrap();
    }
    // The reserve's treasury escrow holds only reserve dust; the protocol fee is the
    // beneficiary's own liability in the vault's global fee escrow (A-I01).
    assert_eq!(
        s.m.settle.treasury_q.get(),
        reserve_dust_q,
        "protocol fee folded into reserve dust"
    );
    assert_eq!(
        s.custody().users[&addr(TREASURY)].fee_escrow_q.get(),
        u(2 * Q)
    );
    assert_eq!(s.m.acct.reclassified_protocol_fee_q.get(), u(2 * Q));
    assert_eq!(s.m.acct.protocol_fee_q.get(), u(0));
    let c = s.custody();
    let mut v = c.vault;
    let mut tr = c.users[&addr(TREASURY)];
    assert_eq!(
        collateral::pay_fees(&mut v, &mut tr, &mut |_| {}).unwrap(),
        u(2)
    );
    assert_eq!((tr.fee_escrow_q.get(), tr.free_atoms.get()), (u(0), u(2)));
    assert_eq!(s.m.settle.treasury_q.get(), reserve_dust_q);
}
