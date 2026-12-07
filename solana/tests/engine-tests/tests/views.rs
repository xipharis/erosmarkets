//! CP05 views (MAPPING.md `view_*`): read through simulation, as a client would. A 1x market
//! resolving in a day is walked from trading through the wind-down, halt, YES and claims. At each
//! stage:
//! - every computed view returns exactly what the same engine call returns when run natively on
//!   the same account bytes (an independent replay, as in `events.rs`);
//! - the lifecycle facts are the spec's: the stage at T − 12 h and T − 1 h, the claims status
//!   before and after finality, the halt OI and the YES payouts by hand arithmetic (a long of
//!   1,000 lots bought at 0.540 with 1,000 USDC is paid 1,000 − 0.540 + 1.000 USDC).
mod support;

use anchor_lang::{AnchorDeserialize, AnchorSerialize, InstructionData};
use eros_engine::generated as g;
use eros_engine::instruction as ixn;
use eros_engine::view::*;
use eros_math::types::Side;
use solana_keypair::Keypair;
use solana_signer::Signer;
use support::leverage::native;
use support::*;

const DAY: i64 = 86_400;

/// The return data of a simulated view.
fn call(env: &mut Env, k: &MarketKeys, data: impl InstructionData) -> Vec<u8> {
    let i = env.ix_read(k, data);
    assert!(i.accounts.iter().all(|a| !a.is_writable));
    assert_eq!(i.accounts.len(), 4);
    let m = env.sim(&[i], &[]).expect("a view never fails here");
    assert!(engine_events(&m).is_empty(), "views never emit events");
    m.return_data.data
}

fn decode<T: AnchorDeserialize>(b: &[u8]) -> T {
    T::deserialize(&mut &b[..]).unwrap()
}

fn bytes<T: AnchorSerialize>(v: &T) -> Vec<u8> {
    let mut out = Vec::new();
    v.serialize(&mut out).unwrap();
    out
}

/// Every computed view equals its native replay on the same bytes.
fn views_match_native(env: &mut Env, k: &MarketKeys, traders: &[u32]) {
    let now = env.now() as u64;
    assert_eq!(
        call(env, k, ixn::ViewStatus {}),
        native(env, k, |e| vec![e.phase() as u8, e.claims_status() as u8])
    );
    macro_rules! same {
        ($data:expr, $native:expr) => {{
            let got = call(env, k, $data);
            let want = native(env, k, $native);
            assert_eq!(got, want, "{}", stringify!($data));
        }};
    }
    for &t in traders {
        let owner = anchor_lang::prelude::Pubkey::new_from_array(
            support::leverage::trader_row(env, k, t).acct.owner,
        );
        same!(ixn::ViewClaimAtoms { owner }, |e| e
            .claim_atoms(&owner.to_bytes())
            .unwrap()
            .to_le_bytes()
            .to_vec());
        same!(ixn::ViewAccountRisk { trader: t }, |e| bytes(
            &g::AccountRiskView::from(&e.account_risk_view(t).unwrap())
        ));
        same!(ixn::ViewPreviewAccount { trader: t }, |e| bytes(
            &g::AccountPreview::from(&e.preview_account(t).unwrap())
        ));
        same!(
            ixn::ViewUsableRelease {
                trader: t,
                lo: 0,
                hi: u64::MAX
            },
            |e| {
                let (lo, hi) = e
                    .usable_release_steps(
                        t,
                        eros_math::U256::ZERO,
                        eros_math::U256::from(u64::MAX),
                        MAX_RELEASE_STEPS,
                    )
                    .unwrap();
                bytes(&UsableRelease {
                    lo: lo.as_u64(),
                    hi: hi.as_u64(),
                })
            }
        );
        same!(
            ixn::ViewPreviewOrder {
                trader: t,
                side: 0,
                limit_tick: 520,
                lots: 100,
                reduce_only: false
            },
            |e| bytes(&g::OrderPreview::from(
                &e.preview_order(t, Side::Buy, 520, 100, false).unwrap()
            ))
        );
        same!(ixn::ViewGraceState { trader: t }, |e| bytes(
            &g::GraceState::from(&e.grace_of(t))
        ));
        same!(
            ixn::ViewPreviewRelease {
                trader: t,
                atoms: 1
            },
            |e| {
                let (ok, r) = e.preview_release(t, eros_math::U256::ONE).unwrap();
                bytes(&ReleasePreview {
                    ok,
                    reason: r as u8,
                })
            }
        );
    }
    same!(ixn::ViewMarketRisk {}, |e| bytes(&g::MarketRiskView::from(
        &e.market_risk_view().unwrap()
    )));
    same!(ixn::ViewRiskContext {}, |e| bytes(&g::RiskContext::from(
        &e.pricing_context().unwrap()
    )));
    same!(ixn::ViewSettlementStatus {}, |e| bytes(
        &g::SettlementView::from(&e.settlement_status().unwrap())
    ));
    same!(ixn::ViewCoverageSlacks {}, |e| {
        let (a, b) = e.coverage_slacks().unwrap();
        bytes(&Pair {
            first: a.to_le_bytes(),
            second: b.to_le_bytes(),
        })
    });
    same!(ixn::ViewLeverageCaps {}, |e| {
        let (a, b) = e.leverage_caps().unwrap();
        bytes(&Pair {
            first: a.to_le_bytes(),
            second: b.to_le_bytes(),
        })
    });
    same!(ixn::ViewClaimsStatus {}, |e| vec![e.claims_status() as u8]);
    same!(ixn::ViewAccountingReady {}, |e| vec![u8::from(
        e.accounting_ready()
    )]);
    same!(ixn::ViewAllTraderClaimsPaid {}, |e| vec![u8::from(
        e.all_trader_claims_paid()
    )]);
    same!(ixn::ViewConversionEligibility {}, |e| vec![
        e.conversion_eligibility()
    ]);
    for (series, window) in [
        (eros_risk::state::INDEX, None),
        (
            eros_risk::state::PERP,
            Some(eros_math::pricing::PERP_WINDOW),
        ),
        (eros_risk::state::BASIS, None),
    ] {
        let got = match series {
            eros_risk::state::INDEX => call(env, k, ixn::ViewIndexTwap { end: now }),
            eros_risk::state::PERP => call(env, k, ixn::ViewPerpTwap { end: now }),
            _ => call(env, k, ixn::ViewBasisTwap { end: now }),
        };
        let want = native(env, k, |e| {
            let p = e.profile();
            let w = window.unwrap_or(if series == eros_risk::state::INDEX {
                p.index_window()
            } else {
                p.basis_window()
            });
            bytes(&g::Twap::from(&e.window_twap(series, now, w).unwrap()))
        });
        assert_eq!(got, want, "TWAP series {series}");
    }
}

#[test]
fn views_answer_through_simulation_across_the_lifecycle() {
    let mut env = Env::new();
    env.init_global();
    let t0 = env.now();
    let t = t0 + DAY;
    let k = env.new_market_with(1, 256, |l| {
        l.scheduled_t = t as u64;
        l.deployment_cap_x = le(1);
        l.max_liq_lots_per_slot = 0;
    });
    let (lp, lp_t) = env.fast_wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    let w: Vec<(Keypair, Pk)> = (0..3).map(|_| env.fast_wallet(1_000)).collect();
    for (who, tk) in &w {
        let ixs = [
            env.ix_deposit(&who.pubkey(), tk, 1_000 * USDC),
            env.ix_allocate(&who.pubkey(), &k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[who]);
    }
    let (a, b, c) = (&w[0].0, &w[1].0, &w[2].0);
    env.feed(&k, t0, t0 + 60, Q / 2);
    // Trader 1 buys 1,000 lots at 0.540 from trader 2; trader 3 rests a bid at 0.480.
    let i = env.ix_place(&b.pubkey(), &k, place(2, false, 540, 1000));
    env.ok("place_order (rest)", &[i], &[b]);
    let i = env.ix_place(&a.pubkey(), &k, place(1, true, 540, 1000));
    env.ok("place_order (take)", &[i], &[a]);
    let i = env.ix_place(&c.pubkey(), &k, place(2, true, 480, 500));
    env.ok("place_order (rest)", &[i], &[c]);

    // Views derive time without committing SD-02's mutation clock. Exercise a real readonly
    // transaction after time advances, without a preceding mutation to mask a constructor write.
    let before = env.data(&k.market);
    env.set_time(env.now() + 1);
    let i = env.ix_read(&k, ixn::ViewMarketRisk {});
    let meta = env.ok("view_market_risk", &[i], &[]);
    assert!(engine_events(&meta).is_empty());
    assert_eq!(
        env.data(&k.market),
        before,
        "views leave market bytes unchanged"
    );

    // Trading.
    views_match_native(&mut env, &k, &[1, 2, 3]);
    assert_eq!(call(&mut env, &k, ixn::ViewCurrentStage {}), [0], "TRADING");
    assert_eq!(
        call(&mut env, &k, ixn::ViewClaimsStatus {}),
        [0],
        "AWAITING_OUTCOME"
    );
    let p: ProfileVersion = decode(&call(&mut env, &k, ixn::ViewActiveProfile {}));
    assert_eq!(p.version, 1, "the activation profile");
    let caps: Pair = decode(&call(&mut env, &k, ixn::ViewLeverageCaps {}));
    assert_eq!(
        (caps.first, caps.second),
        (le(1), le(1)),
        "uncalibrated: 1x"
    );
    let budget: SlotBudget = decode(&call(&mut env, &k, ixn::ViewLiquidationSlotBudget {}));
    assert_eq!(
        budget,
        SlotBudget {
            cap: 0,
            remaining: 0
        },
        "listing cap 0"
    );
    let i = env.ix_read_book(&k, ixn::ViewBookDepth {});
    assert!(i.accounts.iter().all(|a| !a.is_writable));
    assert_eq!(i.accounts.len(), 5);
    let depth: g::DepthQuote = decode(&env.sim(&[i], &[]).unwrap().return_data.data);
    assert_eq!(depth.bid_wad, le(480 * Q / 1000), "the resting 0.480 bid");
    let claimable: [u8; 32] = decode(&call(
        &mut env,
        &k,
        ixn::ViewClaimableAtoms { owner: a.pubkey() },
    ));
    assert_eq!(claimable, [0; 32], "nothing claimable while trading");

    // T - 12 h: the backing floor; the sweep reconciles.
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    assert_eq!(
        call(&mut env, &k, ixn::ViewCurrentStage {}),
        [2],
        "BACKING_FLOOR"
    );
    let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: 32 });
    env.ok("floor_sweep", &[i], &[]);
    let f: FloorProgress = decode(&call(&mut env, &k, ixn::ViewFloorProgress {}));
    assert_eq!(
        (f.status, f.takeovers),
        (2, 0),
        "reconciled, nobody taken over"
    );
    views_match_native(&mut env, &k, &[1, 2, 3]);

    // T - 1 h: reduce-only.
    env.advance(&k, t - 3_600);
    env.feed(&k, t - 3_600, t - 3_540, Q / 2);
    assert_eq!(
        call(&mut env, &k, ixn::ViewCurrentStage {}),
        [3],
        "REDUCE_ONLY"
    );

    // T: halt, snapshot, YES, payouts, claims open.
    env.set_time(t);
    let i = env.ix_keep(&k, ixn::MaterializeScheduledHalt {});
    env.ok("materialize_scheduled_halt", &[i], &[]);
    let h: HaltView = decode(&call(&mut env, &k, ixn::ViewHaltSnapshot {}));
    assert!(h.halted);
    assert_eq!(
        h.economic_halt_at, t as u64,
        "a scheduled halt freezes at T"
    );
    assert_eq!(h.oi_halt_lots, le(1000), "one-sided OI: the 1,000-lot long");
    loop {
        let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: 32 });
        if returned(&env.ok("prepare_snapshot_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    assert_eq!(call(&mut env, &k, ixn::ViewPriceReady {}), [0]);
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(&res.pubkey(), &k, ixn::Settle { outcome: 1 });
    env.ok("settle", &[i], &[&res]);
    loop {
        let i = env.ix_prepare_payout(&k, 32);
        if returned(&env.ok("prepare_payout_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(&k, ixn::FinishPreparation {});
    env.ok("finish_preparation", &[i], &[]);
    assert_eq!(call(&mut env, &k, ixn::ViewPriceReady {}), [1]);
    assert_eq!(
        call(&mut env, &k, ixn::ViewClaimsStatus {}),
        [4],
        "CLAIMABLE"
    );
    assert_eq!(
        call(&mut env, &k, ixn::ViewCurrentStage {}),
        [5],
        "CLAIMS_READY"
    );
    let s: g::SettlementView = decode(&call(&mut env, &k, ixn::ViewSettlementStatus {}));
    assert!(s.claims_enabled);
    let atoms = |env: &mut Env, who: &Keypair| -> u128 {
        let b: [u8; 32] = decode(&call(
            env,
            &k,
            ixn::ViewClaimableAtoms {
                owner: who.pubkey(),
            },
        ));
        u128::from_le_bytes(b[..16].try_into().unwrap())
    };
    // YES: a lot pays 1,000 atoms. The long paid 540,000 atoms for 1,000 lots.
    assert_eq!(atoms(&mut env, a), 1_000_000_000 - 540_000 + 1_000_000);
    assert_eq!(atoms(&mut env, b), 1_000_000_000 + 540_000 - 1_000_000);
    assert_eq!(atoms(&mut env, c), 1_000_000_000, "flat: its cash back");
    views_match_native(&mut env, &k, &[1, 2, 3]);
    assert_eq!(call(&mut env, &k, ixn::ViewAllTraderClaimsPaid {}), [0]);
}
