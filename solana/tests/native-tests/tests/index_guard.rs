//! OpenBook fixed orders feed the existing publisher-signed perp INDEX (SD-32).
#[path = "../../engine-tests/tests/support/mod.rs"]
mod engine;
mod support;

use anchor_lang::AnchorDeserialize;
use eros_dex::{
    DexAccount, DexError, InvalidDepth, MarketView, NativeBinding, Publication, Snapshot,
};
use eros_engine::generated::{EngineEvent, RiskContext};
use eros_engine::instructions::view::WarmupIndex;
use solana_account::Account;
use solana_signer::Signer;
use support::dex::DexMarket;
use support::oracle::{self, Pk};

fn account(key: Pk, raw: &Account) -> DexAccount<'_> {
    DexAccount {
        key,
        owner: raw.owner,
        data: &raw.data,
    }
}

fn risk_context(env: &mut engine::Env, keys: &engine::MarketKeys) -> RiskContext {
    let ix = env.ix_read(keys, eros_engine::instruction::ViewRiskContext {});
    RiskContext::try_from_slice(&engine::returned(&env.ok("view_risk_context", &[ix], &[])))
        .unwrap()
}

#[test]
fn thin_or_crossed_dex_book_is_refused_by_guards() {
    let mut perp = engine::Env::new();
    perp.init_global();
    // Lend the same runtime to the existing DEX and engine harnesses. Both
    // programs observe the same real SPL mints, book accounts and chain clock.
    let mut spot = oracle::Env::new();
    std::mem::swap(&mut spot.svm, &mut perp.svm);
    spot.payer = perp.payer.insecure_clone();
    spot.mint_auth = perp.mint_auth.insecure_clone();
    support::load_native_and_dex(&mut spot);
    let yes = spot.new_mint(6);
    let no = spot.new_mint(6);
    let dex = DexMarket::create(&mut spot, yes, perp.mint);
    let market = MarketView::read(&spot.data(&dex.market)).unwrap();
    let cluster_tag = perp.cluster_tag;
    let native_binding = |id: &[u8; 32]| NativeBinding {
        cluster_tag,
        yes_market: dex.market,
        yes_mint: yes,
        no_mint: no,
        vault: support::native_pda(&[eros_native::VAULT_SEED, id]),
    };
    std::mem::swap(&mut spot.svm, &mut perp.svm);
    let k = perp.new_market_with(1, 64, |listing| {
        listing.index_rules_hash = native_binding(&listing.market_id).rules_hash(&market, listing);
    });
    let binding = native_binding(&k.id);
    let mut listing = perp.listing(k.id);
    listing.index_rules_hash = perp.engine(&k.market).price.source_rules_hash;
    let (lp, wallet) = perp.wallet(10_000);
    let fund = [
        perp.ix_deposit(&lp.pubkey(), &wallet, 10_000 * engine::USDC),
        perp.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * engine::USDC),
    ];
    perp.ok("deposit and fund reserve", &fund, &[&lp]);
    let gov = perp.governance.insecure_clone();
    let activate = perp.ix_activate_market(&gov.pubkey(), &k);
    perp.ok("activate_market", &[activate], &[&gov]);
    std::mem::swap(&mut spot.svm, &mut perp.svm);
    let (buyer, seller) = (oracle::kp(), oracle::kp());
    let bids = dex.open_orders(&mut spot, &buyer);
    let asks = dex.open_orders(&mut spot, &seller);
    let quote = spot.token_account(&listing.token, &buyer.pubkey(), 10_000_000);
    let base = spot.token_account(&yes, &seller.pubkey(), 10_000_000);

    // A matching DEX cannot rest crossed fixed prices. Keep an actual earlier
    // ask side solely for the mixed-slot publisher corruption case below.
    dex.place(&mut spot, &seller, asks, base, false, 610, 500, 1, true);
    let earlier_asks = spot.svm.get_account(&dex.asks).unwrap();
    dex.cancel(&mut spot, &seller, asks);
    let mid = 615_500_000_000_000_000;
    let mut last = None;
    let mut sequence = 1u64;
    let cases = [
        ("one-sided", 0, false, Some(InvalidDepth::InsufficientDepth)),
        ("thin", 150, false, Some(InvalidDepth::InsufficientDepth)),
        ("healthy", 800, true, None),
        (
            "crossed mixed-slot copy",
            500,
            false,
            Some(InvalidDepth::CrossedBook),
        ),
        ("wide", 500, false, Some(InvalidDepth::ExcessiveSpread)),
        ("healthy again", 800, true, None),
    ];
    for (case, ask_depth, valid, reason) in cases {
        spot.set_time(spot.now().checked_add(1).unwrap());
        match case {
            "one-sided" => {
                dex.place(&mut spot, &buyer, bids, quote, true, 620, 100, 2, true);
                dex.place(&mut spot, &buyer, bids, quote, true, 600, 500, 3, true);
            }
            "thin" => dex.place(&mut spot, &seller, asks, base, false, 625, 150, 4, true),
            "healthy" => {
                dex.place(&mut spot, &seller, asks, base, false, 625, 150, 5, true);
                dex.place(&mut spot, &seller, asks, base, false, 630, 500, 6, true);
            }
            "crossed mixed-slot copy" => {}
            "wide" => {
                dex.cancel(&mut spot, &seller, asks);
                dex.place(&mut spot, &seller, asks, base, false, 700, 500, 7, true);
            }
            "healthy again" => {
                dex.cancel(&mut spot, &seller, asks);
                dex.place(&mut spot, &seller, asks, base, false, 625, 300, 8, true);
                dex.place(&mut spot, &seller, asks, base, false, 630, 500, 9, true);
            }
            _ => unreachable!(),
        }
        let market_account = spot.svm.get_account(&dex.market).unwrap();
        let bid_account = spot.svm.get_account(&dex.bids).unwrap();
        let ask_account = spot.svm.get_account(&dex.asks).unwrap();
        let t = u64::try_from(spot.now()).unwrap();
        let snap = Snapshot {
            market: account(dex.market, &market_account),
            bids: account(dex.bids, &bid_account),
            asks: account(
                dex.asks,
                if case == "crossed mixed-slot copy" {
                    &earlier_asks
                } else {
                    &ask_account
                },
            ),
            block_time: t,
        };
        let publication = Publication {
            sequence,
            published_at_ms: u128::from(t) * 1000,
            last_observed_at: last,
            minimum_headroom_ms: 1,
        };
        let summary = market
            .summarize(
                snap.bids.data,
                snap.asks.data,
                t,
                eros_math::U256::from_le_bytes(listing.depth_n_lots),
                eros_math::U256::from_le_bytes(listing.max_spread_wad),
            )
            .unwrap();
        assert_eq!(summary.reason, reason, "{case}");
        let obs = snap
            .prepare_observation(&binding, &listing, publication)
            .unwrap()
            .unwrap();
        // At 500 lots the bid is (100×620 + 400×600)/500 = 604 ticks;
        // the ask is (300×625 + 200×630)/500 = 627. The top midpoint is 622.5.
        assert_eq!(obs.bid_depth_lots, engine::le(600), "{case}");
        assert_eq!(obs.ask_depth_lots, engine::le(ask_depth), "{case}");
        assert_eq!(
            obs.impact_bid_wad,
            engine::le(if valid { 604_000_000_000_000_000 } else { 0 }),
            "{case}"
        );
        assert_eq!(
            obs.impact_ask_wad,
            engine::le(if valid { 627_000_000_000_000_000 } else { 0 }),
            "{case}"
        );
        assert_eq!(
            obs.price_wad,
            engine::le(if valid { mid } else { 0 }),
            "{case}"
        );

        std::mem::swap(&mut spot.svm, &mut perp.svm);
        let signer = perp.index_signer.insecure_clone();
        let ixs = perp.ix_observe(&k, obs, &signer);
        let meta = perp.ok("submit_observation", &ixs, &[]);
        assert!(engine::engine_events(&meta).iter().any(|e| matches!(e,
            EngineEvent::ObservationAccepted { depth_valid, price_wad, sequence: seq, .. }
            if *depth_valid == valid && *price_wad == engine::le(if valid { mid } else { 0 }) && *seq == sequence
        )), "{case}");
        let ix = perp.ix_read(&k, eros_engine::instruction::ViewWarmupIndex {});
        let point = WarmupIndex::try_from_slice(&engine::returned(&perp.ok(
            "view_warmup_index",
            &[ix],
            &[],
        )))
        .unwrap();
        assert_eq!(point.available, valid, "{case}");
        assert_eq!(
            point.point_wad,
            engine::le(if valid { mid } else { 0 }),
            "{case}"
        );
        if case == "crossed mixed-slot copy" {
            assert_eq!(
                perp.engine(&k.market).risk.fresh_through,
                t,
                "a fresh invalid sample ends the preceding carry"
            );
        }
        std::mem::swap(&mut spot.svm, &mut perp.svm);
        last = Some(t);
        sequence = sequence.checked_add(1).unwrap();
    }

    let market_account = spot.svm.get_account(&dex.market).unwrap();
    let bid_account = spot.svm.get_account(&dex.bids).unwrap();
    let ask_account = spot.svm.get_account(&dex.asks).unwrap();
    let t = last.unwrap();
    let snap = Snapshot {
        market: account(dex.market, &market_account),
        bids: account(dex.bids, &bid_account),
        asks: account(dex.asks, &ask_account),
        block_time: t,
    };
    let ms = u128::from(t) * 1000;
    let publication = Publication {
        sequence,
        published_at_ms: ms,
        last_observed_at: None,
        minimum_headroom_ms: 10,
    };
    let prepare = |snapshot: Snapshot<'_>, publication| {
        snapshot.prepare_observation(&binding, &listing, publication)
    };
    for invalid in [
        Publication {
            sequence: 0,
            ..publication
        },
        Publication {
            minimum_headroom_ms: 0,
            ..publication
        },
        Publication {
            minimum_headroom_ms: 30_001,
            ..publication
        },
    ] {
        assert_eq!(prepare(snap, invalid), Err(DexError::BadRules));
    }
    assert_eq!(
        prepare(
            Snapshot {
                block_time: 0,
                ..snap
            },
            publication
        ),
        Err(DexError::BadSourceTime)
    );
    for (received_ms, previous) in [
        (ms - 1, None),
        (ms, Some(t)),
        (ms + 29_991, None),
        (ms + 31_000, None),
    ] {
        assert!(prepare(
            snap,
            Publication {
                published_at_ms: received_ms,
                last_observed_at: previous,
                ..publication
            }
        )
        .unwrap()
        .is_none());
    }
    assert!(prepare(
        snap,
        Publication {
            published_at_ms: ms + 29_990,
            ..publication
        }
    )
    .unwrap()
    .is_some());
    assert_eq!(
        prepare(
            snap,
            Publication {
                last_observed_at: t.checked_add(1),
                ..publication
            }
        ),
        Err(DexError::BackwardsSourceTime)
    );
    for wrong in [
        NativeBinding {
            yes_market: dex.asks,
            ..binding
        },
        NativeBinding {
            yes_mint: listing.token,
            ..binding
        },
        NativeBinding {
            no_mint: yes,
            ..binding
        },
        NativeBinding {
            vault: dex.market,
            ..binding
        },
        NativeBinding {
            cluster_tag: engine::CLUSTER_B,
            ..binding
        },
    ] {
        assert_eq!(
            snap.prepare_observation(&wrong, &listing, publication),
            Err(DexError::WrongIdentity)
        );
    }
    let foreign_side = Snapshot {
        asks: DexAccount {
            owner: eros_engine::ID,
            ..snap.asks
        },
        ..snap
    };
    assert_eq!(
        prepare(foreign_side, publication),
        Err(DexError::WrongIdentity)
    );
    let replaced_side = Snapshot {
        bids: DexAccount {
            key: dex.asks,
            ..snap.bids
        },
        ..snap
    };
    assert_eq!(
        prepare(replaced_side, publication),
        Err(DexError::WrongIdentity)
    );
    let mut at_schedule = listing;
    at_schedule.scheduled_t = t;
    assert_eq!(
        snap.prepare_observation(&binding, &at_schedule, publication),
        Err(DexError::WrongIdentity)
    );
    at_schedule.index_rules_hash = binding.rules_hash(&market, &at_schedule);
    assert!(snap
        .prepare_observation(&binding, &at_schedule, publication)
        .unwrap()
        .is_none());

    std::mem::swap(&mut spot.svm, &mut perp.svm);
    assert_eq!(
        perp.engine(&k.market).price.source_last_sequence,
        6,
        "withheld snapshots never reached ingress"
    );
    // FastTestnet requires a 60-second INDEX window and carries for 120 seconds.
    perp.set_time(i64::try_from(t + 60).unwrap());
    let covered = risk_context(&mut perp, &k);
    assert!(covered.index_ok);
    assert_eq!(covered.index_wad, engine::le(mid));
    perp.set_time(i64::try_from(t + 121).unwrap());
    let expired = risk_context(&mut perp, &k);
    assert!(!expired.index_ok);
    assert_eq!(expired.index_wad, engine::le(0));
    assert_eq!(
        expired.admission,
        eros_math::lifecycle::Admission::None as u8
    );
}
