//! CP05 compute units (SD-03, SD-03a, SD-03b, SD-03c). The tour (every instruction) plus the
//! worst cases of the bounded work: a taker examining `maxFills` makers (fills, self-trades and
//! failing makers, on a 1x and on a leveraged market, with the taker-cap halvings), an oversized
//! request, and a liquidation at its examination cap. Every instruction must stay under the
//! transaction limit and within 5% of the committed snapshot `solana/snapshots/engine-cu.json`;
//! `EROS_CU_WRITE=1` rewrites it.
mod support;

use eros_engine::generated::EngineEvent as E;
use eros_engine::instructions::trade::MAX_BATCH_FILLS;
use eros_engine::state::{DEFAULT_MAX_FILLS, MAX_HALVINGS, MAX_LIQ_EXAMINATIONS, MAX_ROLL_PAGES};
use eros_risk::state::MAX_RESERVE_HOLDERS;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use support::leverage::*;
use support::*;

const TOLERANCE_PCT: u64 = 5;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../snapshots/engine-cu.json")
}

fn examined(m: &litesvm::types::TransactionMetadata) -> (usize, usize, usize) {
    let ev = engine_events(m);
    let fills = ev.iter().filter(|e| matches!(e, E::Fill { .. })).count();
    let selfs = ev
        .iter()
        .filter(|e| matches!(e, E::OrderCancelled { reason: 1, .. }))
        .count();
    // Failing makers: pruned, or cancelled for any reason other than a self-trade.
    let pruned = ev
        .iter()
        .filter(|e| {
            matches!(e, E::MakerPruned { .. })
                || matches!(e, E::OrderCancelled { reason, .. } if *reason != 1)
        })
        .count();
    (fills, selfs, pruned)
}

fn filled(m: &litesvm::types::TransactionMetadata) -> u64 {
    engine_events(m)
        .iter()
        .map(|e| match e {
            E::Fill { size, .. } => *size,
            _ => 0,
        })
        .sum()
}

fn under_limit(name: &str, cu: u64) {
    println!("{name}: {cu} CU");
    assert!(
        cu <= u64::from(CU_LIMIT) * 9 / 10,
        "{name}: {cu} CU lacks the required 10% headroom"
    );
}

/// 1x: one self-trade and one expired maker in front of two fills (`maxFills` examined).
fn worst_mixed(env: &mut Env) {
    let (k, ws) = env.trading_market(4, 256);
    let taker = &ws[0];
    let i = env.ix_place(&taker.pubkey(), &k, place(2, false, 501, 10));
    env.ok("place_order (rest)", &[i], &[taker]);
    let slot = env
        .svm
        .get_sysvar::<anchor_lang::solana_program::clock::Clock>()
        .slot;
    let mut p = place(2, false, 502, 10);
    p.expiry_slot = slot + 1;
    let i = env.ix_place(&ws[1].pubkey(), &k, p);
    env.ok("place_order (rest)", &[i], &[&ws[1]]);
    for (n, w) in ws[2..4].iter().enumerate() {
        let i = env.ix_place(&w.pubkey(), &k, place(2, false, 503 + n as u16, 10));
        env.ok("place_order (rest)", &[i], &[w]);
    }
    for _ in 0..3 {
        env.next_slot();
    }
    let i = env.ix_place(&taker.pubkey(), &k, place(1, true, 540, 1000));
    let m = env.ok(
        "place_order (worst: 1 self + 1 expired + 2 fills)",
        &[i],
        &[taker],
    );
    assert_eq!(
        examined(&m),
        (2, 1, 1),
        "a self-trade and a failing maker in front of two fills"
    );
}

/// 1x: `maxFills` makers, each filled.
fn worst_fills(env: &mut Env) {
    let n = usize::from(DEFAULT_MAX_FILLS);
    let (k, ws) = env.trading_market(n + 1, 256);
    for (i, w) in ws[1..=n].iter().enumerate() {
        let ix = env.ix_place(&w.pubkey(), &k, place(2, false, 501 + i as u16, 10));
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let i = env.ix_place(&ws[0].pubkey(), &k, place(1, true, 540, 10 * n as u64));
    let m = env.ok("place_order (worst: 8 fills)", &[i], &[&ws[0]]);
    assert_eq!(examined(&m).0, n, "the taker fills maxFills makers");
}

/// Leveraged: `maxFills` makers of 4,000,000 / `maxFills` lots each, all filled, by a request
/// `MAX_HALVINGS` halvings above what the taker may hold, so the halving search runs to the cap
/// before the fills.
fn lev_fills_halving(env: &mut Env) {
    let n = usize::from(DEFAULT_MAX_FILLS);
    let (lev, a, ms) = lev_market(env, n);
    let each = 4_000_000 / n as u64;
    for (i, w) in ms.iter().enumerate() {
        let ix = env.ix_place(&w.pubkey(), &lev.k, place(2, false, 501 + i as u16, each));
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
    // 4.1M lots pass; 4.1M * 2^MAX_HALVINGS need every halving.
    let want = 4_100_000u64 << MAX_HALVINGS;
    let i = env.ix_place(&a.pubkey(), &lev.k, place(1, true, 540, want));
    let m = env.ok(
        "place_order (leveraged: max fills + max halvings)",
        &[i],
        &[&a],
    );
    assert_eq!(examined(&m).0, n, "every examined maker filled");
    assert_eq!(filled(&m), each * n as u64);
}

/// Leveraged: the taker's own order and expired makers fill the whole examination budget.
fn lev_failing(env: &mut Env) {
    let n = usize::from(DEFAULT_MAX_FILLS);
    let (lev, a, ms) = lev_market(env, n);
    let i = env.ix_place(&a.pubkey(), &lev.k, place(2, false, 501, 1_000));
    env.ok("place_order (rest)", &[i], &[&a]);
    let slot = env
        .svm
        .get_sysvar::<anchor_lang::solana_program::clock::Clock>()
        .slot;
    for (i, w) in ms[..n - 1].iter().enumerate() {
        let mut p = place(2, false, 502 + i as u16, 1_000_000);
        p.expiry_slot = slot + 1;
        let ix = env.ix_place(&w.pubkey(), &lev.k, p);
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
    let i = env.ix_place(&a.pubkey(), &lev.k, place(1, true, 540, 4_000_000));
    let m = env.ok(
        "place_order (leveraged: 1 self + max - 1 expired)",
        &[i],
        &[&a],
    );
    assert_eq!(examined(&m), (0, 1, n - 1), "nothing but failing makers");
}

/// Leveraged: a keeper liquidates a below-maintenance long at the examination cap, naming an
/// ineligible partner first, so the pair check runs before the book close.
fn lev_liquidation(env: &mut Env) {
    let (b, b_t) = env.fast_wallet(1_000_000);
    let (a, a_t) = env.fast_wallet(1_000);
    let tr: Vec<(&Keypair, Pk, u64)> = vec![(&a, a_t, 1_000), (&b, b_t, 1_000_000)];
    let mut lev = leveraged_market(env, 100_000, &tr);
    leveraged_long(env, &lev, &a, &b, 2);
    let keeper = kp();
    env.svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
    // Partner 3 (`b`, short and in profit) is not eligible: the pair is skipped.
    let i = until_liquidatable(env, &mut lev, &keeper, 2, 3);
    // MAX_LIQ_EXAMINATIONS - 1 more 1,000-lot bids behind the 500-lot quote at its tick, so each
    // examination closes into its own order and the position stays open (the worst case).
    let p =
        u16::try_from(context(env, &lev.k).index_wad / eros_math::U256::from(Q / 1000)).unwrap();
    let mm = lev.mm.insecure_clone();
    for _ in 1..MAX_LIQ_EXAMINATIONS {
        rest(
            env,
            &lev.k,
            &mm,
            &mut lev.live,
            place(2, true, p - 10, 1_000),
        );
    }
    let m = env.ok(
        "liquidate (leveraged: pair skipped + max book examinations)",
        &[i],
        &[&keeper],
    );
    let closed = u64::from_le_bytes(returned(&m)[10..18].try_into().unwrap());
    assert_eq!(
        closed,
        500 + 1_000 * u64::from(MAX_LIQ_EXAMINATIONS - 1),
        "every examination closed into its own bid"
    );
    let ev = engine_events(&m);
    assert!(ev.iter().any(|e| matches!(e, E::PairSkipped { .. })));
    assert!(u64::from_le_bytes(returned(&m)[10..18].try_into().unwrap()) > 0);
    // Add a full page of leveraged longs. Each spends 1,100 USDC with only 1,000 allocated,
    // so its NO endpoint is deficient before the backing-floor sweep.
    let mut floor_traders = Vec::new();
    for _ in 0..32 {
        let (w, token) = env.fast_wallet(1_000);
        let ixs = [
            env.ix_deposit(&w.pubkey(), &token, 1_000 * USDC),
            env.ix_allocate(&w.pubkey(), &lev.k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[&w]);
        floor_traders.push(w);
    }
    let lots = (1_100 * USDC).div_ceil(u64::from(p));
    let i = env.ix_place(&b.pubkey(), &lev.k, place(2, false, p, lots * 32));
    env.ok("place_order (rest)", &[i], &[&b]);
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, u128::from(p) * Q / 1_000);
    for (n, w) in floor_traders.iter().enumerate() {
        let i = env.ix_place(&w.pubkey(), &lev.k, place(1, true, p, lots));
        let m = env.ok("place_order (take)", &[i], &[w]);
        assert_eq!(filled(&m), lots);
        assert!(
            trader_row(env, &lev.k, n as u32 + 4)
                .acct
                .value
                .cash_q
                .get()
                < eros_math::I256::ZERO
        );
    }
    // SD-03d over leveraged positions (36 participants, so 2 pages): every rollover up to the
    // floor runs through `roll_pages` calls at its page bound.
    let floor = env.engine(&lev.k.market).acct.scheduled_t as i64 - 43_200;
    loop {
        let e = env.engine(&lev.k.market);
        if e.acct.epoch.end as i64 > floor {
            break;
        }
        env.set_time(e.acct.epoch.end as i64);
        let i = Env::ix_roll_pages(
            &lev.k,
            e.acct.epoch.id,
            e.acct.work,
            e.acct.cursor,
            MAX_ROLL_PAGES,
        );
        env.ok("roll_pages (leveraged market, max pages)", &[i], &[]);
    }
    env.set_time(floor);
    let i = env.ix_keep(
        &lev.k,
        eros_engine::instruction::FloorSweep { max_accounts: 3 },
    );
    env.ok("floor_sweep", &[i], &[]);
    let i = env.ix_keep(
        &lev.k,
        eros_engine::instruction::FloorSweep { max_accounts: 32 },
    );
    let sweep = env.ok("floor_sweep (32 leveraged takeovers)", &[i], &[]);
    assert_eq!(
        engine_events(&sweep)
            .iter()
            .filter(|e| matches!(e, E::AccountTakenOver { .. }))
            .count(),
        32
    );
    assert_eq!(returned(&sweep), [eros_risk::liquidation::FLOOR_RECONCILED]);
    assert_eq!(trader_row(env, &lev.k, 2).acct.value.lots.get(), 0);
    // Fees remain assigned to the keeper through the halt, then are reclassified into its
    // vault escrow and withdrawn in whole atoms.
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(
        &res.pubkey(),
        &lev.k,
        eros_engine::instruction::Settle { outcome: 1 },
    );
    env.ok("settle", &[i], &[&res]);
    loop {
        let i = env.ix_keep(
            &lev.k,
            eros_engine::instruction::PrepareSnapshotChunk { max_accounts: 32 },
        );
        if returned(&env.ok("prepare_snapshot_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    loop {
        let i = env.ix_prepare_payout(&lev.k, 32);
        if returned(&env.ok("prepare_payout_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(&lev.k, eros_engine::instruction::FinishPreparation {});
    env.ok("finish_preparation", &[i], &[]);
    let i = ix(
        eros_engine::accounts::WithdrawKeeper {
            keeper: keeper.pubkey(),
            core: Env::core(&lev.k),
            global: global_pda(),
            collateral_vault: vault_pda(),
            keeper_vault: vault_account_pda(&keeper.pubkey()),
            keeper_ledger: keeper_pda(&lev.k.market, &keeper.pubkey()),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        eros_engine::instruction::WithdrawKeeper {},
    );
    let paid = env.ok("withdraw_keeper (earned fees)", &[i], &[&keeper]);
    assert!(engine_events(&paid)
        .iter()
        .any(|e| matches!(e, E::FeesPaid { .. })));
}

/// A conservative profile makes both opposite positions deficient. The smaller short is
/// paired first; the long remains deficient and consumes all three book examinations.
fn lev_pair_liquidation(env: &mut Env) {
    use eros_engine::instruction as ixn;
    let (a, at) = env.fast_wallet(1_000);
    let (b, bt) = env.fast_wallet(1_000_000);
    let (s, st) = env.fast_wallet(100);
    let mut lev = leveraged_market(
        env,
        100_000,
        &[(&a, at, 1_000), (&b, bt, 1_000_000), (&s, st, 100)],
    );
    for (maker, taker, buy, lots) in [(&b, &a, true, 4_000_000), (&b, &s, false, 400_000)] {
        let i = env.ix_place(&maker.pubkey(), &lev.k, place(2, !buy, 500, lots));
        env.ok("place_order (rest)", &[i], &[maker]);
        let now = env.now();
        feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
        let i = env.ix_place(&taker.pubkey(), &lev.k, place(1, buy, 500, lots));
        let m = env.ok("place_order (take)", &[i], &[taker]);
        assert_eq!(filled(&m), lots);
    }
    let mut profile = calibrated_5x();
    profile.h0_secs.set(86_400u64.into());
    stage_profile(env, &lev.k, &profile);
    let mon = env.monitor.insecure_clone();
    let i = ix(
        eros_engine::accounts::Monitor {
            caller: mon.pubkey(),
            core: Env::core(&lev.k),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::RaiseHazards {
            h0: le(Q),
            h1: le(Q),
        },
    );
    env.ok("raise_hazards", &[i], &[&mon]);
    let end = env.engine(&lev.k.market).acct.epoch.end as i64;
    feed_sealed(env, &lev.k, end - 70, end - 10, Q / 2);
    let mm = lev.mm.insecure_clone();
    cancel_each(env, &lev.k, &mm, &mut lev.live);
    feed_sealed(env, &lev.k, end, end, Q / 2);
    env.roll(&lev.k);
    let i = ix(
        eros_engine::accounts::Monitor {
            caller: mon.pubkey(),
            core: Env::core(&lev.k),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::ClearReduceOnly { reason: [0; 32] },
    );
    env.ok("clear_reduce_only", &[i], &[&mon]);
    quote(env, &lev.k, &mm, &mut lev.live, 500, 500);
    for _ in 1..MAX_LIQ_EXAMINATIONS {
        rest(env, &lev.k, &mm, &mut lev.live, place(2, true, 490, 1_000));
    }
    feed_sealed(env, &lev.k, end + 10, end + 80, Q / 2);
    let keeper = kp();
    env.svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
    let i = ix_liquidate(&lev.k, &keeper.pubkey(), 2, MAX_LIQ_EXAMINATIONS, 4);
    let m = env.ok(
        "liquidate (leveraged: pair matched + max book examinations)",
        &[i],
        &[&keeper],
    );
    assert!(
        engine_events(&m)
            .iter()
            .any(|e| matches!(e, E::PairReduction { lots: 400_000, .. })),
        "{:?}",
        engine_events(&m)
    );
    assert_eq!(
        u64::from_le_bytes(returned(&m)[10..18].try_into().unwrap()),
        2_500
    );
    // The paired short is flat and clears its grace on the next touch. A subsequent abrupt
    // index move exercises the monitor's automatic movement restriction.
    quote(env, &lev.k, &mm, &mut lev.live, 500, 500);
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 320, Q / 2);
    let i = env.ix_keep(&lev.k, ixn::Touch { trader: 4 });
    let m = env.ok("touch (restored health)", &[i], &[]);
    assert!(engine_events(&m)
        .iter()
        .any(|e| matches!(e, E::GraceCleared { trader: 4 })));
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 10, 7 * Q / 10);
}

/// SD-03e: a leveraged batch at its place and fill bounds ([`lev_batch`]).
fn lev_batch_max(env: &mut Env) {
    let (lev, a, cancels, places) = lev_batch(env);
    let i = env.ix_trade(
        &a.pubkey(),
        &lev.k,
        eros_engine::instruction::Batch { cancels, places },
    );
    let m = env.ok(
        "batch (leveraged: 5 cancels + max places + max fills + max halvings)",
        &[i],
        &[&a],
    );
    assert_eq!(
        examined(&m).0,
        MAX_BATCH_FILLS as usize,
        "every maker filled"
    );
    assert_eq!(filled(&m), 200_000 * u64::from(MAX_BATCH_FILLS));
}

/// SD-46: one `view_usable_release` call at its step bound on a leveraged market: a 1B USDC maker short against a
/// leveraged long, whose bracket needs ~50 steps, so the first call runs all `MAX_RELEASE_STEPS` and stays open.
fn lev_usable_release(env: &mut Env) {
    use anchor_lang::AnchorDeserialize;
    use eros_engine::view::{UsableRelease, MAX_RELEASE_STEPS};
    let (lev, a, ms) = lev_market(env, 1);
    leveraged_long(env, &lev, &a, &ms[0], 2);
    let i = env.ix_read(
        &lev.k,
        eros_engine::instruction::ViewUsableRelease {
            trader: 3,
            lo: 0,
            hi: u64::MAX,
        },
    );
    let m = env.ok("view_usable_release (leveraged, max steps)", &[i], &[]);
    let r = UsableRelease::deserialize(&mut &returned(&m)[..]).unwrap();
    assert!(
        r.lo < r.hi,
        "{MAX_RELEASE_STEPS} steps leave the search open"
    );
}

/// SD-03d: one `roll_pages` call at its page bound, every participant holding a position (pairs
/// trade 100 lots at 0.500 on a 1x market).
fn roll_pages_max(env: &mut Env) {
    let pages = usize::from(MAX_ROLL_PAGES);
    let (k, ws) = env.trading_market(32 * pages, 256);
    for pr in ws.chunks(2) {
        let i = env.ix_place(&pr[0].pubkey(), &k, place(2, false, 500, 100));
        env.ok("place_order (rest)", &[i], &[&pr[0]]);
        let i = env.ix_place(&pr[1].pubkey(), &k, place(1, true, 500, 100));
        env.ok("place_order (take)", &[i], &[&pr[1]]);
    }
    let end = env.engine(&k.market).acct.epoch.end as i64;
    env.set_time(end);
    let e = env.engine(&k.market);
    let (epoch, cursor) = (e.acct.epoch.id, e.acct.cursor);
    let i = Env::ix_roll_pages(&k, epoch, 0, cursor, MAX_ROLL_PAGES);
    let m = env.ok("roll_pages (max pages x 32 accounts)", &[i], &[]);
    assert_eq!(returned(&m)[0], MAX_ROLL_PAGES, "every page full");
}

/// Sweeps at the page bound (32 accounts, the EVM `MAX_PAGE`): a 1x market resolving in a day,
/// 34 traders each holding a position, one page of each sweep: a rollover page, the floor sweep at
/// T − 12 h, the halt snapshot chunk and, after YES, the payout chunk. The reserve has the maximum
/// 256 holders, so `finish_preparation` runs all 8 reserve pages of 32 in one instruction.
fn sweeps_32(env: &mut Env) {
    use eros_engine::instruction as ixn;
    const PAGE: u64 = 32;
    env.init_global();
    let t0 = env.now();
    let t = t0 + 86_400;
    let k = env.new_market_with(1, 256, |l| {
        l.scheduled_t = t as u64;
        l.deployment_cap_x = le(1);
        l.max_liq_lots_per_slot = 0;
    });
    let (lp, lp_t) = env.fast_wallet(100_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 100_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 100_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    for _ in 1..MAX_RESERVE_HOLDERS {
        let (h, ht) = env.fast_wallet(1);
        let ixs = [
            env.ix_deposit(&h.pubkey(), &ht, USDC),
            env.ix_allocate_reserve(&h.pubkey(), &k, USDC),
        ];
        env.ok("deposit+allocate_reserve", &ixs, &[&h]);
    }
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    let mut ws = Vec::new();
    for _ in 0..34 {
        let (w, tk) = env.fast_wallet(100);
        let ixs = [
            env.ix_deposit(&w.pubkey(), &tk, 100 * USDC),
            env.ix_allocate(&w.pubkey(), &k, 100 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[&w]);
        ws.push(w);
    }
    env.feed(&k, t0, t0 + 60, Q / 2);
    // Every trader holds a position: pairs trade 100 lots at 0.500, fully backed.
    for p in ws.chunks(2) {
        let i = env.ix_place(&p[0].pubkey(), &k, place(2, false, 500, 100));
        env.ok("place_order (rest)", &[i], &[&p[0]]);
        let i = env.ix_place(&p[1].pubkey(), &k, place(1, true, 500, 100));
        env.ok("place_order (take)", &[i], &[&p[1]]);
    }
    // One rollover page of 32 participants.
    let end = env.engine(&k.market).acct.epoch.end as i64;
    env.set_time(end);
    let i = env.ix_keep(&k, ixn::BeginRollover {});
    env.ok("begin_rollover", &[i], &[]);
    let i = env.ix_keep(
        &k,
        ixn::RollPage {
            maximum: PAGE as u8,
        },
    );
    let m = env.ok("roll_page (32 accounts)", &[i], &[]);
    assert_eq!(returned(&m), [0], "more than one page of participants");
    env.roll_rest(&k);
    // The floor sweep at T - 12 h.
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: PAGE });
    env.ok("floor_sweep (32 accounts)", &[i], &[]);
    // The sweep holds more than one page; finish it (a rollover waits for it).
    loop {
        let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: PAGE });
        let m = env.ok("floor_sweep", &[i], &[]);
        if returned(&m) == [eros_risk::liquidation::FLOOR_RECONCILED] {
            break;
        }
    }
    // Halt at T, a snapshot chunk, YES, a payout chunk.
    env.advance(&k, t - 3_600);
    env.set_time(t);
    let i = env.ix_keep(&k, ixn::MaterializeScheduledHalt {});
    env.ok("materialize_scheduled_halt", &[i], &[]);
    let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: PAGE });
    let m = env.ok("prepare_snapshot_chunk (32 accounts)", &[i], &[]);
    assert_eq!(
        u64::from_le_bytes(returned(&m)[..8].try_into().unwrap()),
        PAGE
    );
    loop {
        let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: PAGE });
        if returned(&env.ok("prepare_snapshot_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(&res.pubkey(), &k, ixn::Settle { outcome: 1 });
    env.ok("settle", &[i], &[&res]);
    let i = env.ix_prepare_payout(&k, PAGE);
    let m = env.ok("prepare_payout_chunk (32 accounts)", &[i], &[]);
    assert_eq!(
        u64::from_le_bytes(returned(&m)[..8].try_into().unwrap()),
        PAGE
    );
    loop {
        let i = env.ix_prepare_payout(&k, PAGE);
        if returned(&env.ok("prepare_payout_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(&k, ixn::FinishPreparation {});
    env.ok("finish_preparation (256 reserve holders)", &[i], &[]);
}

/// Latent/emergency paths: creation refuses funding in v1, and admission preserves backing.
/// Clear the zero-rate epoch's stop to exercise its inherited advance event, then inject a
/// frozen-allocation loss after the real halt. Payout/finish must keep claims closed.
fn insolvent_snapshot(env: &mut Env) {
    use eros_engine::instruction as ixn;
    use eros_engine::state::{ENGINE_BYTES, ENGINE_OFFSET};
    let (k, ws) = env.trading_market(1, 64);
    let mut m = env.engine(&k.market);
    assert_eq!(m.acct.epoch.rate.get(), eros_math::I256::ZERO);
    m.acct.epoch.stopped = 0;
    let mut account = env.svm.get_account(&k.market).unwrap();
    account.data[ENGINE_OFFSET..ENGINE_OFFSET + ENGINE_BYTES]
        .copy_from_slice(bytemuck::bytes_of(&m));
    env.svm.set_account(k.market, account).unwrap();
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(&res.pubkey(), &k, ixn::Settle { outcome: 1 });
    let m = env.ok("settle (latent zero-rate funding)", &[i], &[&res]);
    assert!(engine_events(&m).iter().any(|e| matches!(e,
        E::FundingAdvanced { funding_f_q, flow_q, reserve_payment_q, .. }
        if *funding_f_q == [0; 32] && *flow_q == [0; 32] && *reserve_payment_q == [0; 32]
    )));
    let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: 32 });
    env.ok("prepare_snapshot_chunk", &[i], &[]);
    let mut m = env.engine(&k.market);
    m.settle.frozen_allocation_q.set(eros_math::U256::ZERO);
    let mut account = env.svm.get_account(&k.market).unwrap();
    account.data[ENGINE_OFFSET..ENGINE_OFFSET + ENGINE_BYTES]
        .copy_from_slice(bytemuck::bytes_of(&m));
    env.svm.set_account(k.market, account).unwrap();
    let i = env.ix_prepare_payout(&k, 32);
    env.ok("prepare_payout_chunk (insolvent snapshot)", &[i], &[]);
    let i = env.ix_keep(&k, ixn::FinishPreparation {});
    let m = env.ok("finish_preparation (recovery required)", &[i], &[]);
    assert_eq!(returned(&m), [0]);
    assert!(engine_events(&m)
        .iter()
        .any(|e| matches!(e, E::RecoveryRequired { .. })));
    let mint = env.mint;
    let token = env.token_account(&mint, &ws[0].pubkey(), 0);
    let i = env.ix_claim(&ws[0].pubkey(), &token, &k);
    env.fails("claim (recovery required)", &[i], &[], "Unauthorized");
}

/// Work bounds are refused before matching or liquidation changes an account.
#[test]
fn excessive_fill_and_liquidation_budgets_are_refused() {
    let mut env = Env::new();
    let (k, ws) = env.trading_market(1, 64);
    let mut p = place(1, true, 540, 10);
    p.max_fills = DEFAULT_MAX_FILLS + 1;
    let i = env.ix_place(&ws[0].pubkey(), &k, p);
    env.fails(
        "place_order (max_fills + 1)",
        &[i],
        &[&ws[0]],
        "BadMaxFills",
    );
    let i = ix_liquidate(&k, &ws[0].pubkey(), 1, MAX_LIQ_EXAMINATIONS + 1, 0);
    env.fails(
        "liquidate (max_examinations + 1)",
        &[i],
        &[&ws[0]],
        "BadWorkBudget",
    );
}

/// SD-03a: a request the halving search can bring within the taker's limit inside the cap is
/// downsized and fills; one that needs more halvings than the cap is rejected without a fill,
/// with the reason the last size tried failed (as EVM `_halve`: here the taker's capacity, IM),
/// and both fit one transaction.
fn oversized_taker_request_rejected_or_downsized_within_budget(env: &mut Env) {
    let (lev, a, ms) = lev_market(env, 1);
    let i = env.ix_place(&ms[0].pubkey(), &lev.k, place(2, false, 505, 4_000_000_000));
    env.ok("place_order (rest)", &[i], &[&ms[0]]);
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
    // 8,388,606 lots fail and 4,194,303 pass. 2^30 - 1 lots reach 4,194,303 after exactly 8
    // halvings (each the floor of half), with 8,388,607 failing just before.
    const { assert!(MAX_HALVINGS == 8) };
    let want = (1u64 << 30) - 1;
    let i = env.ix_place(&a.pubkey(), &lev.k, place(1, true, 505, want));
    let m = env.sim(&[i], &[&a]).expect("downsized");
    assert_eq!(
        filled(&m),
        4_194_303,
        "downsized by exactly MAX_HALVINGS halvings"
    );
    under_limit("oversized, max halvings", m.compute_units_consumed);
    // One more halving would be needed: rejected inside the cap, for the last size's reason.
    let want = (1u64 << 31) - 1;
    let i = env.ix_place(&a.pubkey(), &lev.k, place(1, true, 505, want));
    let m = env.ok("place_order (oversized, rejected)", &[i], &[&a]);
    assert_eq!(filled(&m), 0);
    let capacity = eros_math::types::RejectCode::TakerCapacity as u8;
    assert!(
        engine_events(&m)
            .iter()
            .any(|e| matches!(e, E::OrderRejected { reason, .. } if *reason == capacity)),
        "{:?}",
        engine_events(&m)
    );
    // The largest request (u32::MAX lots) is rejected the same way.
    let i = env.ix_place(
        &a.pubkey(),
        &lev.k,
        place(1, true, 505, u64::from(u32::MAX)),
    );
    let m = env.ok("place_order (u32::MAX, rejected)", &[i], &[&a]);
    assert_eq!(filled(&m), 0);
    // A cancelled account epoch leaves the resting slot for the next taker to prune.
    let i = env.ix_trade(
        &ms[0].pubkey(),
        &lev.k,
        eros_engine::instruction::CancelAll {},
    );
    env.ok("cancel_all", &[i], &[&ms[0]]);
    let i = env.ix_place(&a.pubkey(), &lev.k, place(1, true, 505, 10));
    let m = env.ok("place_order (stale maker)", &[i], &[&a]);
    assert!(engine_events(&m)
        .iter()
        .any(|e| matches!(e, E::MakerPruned { .. })));
}

#[test]
fn every_instruction_fits_and_matches_the_snapshot() {
    let mut measured: BTreeMap<String, u64> = BTreeMap::new();
    let mut env = Env::new();
    support::tour::tour(&mut env);
    measured.extend(env.cu.clone());
    let mut events = env.events;
    for f in [
        worst_mixed as fn(&mut Env),
        worst_fills,
        lev_fills_halving,
        lev_failing,
        lev_liquidation,
        lev_pair_liquidation,
        sweeps_32,
        lev_batch_max,
        lev_usable_release,
        roll_pages_max,
        oversized_taker_request_rejected_or_downsized_within_budget,
        insolvent_snapshot,
    ] {
        let mut env = Env::new();
        f(&mut env);
        events.extend(env.events);
        for (k, v) in env.cu {
            let e = measured.entry(k).or_insert(0);
            *e = (*e).max(v);
        }
    }
    every_mapped_event_is_emitted_by_some_workflow(&events);
    if std::env::var_os("EROS_MEMO_SBF").is_some() {
        return; // every journey ran; the memo build's CU includes assertion overhead
    }
    measured.retain(|k, _| !k.starts_with("spl:"));
    for (k, v) in &measured {
        println!("| {k} | {v} |");
        under_limit(k, *v);
    }
    let path = snapshot_path();
    if std::env::var("EROS_CU_WRITE").is_ok() {
        let mut out = serde_json::Map::new();
        out.insert("limit".into(), CU_LIMIT.into());
        out.insert("tolerance_pct".into(), TOLERANCE_PCT.into());
        let units: serde_json::Map<String, serde_json::Value> = measured
            .iter()
            .map(|(k, v)| (k.clone(), (*v).into()))
            .collect();
        out.insert("units".into(), units.into());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&out).unwrap() + "\n").unwrap();
        return;
    }
    let snap: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path).expect("missing snapshot: run with EROS_CU_WRITE=1"),
    )
    .unwrap();
    let units = snap["units"].as_object().unwrap();
    for (k, v) in &measured {
        let old = units
            .get(k)
            .and_then(|x| x.as_u64())
            .unwrap_or_else(|| panic!("{k} is not in the snapshot: rerun with EROS_CU_WRITE=1"));
        assert!(
            *v * 100 <= old * (100 + TOLERANCE_PCT),
            "{k}: {v} CU, snapshot {old} (+{TOLERANCE_PCT}%)"
        );
    }
    for k in units.keys() {
        assert!(
            measured.contains_key(k),
            "{k} is in the snapshot but no longer measured"
        );
    }
}

/// SD-03e: the places of one batch share the instruction's halving budget. A request that needs
/// every halving downsizes and fills when it comes first; the same request after it finds no
/// budget left and is rejected without a fill, for its size's reason, although on its own it
/// downsizes and fills.
#[test]
fn batch_places_share_the_halving_budget() {
    let mut env = Env::new();
    let (lev, a, ms) = lev_market(&mut env, 3);
    for (i, w) in ms.iter().enumerate() {
        let ix = env.ix_place(
            &w.pubkey(),
            &lev.k,
            place(2, false, 501 + i as u16, 400_000),
        );
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let now = env.now();
    feed_sealed(&mut env, &lev.k, now + 10, now + 80, Q / 2);
    // The taker may hold ~4.1M lots: 4.1M * 2^8 needs every halving; 2M * 2^8 needs every
    // halving too, and still passes after the first place's 400,000 lots.
    let big = |tick: u16, lots: u64| {
        let mut p = place(1, true, tick, lots << MAX_HALVINGS);
        p.max_fills = 1;
        p
    };
    let i = env.ix_trade(
        &a.pubkey(),
        &lev.k,
        eros_engine::instruction::Batch {
            cancels: vec![],
            places: vec![big(501, 4_100_000), big(502, 2_000_000)],
        },
    );
    let m = env.ok("batch (shared budget)", &[i], &[&a]);
    assert_eq!(filled(&m), 400_000, "only the first place fills");
    let capacity = eros_math::types::RejectCode::TakerCapacity as u8;
    assert!(
        engine_events(&m)
            .iter()
            .any(|e| matches!(e, E::OrderRejected { reason, .. } if *reason == capacity)),
        "the second place is rejected: {:?}",
        engine_events(&m)
    );
    // The same request alone gets the whole budget.
    let i = env.ix_place(&a.pubkey(), &lev.k, big(502, 2_000_000));
    let m = env.ok("place_order (alone)", &[i], &[&a]);
    assert_eq!(filled(&m), 400_000, "alone it downsizes and fills");
}

/// SD-18: the existing workflows must exercise every IDL event variant, including the rare
/// liquidation and settlement branches. The byte is the decoded Borsh enum discriminant.
fn every_mapped_event_is_emitted_by_some_workflow(seen: &BTreeSet<u8>) {
    let idl = idl();
    let variants = idl["types"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "EngineEvent")
        .unwrap()["type"]["variants"]
        .as_array()
        .unwrap();
    let missing: Vec<_> = variants
        .iter()
        .enumerate()
        .filter(|(i, _)| !seen.contains(&u8::try_from(*i).unwrap()))
        .map(|(_, v)| v["name"].as_str().unwrap())
        .collect();
    assert!(
        missing.is_empty(),
        "events absent from workflows: {missing:?}"
    );
}
