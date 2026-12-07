//! CP04g gate equivalence, engine gates G3 and G5 (contracts/test/gates), on the `CombinedBase`
//! fixture: 1x–5x listing, `RiskFixture.profile(cap, true)` from the start, premium load 1e18,
//! funding feature as listed, the Production pricing profile, and direct index/PERP samples
//! (`CombinedEngine.feed`). The EVM mock book's `rest`/`place` are real `eros-book` POST_ONLY and
//! IOC orders here. Assertions and expected values are the Solidity tests'.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

mod support;

use eros_book::OrderKind;
use eros_math::liquidation::LiqResult;
use eros_math::margin::{self, Status};
use eros_math::pricing::PricingProfile;
use eros_math::types::PricingMode;
use eros_math::U256;
use eros_risk::config::ParamsView;
use eros_risk::liquidation::{LiquidationResult, FLOOR_RECONCILED, FLOOR_SWEEPING};
use eros_risk::pod::U256s;
use eros_risk::RiskError;
use support::*;

const L0: u64 = 1_000_000;
const T: u64 = L0 + 29 * 86_400 + 12 * 3600;
const USDC: u128 = 1_000_000 * Q;

struct G {
    s: Sim,
    last_feed: u64,
}

/// `CombinedBase._deploy(cap, seed)` + `_traders(usdc)` + `_activate()`.
fn deploy(cap: u128, seed_usdc: u128, usdc: &[u128]) -> G {
    let mut s = Sim::new(64, L0);
    s.m.price.profile = PricingProfile::Production as u8;
    let mut l = listing(L0);
    l.scheduled_t = T;
    l.deployment_cap_x = U256s::of(u(cap));
    l.funding_enabled = 1; // `ListingFixture.make`: fundingEnabled = true
    s.run(|e| {
        e.init_storage(&addr(TREASURY), T, l.funding_enabled == 1)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.m.cfg.market_key = MARKET;
        e.init_market(&l, &profile(cap, true))
    })
    .unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.custody();
    s.deposit_and_allocate(&addr(LP), seed_usdc * 1_000_000);
    s.run(|e| e.on_reserve_allocate(&addr(LP), u(seed_usdc * 1_000_000)))
        .unwrap();
    for (k, x) in usdc.iter().enumerate() {
        let w = trader(k as u64 + 1);
        s.deposit_and_allocate(&w, x * 1_000_000);
        s.run(|e| e.on_allocate(&w, u(x * 1_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    G {
        s,
        last_feed: L0 - 1000,
    }
}

impl G {
    /// `CombinedEngine.feed(from, to, idx, bid, ask)`: samples every 10 s.
    fn feed(&mut self, from: u64, to: u64, idx: u128, perp: bool) {
        self.s
            .run(|e| {
                let mut t = from;
                while t <= to {
                    e.on_index_observation(t, u(idx), true)?;
                    if perp {
                        e.record_perp(t, u(idx - CENT), u(idx + CENT), u(1_000_000), u(1_000_000))?;
                    }
                    t += 10;
                }
                Ok(())
            })
            .unwrap();
    }

    /// `_keep(to, idx, perp)`.
    fn keep(&mut self, to: u64, idx: u128, perp: bool) {
        self.s.host.now = to;
        self.feed(to - 990, to, idx, perp);
    }

    /// G5 `_advance(to, idx)`.
    fn advance(&mut self, to: u64, idx: u128) {
        let from = if to > 990 && to - 990 > self.last_feed + 10 {
            to - 990
        } else {
            self.last_feed + 10
        };
        self.s.host.now = to;
        self.feed(from, to, idx, true);
        self.last_feed = to - ((to - from) % 10);
        if self.s.host.now >= self.s.m.acct.epoch.end {
            self.s.roll();
        }
    }

    /// G5 `_walk(from, to)` in 0.05 steps every 20 minutes.
    fn walk(&mut self, from: u128, to: u128) {
        let mut p = from;
        while p != to {
            p = if p > to {
                if p - to > 5 * CENT {
                    p - 5 * CENT
                } else {
                    to
                }
            } else if to - p > 5 * CENT {
                p + 5 * CENT
            } else {
                to
            };
            let now = self.s.host.now;
            self.advance(now + 1200, p);
        }
        let now = self.s.host.now;
        self.advance(now + 1200, to);
    }

    /// `e.rest(owner, side, tick, lots)`.
    fn rest(&mut self, k: u64, buy: bool, tick: u16, lots: u64) {
        let id = self
            .s
            .place(&trader(k), order(OrderKind::PostOnly, buy, tick, lots))
            .unwrap();
        assert_ne!(id, 0, "rest admitted");
    }

    /// `e.place(_ioc(k, side, limit, lots)).filledLots`.
    fn ioc(&mut self, k: u64, buy: bool, tick: u16, lots: u64) -> i128 {
        let before = self.lots(k);
        self.s
            .place(&trader(k), order(OrderKind::Ioc, buy, tick, lots))
            .unwrap();
        (self.lots(k) - before).abs()
    }

    fn lots(&self, k: u64) -> i128 {
        self.s.rows[k as usize - 1].acct.value.lots.get()
    }

    fn cash(&self, k: u64) -> i128 {
        self.s.rows[k as usize - 1]
            .acct
            .value
            .cash_q
            .get()
            .as_i128()
    }

    fn status(&mut self, k: u32) -> Status {
        self.s.run(|e| e.preview_account(k)).unwrap().status
    }

    fn liq(&mut self, k: u32, max_lots: u64, exam: u16, partner: u32) -> LiquidationResult {
        self.s
            .liquidate(&addr(KEEPER), k, max_lots, exam, partner)
            .unwrap()
    }

    /// `_assertInvariants`: INV-01..04 on the ledger, custody and coverage.
    fn invariants(&mut self) {
        let s = &mut self.s;
        let n = s.m.acct.participant_count as usize;
        let (mut lots, mut cash) = (s.m.acct.reserve.lots.get(), s.m.acct.reserve.cash_q.get());
        for r in &s.rows[..n] {
            lots += r.acct.value.lots.get();
            cash += r.acct.value.cash_q.get();
        }
        assert_eq!(lots, 0, "INV-01 net position");
        let fees = s.m.acct.protocol_fee_q.get() + s.m.acct.keeper_payable_q.get();
        assert_eq!(
            cash + fees.as_i256() + s.m.acct.funding_clearing_q.get(),
            s.m.acct.allocation_q.get().as_i256(),
            "INV-02"
        );
        let alloc = s.m.acct.allocation_q.get();
        let mc = s.m.custody;
        assert_eq!(
            mc.market_atoms.get() * u(Q) - mc.market_debit_q.get(),
            alloc,
            "market atoms"
        );
        s.custody_check();
        let (s0, s1) = s.run(|e| e.coverage_slacks()).unwrap();
        assert!(s0 >= i(0) && s1 >= i(0), "INV-04");
    }
}

// ------------------------------------------------------------------------------ G3

fn g3() -> G {
    let mut g = deploy(5, 100_000, &[120, 400, 10, 400]);
    g.keep(L0 + 600, 6 * Q / 10, false);
    g
}

#[test]
fn g3_allocation_visible_to_both_lanes() {
    let mut g = g3();
    assert_eq!(
        g.s.m.custody.market_atoms.get(),
        u((100_000 + 120 + 400 + 10 + 400) * 1_000_000)
    );
    let p = g.s.run(|e| e.preview_account(1)).unwrap();
    assert_eq!(p.cash_q.as_i128(), g.cash(1));
    assert_eq!(p.cash_q, i(120 * USDC as i128));
    assert_eq!(p.position_lots, i(0));
    g.invariants();
}

#[test]
fn g3_context_cutoffs_and_versions_agree() {
    let mut g = g3();
    let a = g.s.run(|e| e.checked_context()).unwrap();
    let b = g.s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(a.at, L0 + 600);
    assert_eq!(a.at, b.economic_time);
    assert_eq!(a.version, b.risk_version);
    assert_eq!(a.mark_available, b.mark_ok);
    assert_eq!(b.pricing_mode, PricingMode::Bootstrap);
}

#[test]
fn g3_bootstrap_startup_path() {
    let mut g = g3();
    g.rest(2, false, 600, 1000);
    assert_eq!(g.ioc(3, true, 600, 1000), 1000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 0);
    assert_eq!(g.lots(3), 1000);
    assert_eq!(g.cash(3), 10 * USDC as i128 - 600_000 * Q as i128);
    g.invariants();
}

#[test]
fn g3_guarded_release_bootstrap() {
    let mut g = g3();
    // Missing normal mark: only an exactly backed result may release.
    g.s.run(|e| e.release(&trader(3), u(10_000_000))).unwrap();
    assert_eq!(
        g.s.custody().users[&trader(3)].free_atoms.get(),
        u(10_000_000)
    );
    g.invariants();
}

/// `previewAccount.usableReleaseAtoms` on Solana (SD-46): the release search run as the read adapter runs it, a few
/// steps per view call, each call resuming from the bracket the last one returned.
fn usable_release(g: &mut G, trader: u32) -> U256 {
    let (mut lo, mut hi) = (u(0), U256::MAX);
    loop {
        (lo, hi) =
            g.s.run(|e| e.usable_release_steps(trader, lo, hi, 3))
                .unwrap();
        if lo == hi {
            return lo;
        }
    }
}

#[test]
fn g3_guarded_release_cannot_bypass_risk_decision() {
    let mut g = g3();
    g.keep(L0 + 12 * 3600, 6 * Q / 10, true);
    g.s.roll();
    g.rest(4, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    // Alice at exactly IM: the decision rejects any release.
    assert_eq!(usable_release(&mut g, 1), u(0));
    assert_eq!(
        g.s.run(|e| e.release(&trader(1), u(1))),
        Err(RiskError::Rejected)
    );
    // Bob (short, fully backed at 1000 cash) may release down to his short IM.
    let usable = usable_release(&mut g, 4);
    assert!(usable > u(0));
    assert_eq!(
        g.s.run(|e| e.release(&trader(4), usable + u(1))),
        Err(RiskError::Rejected)
    );
    g.s.run(|e| e.release(&trader(4), usable)).unwrap();
    assert_eq!(g.cash(4), 1000 * USDC as i128 - (usable * u(Q)).as_i128());
    // Margin from the stored values matches the kernel on the same account.
    let now = g.s.host.now;
    let m = margin::side_margin(
        u(1_000_000),
        false,
        u(6 * Q / 10),
        u(u128::from(T - now)),
        u(u128::from(now)),
        &ParamsView::of(&profile(5, true)).get(),
    )
    .unwrap();
    let after = g.s.run(|e| e.preview_account(4)).unwrap();
    assert_eq!(after.im_q, m.im_q);
    assert!(after.mark_equity_q >= m.im_q.as_i256());
    g.invariants();
}

// ------------------------------------------------------------------------------ G5

fn g5(usdc: &[u128]) -> G {
    let mut g = deploy(5, 100_000, usdc);
    g.advance(L0 + 12 * 3600, 6 * Q / 10);
    assert_eq!(
        g.s.run(|e| e.pricing_context()).unwrap().pricing_mode,
        PricingMode::NormalPricing
    );
    g
}

#[test]
fn g5_book_close_needs_more_work_keeper_fees() {
    let mut g = g5(&[120, 400, 1000]);
    g.rest(2, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    g.walk(6 * Q / 10, 52 * CENT);
    assert_eq!(g.status(1), Status::BelowMm);
    g.rest(3, true, 510, 1_000_000);
    let rc0 = g.s.m.acct.reserve.cash_q.get();
    // Tiny caller budget: partial close, NEEDS_MORE_WORK, never a positive-equity takeover.
    let r = g.liq(1, 10, 8, 0);
    assert_eq!(r.result, LiqResult::NeedsMoreWork);
    assert_eq!(r.book_lots, 10);
    assert_eq!(g.lots(1), 1_000_000 - 10);
    assert_eq!(
        g.s.host.keeper_q[&addr(KEEPER)],
        u(5 * Q),
        "half of 10 atoms to the keeper"
    );
    let rc1 = g.s.m.acct.reserve.cash_q.get();
    assert!(
        rc1 - rc0 >= i(5 * Q as i128),
        "other half (plus premium) to the reserve"
    );
    assert_eq!(g.s.m.acct.keeper_payable_q.get(), u(5 * Q));
    g.invariants();
    // A real close reduces the position; still no takeover.
    // The EVM gate passes 64 examinations to the mock book; the real book (and the production
    // engine, maxFills = 8) rejects a forced IOC above its bound with BadMaxFills.
    assert!(g.s.liquidate(&addr(KEEPER), 1, 1_000_000, 64, 0).is_err());
    let r = g.liq(1, 1_000_000, 8, 0);
    assert!(r.book_lots > 0);
    assert_ne!(r.result, LiqResult::TakeoverAuthorized);
    assert!(g.lots(1) < 1_000_000 - 10);
    assert!(g.s.run(|e| e.preview_account(1)).unwrap().mark_equity_q > i(0));
    g.invariants();
    // The keeper withdraws whole atoms only; the fraction stays a liability.
    let kq = g.s.host.keeper_q[&addr(KEEPER)];
    let atoms = g.s.run(|e| e.withdraw_keeper(&addr(KEEPER))).unwrap();
    assert_eq!(atoms, kq / u(Q));
    assert_eq!(g.s.host.keeper_q[&addr(KEEPER)], kq % u(Q));
    g.invariants();
}

#[test]
fn g5_pair_reduction_both_sides_eligible() {
    let mut g = g5(&[250, 800, 1000, 220]);
    g.rest(2, false, 600, 2_000_000);
    assert_eq!(g.ioc(1, true, 600, 2_000_000), 2_000_000); // Alice long 2000 @ .60
    g.walk(6 * Q / 10, Q / 2);
    g.rest(3, true, 500, 2_000_000);
    assert_eq!(g.ioc(4, false, 500, 2_000_000), 2_000_000); // Dave short 2000 @ .50
    g.walk(Q / 2, 5425 * Q / 10_000); // both below MM
    assert_eq!(g.status(1), Status::BelowMm, "target eligible");
    assert_eq!(g.status(4), Status::BelowMm, "partner eligible");
    let k0 =
        g.s.host
            .keeper_q
            .get(&addr(KEEPER))
            .copied()
            .unwrap_or_default();
    let r = g.liq(1, 1000, 8, 4);
    assert_eq!(r.paired_lots, 1000);
    assert_eq!(g.lots(1), 2_000_000 - 1000);
    assert_eq!(g.lots(4), -2_000_000 + 1000);
    let charged = g.s.host.keeper_q[&addr(KEEPER)] - k0;
    assert!(
        charged == u(1000 * Q) || charged == u(0),
        "both sides or neither"
    );
    g.invariants();
}

#[test]
fn g5_authorized_takeover_whole_account_no_fee() {
    let mut g = g5(&[120, 400]);
    g.rest(2, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    g.walk(6 * Q / 10, 47 * CENT);
    assert!(g.s.run(|e| e.preview_account(1)).unwrap().mark_equity_q <= i(0));
    let cash1 = g.cash(1);
    let (rl0, rc0) = (
        g.s.m.acct.reserve.lots.get(),
        g.s.m.acct.reserve.cash_q.get().as_i128(),
    );
    let fees0 = g.s.m.acct.keeper_payable_q.get() + g.s.m.acct.protocol_fee_q.get();
    let r = g.liq(1, 1, 1, 0);
    assert_eq!(r.result, LiqResult::TakeoverAuthorized);
    assert_eq!(
        g.s.m.acct.reserve.lots.get() - rl0,
        1_000_000,
        "whole position to the reserve"
    );
    // The whole cash as settled at the takeover touch.
    let rc1 = g.s.m.acct.reserve.cash_q.get().as_i128();
    assert!(
        rc1 - rc0 <= cash1,
        "whole cash (after the touch's premium) to the reserve"
    );
    assert_eq!((g.lots(1), g.cash(1)), (0, 0));
    assert_eq!(
        g.s.m.acct.keeper_payable_q.get() + g.s.m.acct.protocol_fee_q.get(),
        fees0,
        "no takeover fee"
    );
    g.invariants();
}

#[test]
fn g5_floor_sweep_takes_over_deficits_only() {
    let mut g = g5(&[120, 400, 50]);
    g.rest(2, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    // Feed up to the floor, rolling each epoch on the way.
    while g.s.host.now + 3600 < T - 12 * 3600 + 60 {
        let to = g.s.host.now + 3600;
        g.advance(to, 6 * Q / 10);
    }
    g.advance(T - 12 * 3600 + 60, 6 * Q / 10);
    assert_eq!(g.s.run(|e| e.floor_sweep(1)).unwrap(), FLOOR_SWEEPING);
    assert_eq!(
        g.ioc(3, true, 600, 10),
        0,
        "no live mutation inside the frozen sweep"
    );
    assert_eq!(
        g.s.run(|e| e.release(&trader(3), u(1))),
        Err(RiskError::BadState)
    );
    while g.s.run(|e| e.floor_sweep(1)).unwrap() != FLOOR_RECONCILED {}
    assert_eq!(g.s.m.acct.full_backing_reconciled, 1);
    assert_eq!(g.lots(1), 0, "endpoint-deficit account taken over");
    assert_eq!(g.lots(2), -1_000_000, "fully backed account kept");
    assert_eq!(g.s.m.acct.reserve.lots.get(), 1_000_000);
    assert_eq!(
        (
            g.s.m.acct.funding_clearing_q.get(),
            g.s.m.acct.funding_cushion_q.get()
        ),
        (i(0), u(0))
    );
    g.invariants();
}

#[test]
fn g5_halt_during_rollover_uses_the_shared_epoch_end_cutoff() {
    for state in 0..4u8 {
        let mut g = g5(&[120, 400, 50]);
        g.rest(2, false, 600, 1_000_000);
        assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
        let end = g.s.m.acct.epoch.end;
        g.s.host.now = end + 30;
        if state >= 1 {
            g.s.run(|e| e.begin_rollover()).unwrap();
        }
        if state >= 2 {
            g.s.run(|e| e.roll_page(1)).unwrap();
        }
        if state >= 3 {
            while !g.s.run(|e| e.roll_page(1)).unwrap() {}
        }
        g.s.run(|e| e.halt(&addr(ORACLE))).unwrap();
        let h = g.s.m.res;
        assert_eq!(h.halted, 1);
        assert_eq!(h.economic_halt_at, end + 30, "actual halt time");
        assert_eq!(
            h.accrual_cutoff, end,
            "shared accrual cutoff = epoch end (state {state})"
        );
        assert_eq!(g.s.m.acct.accrual_cutoff, end);
        assert_eq!(
            g.ioc(3, true, 600, 10),
            0,
            "no live mutation after the halt"
        );
        assert_eq!(
            g.s.run(|e| e.release(&trader(3), u(1))),
            Err(RiskError::BadState)
        );
        while !g.s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done {}
        g.invariants();
    }
}

// ------------------------------------------------------------------------------ G4

const SIX: [u128; 6] = [120, 400, 700, 400, 120, 400];

/// G4 `_setup(variant, usdc)`: variant 1 is the 0.1% taker-fee engine.
fn g4(fee: bool, usdc: &[u128]) -> G {
    let mut g = deploy(5, 100_000, usdc);
    if fee {
        g.s.m.cfg.taker_fee_wad.set(u(Q / 1000));
    }
    g.keep(L0 + 600, 6 * Q / 10, false);
    g
}

fn orders_empty(g: &G, k: u64) {
    let o = g.s.rows[k as usize - 1].acct.orders.get();
    assert_eq!(o.bid_lots + o.ask_lots, 0, "orders empty");
    assert_eq!(
        o.bid_value_q + o.ask_value_q + o.fee_cap_q,
        u(0),
        "order values empty"
    );
}

fn last_rejection(g: &mut G) -> Option<eros_math::types::RejectCode> {
    g.s.take_events().iter().rev().find_map(|x| match x {
        eros_risk::Event::Book(eros_book::BookEvent::OrderRejected { reason, .. }) => Some(*reason),
        _ => None,
    })
}

#[test]
fn g4_rest_fill_fees_coverage_permit_release() {
    let mut g = g4(true, &SIX);
    g.rest(2, false, 600, 300_000);
    g.rest(4, false, 601, 700_000);
    assert_eq!(
        g.s.rows[1].acct.orders.get().ask_lots,
        300_000,
        "maker reservation reaches accounting"
    );
    assert_eq!(g.ioc(3, true, 601, 1_000_000), 1_000_000);
    let notional = 300_000 * 600 * Q + 700_000 * 601 * Q;
    let fee = 300_000 * 600 * (Q / 1000) + 700_000 * 601 * (Q / 1000);
    assert_eq!(g.cash(3), (700 * USDC - notional - fee) as i128);
    assert_eq!(g.cash(2), (400 * USDC + 300_000 * 600 * Q) as i128);
    assert_eq!(g.cash(4), (400 * USDC + 700_000 * 601 * Q) as i128);
    assert_eq!(
        g.s.m.acct.protocol_fee_q.get(),
        u(fee),
        "fees credited exactly what takers paid"
    );
    assert_eq!(g.s.m.acct.oi_all_lots.get(), u(1_000_000));
    for k in [3, 2, 4] {
        orders_empty(&g, k);
    }
    g.invariants();
}

#[test]
fn g4_funding_old_then_new_oi_and_neutral_premium() {
    let mut g = g4(false, &[130, 400, 1, 400, 130, 400]);
    g.rest(2, false, 600, 1000);
    assert_eq!(g.ioc(3, true, 600, 1000), 1000); // bootstrap OI 1,000
                                                 // `_keepPerp(L0 + 12h, 0.60, 0.62)`: the book trades above the index.
    g.s.host.now = L0 + 12 * 3600;
    let to = g.s.host.now;
    g.s.run(|e| {
        let mut t = to - 990;
        while t <= to {
            e.on_index_observation(t, u(6 * Q / 10), true)?;
            e.record_perp(t, u(61 * CENT), u(63 * CENT), u(1_000_000), u(1_000_000))?;
            t += 10;
        }
        Ok(())
    })
    .unwrap();
    g.s.roll();
    let c = g.s.run(|e| e.pricing_context()).unwrap();
    assert_eq!(c.pricing_mode, PricingMode::NormalPricing);
    let ep = g.s.m.acct.epoch;
    let rate = ep.rate.get();
    assert_eq!(
        rate,
        eros_math::funding::rate(c.mark_wad, c.index_wad).unwrap()
    );
    assert!(rate > i(0));
    let b0 = g.s.m.acct.funding_budget_q.get();
    assert_eq!(
        b0,
        u(1000) * rate.as_u256() * u(u128::from(ep.end - ep.start))
    );
    assert_eq!(ep.last, ep.start);
    let start = ep.start;
    let perp = |g: &mut G, from: u64, to: u64| {
        g.s.host.now = to;
        g.s.run(|e| {
            let mut t = from;
            while t <= to {
                e.on_index_observation(t, u(6 * Q / 10), true)?;
                e.record_perp(t, u(61 * CENT), u(63 * CENT), u(1_000_000), u(1_000_000))?;
                t += 10;
            }
            Ok(())
        })
        .unwrap();
    };
    perp(&mut g, start + 10, start + 20);
    g.rest(4, false, 600, 1_000_000);
    g.rest(6, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    assert_eq!(g.ioc(5, true, 600, 1_000_000), 1_000_000);
    assert_eq!(
        g.s.m.acct.funding_budget_q.get(),
        b0 - u(1000) * rate.as_u256() * u(20),
        "old OI pays the first 20 s"
    );
    assert_eq!(g.s.m.acct.oi_all_lots.get(), u(2_001_000));
    // Neutral touches: Alice twice, Carol once, at the same final time.
    perp(&mut g, start + 30, start + 300);
    g.s.cancel_all(&trader(1)).unwrap();
    perp(&mut g, start + 310, start + 600);
    g.s.cancel_all(&trader(1)).unwrap();
    g.s.cancel_all(&trader(5)).unwrap();
    assert_eq!(
        g.cash(1),
        g.cash(5),
        "touch frequency does not change premium or funding"
    );
    assert!(
        g.cash(1) < -(470 * USDC as i128),
        "funding and premium charged"
    );
    g.invariants();
}

#[test]
fn g4_stale_epoch_cannot_release_new_reservation() {
    let mut g = g4(false, &SIX);
    g.rest(2, false, 600, 1000);
    g.s.cancel_all(&trader(2)).unwrap();
    orders_empty(&g, 2);
    g.rest(2, false, 605, 500);
    assert_eq!(
        g.ioc(3, true, 605, 1000),
        500,
        "stale node pruned, only the current order fills"
    );
    orders_empty(&g, 2);
    orders_empty(&g, 3);
    assert_eq!(g.lots(2), -500);
    g.invariants();
}

#[test]
fn g4_rollover_blocks_trading_and_invalidates_orders() {
    let mut g = g4(false, &SIX);
    g.rest(2, false, 600, 1000);
    let end = g.s.m.acct.epoch.end;
    g.s.host.now = end;
    g.feed(L0 + 610, end, 6 * Q / 10, false);
    g.s.take_events();
    assert_eq!(g.ioc(3, true, 600, 1000), 0);
    assert_eq!(
        last_rejection(&mut g),
        Some(eros_math::types::RejectCode::BadStage)
    );
    g.s.run(|e| e.begin_rollover()).unwrap();
    assert_eq!(g.ioc(3, true, 600, 1000), 0, "no fill during the sweep");
    while !g.s.run(|e| e.roll_page(1)).unwrap() {}
    g.s.run(|e| e.finish_rollover()).unwrap();
    orders_empty(&g, 2); // the old market-epoch reservation was cleared at the sweep touch
    assert_eq!(
        g.ioc(3, true, 600, 1000),
        0,
        "old-epoch resting order cannot execute"
    );
    assert_eq!(
        (
            g.s.m.acct.funding_clearing_q.get(),
            g.s.m.acct.funding_cushion_q.get()
        ),
        (i(0), u(0))
    );
    g.invariants();
}

#[test]
fn g4_cancel_then_withdraw() {
    let mut g = g4(false, &SIX);
    g.rest(3, true, 600, 1000);
    assert_eq!(g.s.rows[2].acct.orders.get().bid_lots, 1000);
    g.s.cancel_all(&trader(3)).unwrap();
    orders_empty(&g, 3);
    let free0 = g.s.custody().users[&trader(3)].free_atoms.get();
    g.s.run(|e| e.release(&trader(3), u(700_000_000))).unwrap();
    assert_eq!(
        g.s.custody().users[&trader(3)].free_atoms.get() - free0,
        u(700_000_000)
    );
    assert_eq!(g.cash(3), 0);
    g.invariants();
}

// ------------------------------------------------------------------------------ G6

/// G6 `_bilateralWith(alice)`: Alice long 1,000,000 lots at 0.600 from Bob, normal pricing.
fn g6(alice_usdc: u128, fee: bool) -> G {
    let mut g = deploy(5, 100_000, &[alice_usdc, 100]);
    if fee {
        g.s.m.cfg.taker_fee_wad.set(u(Q / 1000));
    }
    g.s.run(|e| e.rv_notice(&addr(LP))).unwrap(); // the LP gives its notice early
    g.keep(L0 + 12 * 3600, 6 * Q / 10, true);
    g.s.roll();
    assert_eq!(
        g.s.run(|e| e.pricing_context()).unwrap().pricing_mode,
        PricingMode::NormalPricing
    );
    g.rest(2, false, 600, 1_000_000);
    assert_eq!(g.ioc(1, true, 600, 1_000_000), 1_000_000);
    let fees = g.s.m.acct.protocol_fee_q.get().as_i128();
    assert_eq!(
        g.cash(1),
        (alice_usdc * USDC) as i128 - (600 * USDC) as i128 - fees
    );
    assert_eq!(g.cash(2), (700 * USDC) as i128);
    assert_eq!(
        g.s.m.acct.allocation_q.get(),
        u((100_100 + alice_usdc) * USDC)
    );
    g
}

/// (deficit, rounding dust) from the frozen values, independently of the payout scan.
fn independent_deficit(g: &G, price: u128) -> (u128, u128) {
    let (mut deficit, mut dust) = (0u128, 0u128);
    for k in 0..g.s.m.acct.participant_count as usize {
        let f = g.s.rows[k].settle.frozen.get();
        let equity = f.cash_q.as_i128() + f.lots * 1000 * price as i128;
        if equity < 0 {
            deficit += (-equity) as u128;
        } else {
            dust += equity as u128 % Q;
        }
    }
    (deficit, dust)
}

fn expected_atoms(g: &G, k: usize, price: u128) -> u128 {
    let f = g.s.rows[k].settle.frozen.get();
    let v = f.cash_q.as_i128() + f.lots * 1000 * price as i128;
    if v > 0 {
        v as u128 / Q
    } else {
        0
    }
}

fn prepare(g: &mut G, page: u64) {
    while !g.s.run(|e| e.prepare_snapshot_chunk(page)).unwrap().done {}
    assert_eq!(
        g.s.run(|e| e.settlement_status()).unwrap().total_deficit_q,
        u(0),
        "unscanned deficit unavailable"
    );
    while !g.s.run(|e| e.prepare_payout_chunk(page)).unwrap().done {
        if g.s.m.settle.payout_scan_complete == 0 {
            assert_eq!(
                g.s.run(|e| e.settlement_status()).unwrap().total_deficit_q,
                u(0)
            );
        }
    }
    g.s.take_events();
    assert!(g.s.run(|e| e.finish_preparation()).unwrap());
    let price = g.s.m.settle.settlement_price_wad.get().as_u128();
    let (deficit, dust) = independent_deficit(g, price);
    let consumed = deficit.saturating_sub(dust);
    let ev = g.s.take_events();
    let (payout, contribution) = ev
        .iter()
        .find_map(|x| match x {
            eros_risk::Event::ClaimsEnabled {
                total_trader_payout_atoms,
                reserve_contribution_atoms,
                ..
            } => Some((*total_trader_payout_atoms, *reserve_contribution_atoms)),
            _ => None,
        })
        .expect("ClaimsEnabled");
    assert_eq!(payout, g.s.m.settle.total_trader_atoms.get());
    assert_eq!(
        contribution,
        u(consumed / Q),
        "net whole reserve atoms after trader rounding dust"
    );
}

fn claim_all(g: &mut G, alice_first: bool, price: u128) {
    let order: [usize; 2] = if alice_first { [0, 1] } else { [1, 0] };
    for k in order {
        let want = expected_atoms(g, k, price);
        assert_eq!(
            g.s.rows[k].settle.trader_atoms.get(),
            u(want),
            "entitlement = frozen value at price"
        );
        if want == 0 {
            continue;
        }
        let w = trader(k as u64 + 1);
        assert_eq!(g.s.run(|e| e.claim_trader(&w)).unwrap(), u(want));
        assert_eq!(
            g.s.run(|e| e.claim_trader(&w)),
            Err(RiskError::BadUnits),
            "once only"
        );
    }
    g.s.custody_check();
    assert!(g.s.run(|e| Ok(e.all_trader_claims_paid())).unwrap());
}

fn common(g: &mut G, price: u128) {
    let st = g.s.m.settle;
    assert_eq!(
        st.outstanding_reserve_atoms.get() * u(Q) + st.treasury_q.get(),
        g.s.m.acct.allocation_q.get()
    );
    let alloc = g.s.m.acct.allocation_q.get();
    let mc = g.s.m.custody;
    assert_eq!(
        mc.market_atoms.get() * u(Q) - mc.market_debit_q.get(),
        alloc
    );
    assert_eq!(
        g.s.m.acct.protocol_fee_q.get() + g.s.m.acct.keeper_payable_q.get(),
        u(0),
        "fees reclassified"
    );
    assert_eq!(
        g.s.run(|e| Ok(e.conversion_eligibility())).unwrap(),
        eros_risk::settlement::R_DISABLED
    );
    assert_eq!(g.s.m.acct.claims_enabled, 1);
    assert_eq!(g.s.m.settle.settlement_price_wad.get(), u(price));
    let (deficit, _) = independent_deficit(g, price);
    assert_eq!(
        g.s.run(|e| e.settlement_status()).unwrap().total_deficit_q,
        u(deficit),
        "exact final deficit"
    );
}

fn halt_early(g: &mut G) {
    g.s.host.now += 60;
    g.s.run(|e| e.halt(&addr(ORACLE))).unwrap();
}

/// `feedIndex(from, to, step, idx, gapFrom, gapTo)`: index-only samples, skipping (gapFrom, gapTo).
fn feed_index(g: &mut G, from: u64, to: u64, step: u64, idx: u128, gap: (u64, u64)) {
    g.s.run(|e| {
        let mut t = from;
        while t <= to {
            if !(t > gap.0 && t < gap.1) {
                e.on_index_observation(t, u(idx), true)?;
            }
            t += step;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn g6_no_pages1_alice_first_lp_redeems_before_claims() {
    let mut g = g6(120, false);
    halt_early(&mut g);
    assert!(g.s.run(|e| e.settle(&addr(ORACLE), 0)).unwrap());
    assert!(
        !g.s.run(|e| e.settle(&addr(ORACLE), 0)).unwrap(),
        "identical repeat: no new acceptance"
    );
    assert_eq!(
        g.s.m.acct.claims_enabled, 0,
        "finality alone is not claimable"
    );
    prepare(&mut g, 1);
    common(&mut g, 0);
    assert_eq!(g.s.rows[0].settle.trader_atoms.get(), u(0));
    assert!(g.s.rows[1].settle.trader_atoms.get() > u(699_000_000));
    // The LP redeems first (after notice maturity), traders claim afterwards.
    g.s.host.now += 7 * 86_400;
    let lp = g.s.run(|e| e.redeem_reserve(&addr(LP))).unwrap();
    assert!(lp > u(99_519_000_000));
    g.s.run(|e| e.claim_trader(&addr(LP))).unwrap();
    claim_all(&mut g, true, 0);
    common(&mut g, 0);
}

#[test]
fn g6_yes_pages32_bob_first() {
    let mut g = g6(120, false);
    halt_early(&mut g);
    assert!(g.s.run(|e| e.settle(&addr(ORACLE), 1)).unwrap());
    assert!(
        g.s.run(|e| e.settle(&addr(ORACLE), 0)).is_err(),
        "conflicting finality cannot replace the outcome"
    );
    prepare(&mut g, 32);
    common(&mut g, Q);
    let a = g.s.rows[0].settle.trader_atoms.get();
    assert!(a > u(519_000_000) && a <= u(520_000_000));
    claim_all(&mut g, false, Q);
    // Retries after completion are no-ops.
    assert!(g.s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done);
    assert!(g.s.run(|e| e.finish_preparation()).unwrap());
}

#[test]
fn g6_early_invalid_waits_then_captures_twap() {
    let mut g = g6(120, false);
    halt_early(&mut g);
    assert!(g.s.run(|e| e.settle_invalid(&addr(ORACLE))).unwrap());
    while !g.s.run(|e| e.prepare_snapshot_chunk(1)).unwrap().done {}
    assert_eq!(
        g.s.run(|e| e.prepare_payout_chunk(1)),
        Err(RiskError::OutcomeOrPricePending)
    );
    assert!(
        !g.s.run(|e| e.settlement_status())
            .unwrap()
            .invalid_price_ready
    );
    // The independent index recorder continues; the scheduled [T-24h, T] window completes.
    feed_index(&mut g, T - 86_400 - 20, T + 300, 20, 55 * CENT, (0, 0));
    g.s.host.now = T;
    let (st, captured) = g.s.run(|e| e.capture_invalid_price()).unwrap();
    assert!(captured);
    assert_eq!(st, eros_math::lifecycle::InvalidReadiness::CaptureTwap);
    while !g.s.run(|e| e.prepare_payout_chunk(1)).unwrap().done {}
    assert!(g.s.run(|e| e.finish_preparation()).unwrap());
    common(&mut g, 55 * CENT);
    claim_all(&mut g, true, 55 * CENT);
}

#[test]
fn g6_early_invalid_missing_data_fallback() {
    let mut g = g6(120, false);
    halt_early(&mut g);
    assert!(g.s.run(|e| e.settle_invalid(&addr(ORACLE))).unwrap());
    feed_index(
        &mut g,
        T - 86_400 - 20,
        T + 300,
        20,
        55 * CENT,
        (T - 50_000, T - 49_900),
    ); // 100 s gap
    g.s.host.now = T + 3599;
    assert!(
        !g.s.run(|e| e.capture_invalid_price()).unwrap().1,
        "grace hour not over"
    );
    g.s.host.now = T + 3600;
    let (st, captured) = g.s.run(|e| e.capture_invalid_price()).unwrap();
    assert!(captured);
    assert_eq!(st, eros_math::lifecycle::InvalidReadiness::CaptureFallback);
    prepare(&mut g, 32);
    common(&mut g, Q / 2);
    assert!(g.s.rows[0].settle.trader_atoms.get() > u(19_000_000));
    assert_eq!(
        g.s.rows[1].settle.trader_atoms.get(),
        u(expected_atoms(&g, 1, Q / 2))
    );
    claim_all(&mut g, false, Q / 2);
}

#[test]
fn g6_finality_is_constant_work() {
    // EVM: equal gas for 2 and 34 accounts. Here: finality touches no trader row and emits the
    // same events whatever the account count (CP05 measures its CU).
    let mut counts = Vec::new();
    for extra in [0u64, 32] {
        let mut g = g6(120, false);
        for k in 3..3 + extra {
            g.s.deposit_and_allocate(&trader(k), 1_000_000);
            g.s.run(|e| e.on_allocate(&trader(k), u(1_000_000)).map(|_| ()))
                .unwrap();
        }
        assert_eq!(g.s.m.acct.participant_count, 2 + extra);
        halt_early(&mut g);
        let rows = g.s.rows.clone();
        g.s.take_events();
        g.s.run(|e| e.settle(&addr(ORACLE), 0)).unwrap();
        assert_eq!(g.s.rows, rows, "no account loop at finality");
        counts.push(g.s.take_events().len());
    }
    assert_eq!(counts[0], counts[1]);
}

#[test]
fn g6_fee_fraction_stays_classified() {
    let mut g = g6(121, true); // 0.1% taker fee
    let fee0 = g.s.m.acct.protocol_fee_q.get();
    assert_eq!(fee0, u(1_000_000 * 600 * (Q / 1000)), "Alice's taker fee");
    // A one-lot trade leaves a sub-atom fee: Bob buys 1 lot back from Alice at 0.600.
    g.rest(1, false, 600, 1);
    assert_eq!(g.ioc(2, true, 600, 1), 1);
    assert_eq!(
        g.s.m.acct.protocol_fee_q.get() - fee0,
        u(600 * (Q / 1000)),
        "0.6-atom fee in Q"
    );
    halt_early(&mut g);
    g.s.run(|e| e.settle(&addr(ORACLE), 1)).unwrap();
    prepare(&mut g, 32);
    common(&mut g, Q);
    let fees = g.s.custody().users[&addr(TREASURY)].fee_escrow_q.get();
    let dust = g.s.m.settle.treasury_q.get();
    assert_eq!(fees, fee0 + u(600 * (Q / 1000)));
    assert_eq!(g.s.m.acct.reclassified_protocol_fee_q.get(), fees);
    let c = g.s.custody();
    let mut v = c.vault;
    let mut tr = c.users[&addr(TREASURY)];
    assert_eq!(
        eros_risk::collateral::pay_fees(&mut v, &mut tr, &mut |_| {}).unwrap(),
        fees / u(Q)
    );
    assert_eq!(tr.fee_escrow_q.get(), fees % u(Q), "fraction retained");
    assert_eq!(
        g.s.m.settle.treasury_q.get(),
        dust,
        "reserve dust remains separate"
    );
    common(&mut g, Q);
}

// ------------------------------------------------------------------------------ G7: EndToEnd

const ALICE: u64 = 1;
const BOB: u64 = 2;
const MAKER: u64 = 3;
const TAKER: u64 = 4;
const ZED: u64 = 5; // inactive zero-position cash holder
const CAROL: u64 = 6;
const DAVE: u64 = 7;
const EVE: u64 = 8;

impl G {
    /// EndToEnd `_feed(to, idx, perpMid)` (perpMid 0 = index only).
    fn feed_to(&mut self, to: u64, idx: u128, perp_mid: u128) {
        let from = if to > 990 && to - 990 > self.last_feed + 10 {
            to - 990
        } else {
            self.last_feed + 10
        };
        self.s.host.now = to;
        self.s
            .run(|e| {
                let mut t = from;
                while t <= to {
                    e.on_index_observation(t, u(idx), true)?;
                    if perp_mid != 0 {
                        e.record_perp(
                            t,
                            u(perp_mid - CENT),
                            u(perp_mid + CENT),
                            u(1_000_000),
                            u(1_000_000),
                        )?;
                    }
                    t += 10;
                }
                Ok(())
            })
            .unwrap();
        self.last_feed = to - ((to - from) % 10);
    }

    fn roll_pages(&mut self, page: u8) {
        while !self.s.run(|e| e.roll_page(page)).unwrap() {}
    }
}

fn e2e_steps_1_to_5() -> G {
    // The LP seeds and gives notice, the eight traders fund, then governance activates.
    let mut g = {
        let mut s = Sim::new(64, L0);
        s.m.price.profile = PricingProfile::Production as u8;
        let mut l = listing(L0);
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
        s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
            .unwrap();
        s.custody();
        s.deposit_and_allocate(&addr(LP), 100_000_000_000);
        s.run(|e| e.on_reserve_allocate(&addr(LP), u(100_000_000_000)))
            .unwrap();
        assert_ne!(s.m.cfg.listing_hash, [0; 32]);
        assert_eq!(
            s.rv.total_shares.get(),
            u(100_000_000_000),
            "1 share per seeded atom"
        );
        s.run(|e| e.rv_notice(&addr(LP))).unwrap();
        for (k, x) in [120u128, 100, 400, 1, 50, 130, 800, 130].iter().enumerate() {
            let w = trader(k as u64 + 1);
            s.deposit_and_allocate(&w, x * 1_000_000);
            s.run(|e| e.on_allocate(&w, u(x * 1_000_000)).map(|_| ()))
                .unwrap();
        }
        s.run(|e| e.activate_market(&addr(GOV))).unwrap();
        G {
            s,
            last_feed: L0 - 1000,
        }
    };
    g.feed_to(L0 + 600, 59 * CENT, 0);
    g.rest(MAKER, false, 600, 1000);
    assert_eq!(
        g.ioc(TAKER, true, 600, 1000),
        1000,
        "bootstrap exactly backed fill"
    );
    assert_eq!(
        g.ioc(ALICE, true, 600, 1_000_000),
        0,
        "no leverage before normal pricing"
    );
    g.feed_to(L0 + 12 * 3600, 59 * CENT, 60 * CENT);
    g.s.roll();
    assert_eq!(
        g.s.run(|e| e.pricing_context()).unwrap().pricing_mode,
        PricingMode::NormalPricing
    );
    let start = g.s.m.acct.epoch.start;
    let rate = g.s.m.acct.epoch.rate.get();
    assert!(rate > i(0), "funding authorized at the fixed epoch rate");
    g.rest(BOB, false, 600, 1_000_000);
    assert_eq!(g.ioc(ALICE, true, 600, 1_000_000), 1_000_000);
    assert_eq!(g.cash(ALICE), -(480 * USDC as i128));
    assert_eq!(g.cash(BOB), 700 * USDC as i128);
    let b0 = g.s.m.acct.funding_budget_q.get();
    let oi0 = g.s.m.acct.oi_all_lots.get();
    g.feed_to(start + 20, 59 * CENT, 60 * CENT);
    g.rest(DAVE, false, 600, 2_000_000);
    assert_eq!(g.ioc(CAROL, true, 600, 1_000_000), 1_000_000);
    assert_eq!(g.ioc(EVE, true, 600, 1_000_000), 1_000_000);
    let per_sec = oi0 * rate.as_u256();
    let dt = (b0 / per_sec).min(u(20));
    assert_eq!(g.s.m.acct.funding_budget_q.get(), b0 - per_sec * dt);
    let stopped = g.s.m.acct.epoch.stopped == 1;
    assert_eq!(
        stopped,
        b0 / per_sec <= u(20)
            || g.s.m.acct.funding_budget_q.get() < g.s.m.acct.oi_all_lots.get() * rate.as_u256()
    );
    g.feed_to(start + 200, 59 * CENT, 60 * CENT);
    g.s.cancel_all(&trader(CAROL)).unwrap(); // Carol touched at +200 and +400, Eve only at +400
    g.feed_to(start + 400, 59 * CENT, 60 * CENT);
    g.s.cancel_all(&trader(CAROL)).unwrap();
    g.s.cancel_all(&trader(EVE)).unwrap();
    assert_eq!(
        g.cash(CAROL),
        g.cash(EVE),
        "touch frequency does not change premium/funding"
    );
    g.invariants();
    g.rest(MAKER, false, 610, 10);
    g.s.cancel_all(&trader(MAKER)).unwrap(); // the stale node stays in the book
    g.rest(MAKER, false, 611, 10);
    let end = g.s.m.acct.epoch.end;
    g.feed_to(end, 59 * CENT, 60 * CENT);
    g.s.take_events();
    assert_eq!(g.ioc(TAKER, true, 611, 5), 0);
    assert_eq!(
        last_rejection(&mut g),
        Some(eros_math::types::RejectCode::BadStage),
        "ended epoch: no mutation"
    );
    g.s.run(|e| e.begin_rollover()).unwrap();
    assert!(!g.s.run(|e| e.roll_page(1)).unwrap());
    assert_eq!(g.ioc(TAKER, true, 611, 5), 0, "mid-sweep: no mutation");
    g
}

fn e2e_finish_roll(g: &mut G) {
    g.roll_pages(3);
    g.s.run(|e| e.finish_rollover()).unwrap();
    assert_eq!(
        (
            g.s.m.acct.funding_clearing_q.get(),
            g.s.m.acct.funding_cushion_q.get()
        ),
        (i(0), u(0))
    );
    assert_eq!(
        g.ioc(TAKER, true, 611, 5),
        0,
        "old-epoch resting order cannot execute"
    );
    g.invariants();
}

/// halt: 0 early mid-rollover, 1 scheduled at T, 2 early. outcome: oracle enum (1 YES, 2 NO, 3 INVALID).
fn e2e_settle(mut g: G, halt: u8, outcome: u8, page: u64, reverse: bool, price: u128) {
    g.s.take_events();
    if halt == 0 {
        g.s.run(|e| e.halt(&addr(ORACLE))).unwrap();
    } else {
        e2e_finish_roll(&mut g);
        if halt == 1 {
            g.s.host.now = T;
            g.s.run(|e| e.materialize_scheduled_halt()).unwrap();
            assert_eq!(g.s.m.res.economic_halt_at, T);
        } else {
            g.s.host.now += 60;
            g.s.run(|e| e.halt(&addr(ORACLE))).unwrap();
        }
    }
    let h = g.s.m.res;
    assert_eq!(h.halted, 1);
    assert!(h.economic_halt_at >= h.accrual_cutoff);
    let finalize = |g: &mut G, o: u8| match o {
        1 => g.s.run(|e| e.settle(&addr(ORACLE), 1)),
        2 => g.s.run(|e| e.settle(&addr(ORACLE), 0)),
        _ => g.s.run(|e| e.settle_invalid(&addr(ORACLE))),
    };
    assert!(finalize(&mut g, outcome).unwrap());
    assert!(!finalize(&mut g, outcome).unwrap());
    assert!(finalize(&mut g, if outcome == 1 { 2 } else { 1 }).is_err());
    while !g.s.run(|e| e.prepare_snapshot_chunk(page)).unwrap().done {}
    if outcome == 3 {
        assert_eq!(
            g.s.run(|e| e.prepare_payout_chunk(page)),
            Err(RiskError::OutcomeOrPricePending)
        );
        if price == Q / 2 {
            feed_index(
                &mut g,
                T - 86_400 - 20,
                T + 300,
                20,
                55 * CENT,
                (T - 50_000, T - 49_900),
            );
            g.s.host.now = T + 3600;
        } else {
            feed_index(&mut g, T - 86_400 - 20, T + 300, 20, price, (0, 0));
            g.s.host.now = T;
        }
        assert!(g.s.run(|e| e.capture_invalid_price()).unwrap().1);
    }
    while !g.s.run(|e| e.prepare_payout_chunk(page)).unwrap().done {}
    assert!(g.s.run(|e| e.finish_preparation()).unwrap());
    assert_eq!(g.s.m.settle.settlement_price_wad.get(), u(price));
    if g.s.host.now < L0 + 7 * 86_400 {
        g.s.host.now = L0 + 7 * 86_400;
    }
    g.s.run(|e| e.redeem_reserve(&addr(LP))).unwrap();
    g.s.run(|e| e.claim_trader(&addr(LP))).unwrap();
    let order = [ZED, ALICE, BOB, CAROL, EVE, DAVE, MAKER, TAKER];
    for k in 0..8 {
        let id = if reverse { order[7 - k] } else { order[k] };
        let want = expected_atoms(&g, id as usize - 1, price);
        assert_eq!(g.s.rows[id as usize - 1].settle.trader_atoms.get(), u(want));
        if want == 0 {
            continue;
        }
        assert_eq!(g.s.run(|e| e.claim_trader(&trader(id))).unwrap(), u(want));
    }
    assert_eq!(
        g.s.rows[ZED as usize - 1].settle.trader_atoms.get(),
        u(50_000_000),
        "inactive cash holder frozen and paid"
    );
    // `_reconstruct`: custody from the vault views, and balances from the last events.
    g.s.custody_check();
    let ev = g.s.take_events();
    for id in 1..=8u64 {
        let w = trader(id);
        if let Some((lots, cash)) = ev.iter().rev().find_map(|x| match x {
            eros_risk::Event::AccountBalance {
                owner,
                position_lots,
                cash_q,
                ..
            } if *owner == w => Some((*position_lots, *cash_q)),
            _ => None,
        }) {
            assert_eq!(lots, g.lots(id), "lots from events");
            assert_eq!(cash.as_i128(), g.cash(id), "cash from events");
        }
    }
    let keeper = ev.iter().rev().find_map(|x| match x {
        eros_risk::Event::MarketBalance {
            keeper_payable_q, ..
        } => Some(*keeper_payable_q),
        _ => None,
    });
    assert_eq!(
        keeper.unwrap(),
        g.s.m.acct.keeper_payable_q.get(),
        "keeper ledger from events"
    );
    let st = g.s.m.settle;
    assert_eq!(
        st.outstanding_reserve_atoms.get() * u(Q) + st.treasury_q.get(),
        g.s.m.acct.allocation_q.get()
    );
}

#[test]
fn g7_e2e_no_halt_mid_rollover_pages1_reverse_claims() {
    e2e_settle(e2e_steps_1_to_5(), 0, 2, 1, true, 0);
}

#[test]
fn g7_e2e_yes_halt_at_t_pages32() {
    e2e_settle(e2e_steps_1_to_5(), 1, 1, 32, false, Q);
}

#[test]
fn g7_e2e_early_invalid_twap_pages7() {
    e2e_settle(e2e_steps_1_to_5(), 2, 3, 7, false, 55 * CENT);
}

#[test]
fn g7_e2e_early_invalid_fallback_pages3_reverse_claims() {
    e2e_settle(e2e_steps_1_to_5(), 2, 3, 3, true, Q / 2);
}

#[test]
fn g7_e2e_step6_shortfall_fixtures() {
    let mut g = e2e_steps_1_to_5();
    e2e_finish_roll(&mut g);
    let mut p = 6 * Q / 10;
    let step = |g: &mut G, p: u128| {
        let to = g.s.host.now + 1200;
        g.feed_to(to, p, p);
        if g.s.host.now >= g.s.m.acct.epoch.end {
            g.s.roll();
        }
    };
    while p > 52 * CENT {
        p -= 4 * CENT;
        step(&mut g, p);
    }
    step(&mut g, p);
    g.rest(DAVE, true, 510, 1_000_000);
    let r = g.liq(BOB as u32, 10, 4, 0);
    assert_eq!(r.mode, eros_math::liquidation::Mode::None);
    assert_eq!(
        g.s.host
            .keeper_q
            .get(&addr(KEEPER))
            .copied()
            .unwrap_or_default(),
        u(0),
        "no reward for a no-effect call"
    );
    let r = g.liq(ALICE as u32, 3, 2, 0);
    assert_eq!(r.result, LiqResult::NeedsMoreWork);
    assert_eq!(r.book_lots, 3);
    // The EVM fixture's mock book takes 64 examinations; the real book's bound is 8.
    let r = g.liq(ALICE as u32, 1_000_000, 8, 0);
    assert_ne!(r.result, LiqResult::TakeoverAuthorized);
    assert!(g.lots(ALICE) < 1_000_000 - 3);
    let kq = g.s.host.keeper_q[&addr(KEEPER)];
    assert!(kq > u(0));
    let atoms = g.s.run(|e| e.withdraw_keeper(&addr(KEEPER))).unwrap();
    assert_eq!(atoms, kq / u(Q));
    assert_eq!(g.s.host.keeper_q[&addr(KEEPER)], kq % u(Q));
    while p > 46 * CENT {
        p -= 3 * CENT;
        step(&mut g, p);
    }
    assert!(
        g.s.run(|e| e.preview_account(EVE as u32))
            .unwrap()
            .mark_equity_q
            <= i(0)
    );
    let rl0 = g.s.m.acct.reserve.lots.get();
    let eve = g.lots(EVE);
    let r = g.liq(EVE as u32, 1, 1, 0);
    assert_eq!(r.result, LiqResult::TakeoverAuthorized);
    assert_eq!(g.s.m.acct.reserve.lots.get() - rl0, eve);
    g.invariants();
}

#[test]
fn g7_release_defaults_one_x_no_funding() {
    let mut s = Sim::new(8, L0);
    s.m.price.profile = PricingProfile::Production as u8;
    let mut l = listing(L0);
    l.scheduled_t = T;
    l.deployment_cap_x = U256s::of(u(1));
    l.funding_enabled = 0;
    s.run(|e| {
        e.init_storage(&addr(TREASURY), T, false)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.init_market(&l, &profile(1, true))
    })
    .unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.custody();
    s.deposit_and_allocate(&addr(LP), 100_000_000_000);
    s.run(|e| e.on_reserve_allocate(&addr(LP), u(100_000_000_000)))
        .unwrap();
    for (k, x) in [120u128, 400].iter().enumerate() {
        let w = trader(k as u64 + 1);
        s.deposit_and_allocate(&w, x * 1_000_000);
        s.run(|e| e.on_allocate(&w, u(x * 1_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    let mut g = G {
        s,
        last_feed: L0 - 1000,
    };
    // Index 0.59, perp mid 0.60: funding would be nonzero if it were enabled.
    g.s.host.now = L0 + 12 * 3600;
    g.feed_to(L0 + 12 * 3600, 59 * CENT, 60 * CENT);
    g.s.roll();
    assert_eq!(g.s.m.acct.funding_feature_enabled, 0);
    assert_eq!(g.s.m.acct.epoch.rate.get(), i(0), "no funding rate");
    assert_eq!(g.s.m.acct.funding_budget_q.get(), u(0));
    assert_eq!(
        g.s.run(|e| Ok(e.conversion_eligibility())).unwrap(),
        eros_risk::settlement::R_DISABLED
    );
    g.rest(2, false, 600, 1_000_000);
    // 1x: a 5x-sized IOC is halved to an exactly backed size (120 USDC buys at most 200 claims).
    let filled = g.ioc(1, true, 600, 1_000_000);
    assert!(
        filled > 0 && filled <= 200_000,
        "no leverage at cap 1: {filled}"
    );
    assert!(g.cash(1) >= 0, "E0 >= 0: fully backed");
    g.invariants();
}
