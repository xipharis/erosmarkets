//! The risk engine and book together on a leveraged (calibrated 5x) market with four funded
//! traders and a reserve seed, as the CP04 lifecycle test boots it. Random places, cancels,
//! top-ups, index/perp observations, time steps, rollovers and liquidations run as instructions
//! (a failed one is rolled back, as a failed transaction). After every step the vault's custody
//! identity in Q and INV-03 (token balance >= recognized atoms) must hold (`custody_check`), and
//! nothing may panic.
#![no_main]
#![allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]

#[path = "../../crates/eros-risk/tests/support/mod.rs"]
mod support;

use eros_book::OrderKind;
use eros_math::pricing::PricingProfile;
use eros_risk::pod::U256s;
use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;
use support::*;

const T0: u64 = 1_000_000;
const END1: u64 = 1_000_800;
const T: u64 = END1 + 48 * 3600;
const INDEX: u128 = Q / 2;

/// The CP04 leveraged lifecycle's market just after the 5x epoch opens, before any trade.
fn booted() -> Sim {
    let mut s = Sim::new(8, T0);
    s.m.price.profile = PricingProfile::FastTestnet as u8;
    let mut l = listing(T0);
    l.scheduled_t = T;
    l.deployment_cap_x = U256s::of(u(5));
    l.funding_enabled = 1;
    s.run(|e| {
        e.init_storage(&addr(TREASURY), T, true)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.m.cfg.market_key = MARKET;
        e.init_market(&l, &profile(5, true))
    })
    .unwrap();
    s.custody();
    s.deposit_and_allocate(&addr(LP), 100_000_000_000);
    s.run(|e| e.on_reserve_allocate(&addr(LP), u(100_000_000_000)))
        .unwrap();
    for (k, usdc) in [1_000u128, 1_000, 1_000_000, 1_000_000].iter().enumerate() {
        let w = trader(k as u64 + 1);
        s.deposit_and_allocate(&w, usdc * 1_000_000);
        s.run(|e| e.on_allocate(&w, u(usdc * 1_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.feed(T0, T0 + 60, INDEX, 520 * Q / 1000);
    s.run(|e| e.activate_pricing_core()).unwrap();
    s.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
        .unwrap();
    s.feed(T0 + 70, END1, INDEX, 520 * Q / 1000);
    s.host.now = END1;
    s.roll();
    s.feed(END1 + 10, END1 + 120, INDEX, 520 * Q / 1000);
    s.take_events();
    s
}

static BOOTED: OnceLock<Sim> = OnceLock::new();

fuzz_target!(|data: &[u8]| {
    let mut s = BOOTED.get_or_init(booted).clone();
    let mut ids: Vec<u32> = Vec::new();
    let mut index = INDEX;
    for op in data.chunks_exact(6) {
        let who = trader(u64::from(op[1] % 4) + 1);
        match op[0] % 8 {
            0..=2 => {
                let kind =
                    [OrderKind::Limit, OrderKind::Ioc, OrderKind::PostOnly][usize::from(op[2] % 3)];
                let mut p = order(
                    kind,
                    op[2] & 0x80 != 0,
                    480 + u16::from(op[3] % 80),
                    1 + u64::from(u16::from_le_bytes([op[4], op[5]])) * 1_000,
                );
                p.reduce_only = op[3] & 0x80 != 0;
                if let Ok(id) = s.place(&who, p) {
                    ids.push(id);
                }
            }
            3 => {
                let id = if ids.is_empty() {
                    0
                } else {
                    ids[usize::from(op[2]) % ids.len()]
                };
                let _ = if op[3] & 1 == 0 {
                    s.cancel(&who, id)
                } else {
                    s.cancel_all(&who)
                };
            }
            4 => {
                // One observation pair 1..64 s later; the index moves by up to ±0.032 a step.
                let t = s.host.now + 1 + u64::from(op[2] % 64);
                let step = u128::from(op[3] % 33) * Q / 1000;
                index = if op[4] & 1 == 0 {
                    index.saturating_add(step).min(950 * Q / 1000)
                } else {
                    index.saturating_sub(step).max(50 * Q / 1000)
                };
                s.host.now = t;
                s.host.slot += 1;
                let o = index_obs(s.m.price.source_last_sequence + 1, t, index);
                let _ =
                    s.run(|e| e.submit_observation(&o, &addr(SIGNER), e.observation_digest(&o)));
                let perp = index + u128::from(op[5] % 21) * Q / 1000;
                let _ = s.run(|e| e.record_perp(t, u(perp - CENT), u(perp + CENT), u(500), u(500)));
            }
            5 => {
                if s.run(|e| e.begin_rollover()).is_ok() {
                    for _ in 0..64 {
                        if !matches!(s.run(|e| e.roll_page(32)), Ok(false)) {
                            break;
                        }
                    }
                    let _ = s.run(|e| e.finish_rollover());
                }
            }
            6 => {
                let id = s.run(|e| e.trader_of(&who)).unwrap_or(0);
                let partner = s
                    .run(|e| e.trader_of(&trader(u64::from(op[3] % 4) + 1)))
                    .unwrap_or(0);
                let _ = s.liquidate(
                    &addr(KEEPER),
                    id,
                    1 + u64::from(op[2]) * 1_000_000,
                    3,
                    if op[4] & 1 == 0 { 0 } else { partner },
                );
            }
            _ => {
                let atoms = 1 + u128::from(u16::from_le_bytes([op[2], op[3]])) * 1_000;
                s.deposit_and_allocate(&who, atoms);
                if s.run(|e| e.on_allocate(&who, u(atoms)).map(|_| ()))
                    .is_err()
                {
                    // The engine refused the allocation: undo the test-side move into the market.
                    let c = s.host.custody.as_mut().unwrap();
                    eros_risk::collateral::credit_free(c.user(&who), u(atoms)).unwrap();
                    let m = &mut s.m.custody.market_atoms;
                    m.set(m.get() - u(atoms));
                }
            }
        }
        s.take_events();
        s.custody_check();
    }
});
