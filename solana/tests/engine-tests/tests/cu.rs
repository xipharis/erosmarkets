//! CP05 compute units (SD-03, SD-03a, SD-03b, SD-03c). The tour (every instruction) plus the
//! worst cases of the bounded work: a taker examining `maxFills` makers (fills, self-trades and
//! failing makers, on a 1x and on a leveraged market, with the taker-cap halvings), an oversized
//! request, and a liquidation at its examination cap. Every instruction must stay under the
//! transaction limit and within 5% of the committed snapshot `solana/snapshots/engine-cu.json`;
//! `EROS_CU_WRITE=1` rewrites it.
mod support;

use eros_engine::generated::EngineEvent as E;
use eros_engine::instructions::trade::{MAX_BATCH_FILLS, MAX_BATCH_PLACES};
use eros_engine::state::{DEFAULT_MAX_FILLS, MAX_HALVINGS, MAX_LIQ_EXAMINATIONS, MAX_ROLL_PAGES};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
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
        cu < u64::from(CU_LIMIT),
        "{name}: {cu} CU is over the limit"
    );
}

/// 1x: one self-trade and one expired maker in front of two fills (`maxFills` examined).
fn worst_mixed(env: &mut Env) -> u64 {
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
    m.compute_units_consumed
}

/// 1x: `maxFills` makers, each filled.
fn worst_fills(env: &mut Env) -> u64 {
    let n = usize::from(DEFAULT_MAX_FILLS);
    let (k, ws) = env.trading_market(n + 1, 256);
    for (i, w) in ws[1..=n].iter().enumerate() {
        let ix = env.ix_place(&w.pubkey(), &k, place(2, false, 501 + i as u16, 10));
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let i = env.ix_place(&ws[0].pubkey(), &k, place(1, true, 540, 10 * n as u64));
    let m = env.ok("place_order (worst: 4 fills)", &[i], &[&ws[0]]);
    assert_eq!(examined(&m).0, n, "the taker fills maxFills makers");
    m.compute_units_consumed
}

/// A leveraged market (reserve 100M USDC, so IM binds before the deficit cap) with taker `a`
/// (1,000 USDC, id 2) and `makers` (1B USDC each, ids 3..).
fn lev_market(env: &mut Env, makers: usize) -> (Lev, Keypair, Vec<Keypair>) {
    let (a, a_t) = env.fast_wallet(1_000);
    let ms: Vec<(Keypair, Pk)> = (0..makers)
        .map(|_| env.fast_wallet(1_000_000_000))
        .collect();
    let mut tr: Vec<(&Keypair, Pk, u64)> = vec![(&a, a_t, 1_000)];
    for (w, t) in &ms {
        tr.push((w, *t, 1_000_000_000));
    }
    let lev = leveraged_market(env, 100_000_000, &tr);
    (lev, a, ms.into_iter().map(|(w, _)| w).collect())
}

/// Leveraged: `maxFills` makers of 4,000,000 / `maxFills` lots each, all filled, by a request
/// `MAX_HALVINGS` halvings above what the taker may hold, so the halving search runs to the cap
/// before the fills.
fn lev_fills_halving(env: &mut Env) -> u64 {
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
    m.compute_units_consumed
}

/// Leveraged: the taker's own order and expired makers fill the whole examination budget.
fn lev_failing(env: &mut Env) -> u64 {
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
    m.compute_units_consumed
}

/// Leveraged: a keeper liquidates a below-maintenance long at the examination cap, naming an
/// ineligible partner first, so the pair check runs before the book close.
fn lev_liquidation(env: &mut Env) -> u64 {
    lev_liquidation_at(env).0
}

fn lev_liquidation_at(env: &mut Env) -> (u64, Lev, Keypair) {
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
    (m.compute_units_consumed, lev, keeper)
}

/// SD-03e: a leveraged batch at its place and fill bounds: every place crosses
/// `MAX_BATCH_FILLS / MAX_BATCH_PLACES` makers of its own, and the first spends the instruction's
/// whole halving budget; the others fit as sent.
fn lev_batch_max(env: &mut Env) -> u64 {
    let n = MAX_BATCH_PLACES;
    let per = MAX_BATCH_FILLS as usize / n;
    let (lev, a, ms) = lev_market(env, n * per);
    for (i, w) in ms.iter().enumerate() {
        let ix = env.ix_place(
            &w.pubkey(),
            &lev.k,
            place(2, false, 501 + i as u16, 200_000),
        );
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
    let places: Vec<_> = (0..n)
        .map(|i| {
            let size = if i == 0 {
                4_100_000u64 << MAX_HALVINGS
            } else {
                200_000 * per as u64
            };
            // Place i reaches the makers at 501 + per * i .. 501 + per * (i + 1) - 1.
            let mut p = place(1, true, 501 + (per * (i + 1) - 1) as u16, size);
            p.max_fills = per as u8;
            p
        })
        .collect();
    let i = env.ix_trade(
        &a.pubkey(),
        &lev.k,
        eros_engine::instruction::Batch {
            cancels: vec![],
            places,
        },
    );
    let m = env.ok(
        "batch (leveraged: max places + max fills + max halvings)",
        &[i],
        &[&a],
    );
    assert_eq!(examined(&m).0, n * per, "every maker filled");
    assert_eq!(filled(&m), 200_000 * (n * per) as u64);
    m.compute_units_consumed
}

/// SD-03d: one `roll_pages` call at its page bound, every participant holding a position (pairs
/// trade 100 lots at 0.500 on a 1x market).
fn roll_pages_max(env: &mut Env) -> u64 {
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
    m.compute_units_consumed
}

/// Sweeps at the page bound (32 accounts, the EVM `MAX_PAGE`): a 1x market resolving in a day,
/// 34 traders each holding a position, one page of each sweep: a rollover page, the floor sweep at
/// T − 12 h, the halt snapshot chunk and, after YES, the payout chunk. Returns the largest.
fn sweeps_32(env: &mut Env) -> u64 {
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
    let mut worst = 0;
    let mut page = |env: &mut Env, name: &str, i: Instruction| {
        let m = env.ok(name, &[i], &[]);
        worst = worst.max(m.compute_units_consumed);
        m
    };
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
    let m = page(env, "roll_page (32 accounts)", i);
    assert_eq!(returned(&m), [0], "more than one page of participants");
    env.roll_rest(&k);
    // The floor sweep at T - 12 h.
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: PAGE });
    page(env, "floor_sweep (32 accounts)", i);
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
    let m = page(env, "prepare_snapshot_chunk (32 accounts)", i);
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
    let m = page(env, "prepare_payout_chunk (32 accounts)", i);
    assert_eq!(
        u64::from_le_bytes(returned(&m)[..8].try_into().unwrap()),
        PAGE
    );
    worst
}

/// SD-03: every sweep at its page bound (32 accounts) fits one transaction.
#[test]
fn sweep_chunk_at_max_accounts_fits_cu_limit() {
    let mut env = Env::new();
    sweeps_32(&mut env);
    for (k, v) in &env.cu {
        if k.ends_with("(32 accounts)") {
            under_limit(k, *v);
        }
    }
    assert_eq!(
        env.cu
            .keys()
            .filter(|k| k.ends_with("(32 accounts)"))
            .count(),
        4
    );
}

/// SD-03, SD-03a, SD-03b: a taker at the examination bound, on a 1x and a leveraged market,
/// with fills, self-trades, expired makers and the halving search, fits one transaction; a
/// taker asking for more examinations than the book allows is refused.
#[test]
fn taker_with_max_fills_failing_makers_fits_cu_limit() {
    for (name, f) in [
        ("1x mixed", worst_mixed as fn(&mut Env) -> u64),
        ("1x fills", worst_fills),
        ("leveraged fills + halving", lev_fills_halving),
        ("leveraged failing makers", lev_failing),
        ("leveraged batch", lev_batch_max),
        ("roll_pages", roll_pages_max),
    ] {
        let mut env = Env::new();
        under_limit(name, f(&mut env));
    }
    let mut env = Env::new();
    let (k, ws) = env.trading_market(1, 256);
    let mut p = place(1, true, 540, 10);
    p.max_fills = DEFAULT_MAX_FILLS + 1;
    let i = env.ix_place(&ws[0].pubkey(), &k, p);
    env.fails(
        "place_order (max_fills + 1)",
        &[i],
        &[&ws[0]],
        "BadMaxFills",
    );
}

/// SD-03a: a request the halving search can bring within the taker's limit inside the cap is
/// downsized and fills; one that needs more halvings than the cap is rejected without a fill,
/// with the reason the last size tried failed (as EVM `_halve`: here the taker's capacity, IM),
/// and both fit one transaction.
#[test]
fn oversized_taker_request_rejected_or_downsized_within_budget() {
    let mut env = Env::new();
    let (lev, a, ms) = lev_market(&mut env, 1);
    let i = env.ix_place(&ms[0].pubkey(), &lev.k, place(2, false, 505, 4_000_000_000));
    env.ok("place_order (rest)", &[i], &[&ms[0]]);
    let now = env.now();
    feed_sealed(&mut env, &lev.k, now + 10, now + 80, Q / 2);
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
    under_limit("oversized, rejected", m.compute_units_consumed);
    // The largest request (u32::MAX lots) is rejected the same way.
    let i = env.ix_place(
        &a.pubkey(),
        &lev.k,
        place(1, true, 505, u64::from(u32::MAX)),
    );
    let m = env.ok("place_order (u32::MAX, rejected)", &[i], &[&a]);
    assert_eq!(filled(&m), 0);
    under_limit("u32::MAX, rejected", m.compute_units_consumed);
}

/// SD-03, SD-03c: a liquidation at its examination cap (pair check, then one book close) fits one
/// transaction; a larger examination budget is refused before any work.
#[test]
fn liquidation_at_max_examinations_fits_cu_limit() {
    let mut env = Env::new();
    let (cu, lev, keeper) = lev_liquidation_at(&mut env);
    under_limit("liquidation", cu);
    let i = ix_liquidate(&lev.k, &keeper.pubkey(), 2, MAX_LIQ_EXAMINATIONS + 1, 0);
    env.fails(
        "liquidate (2 examinations)",
        &[i],
        &[&keeper],
        "BadWorkBudget",
    );
}

#[test]
fn every_instruction_fits_and_matches_the_snapshot() {
    let mut measured: BTreeMap<String, u64> = BTreeMap::new();
    let mut env = Env::new();
    support::tour::tour(&mut env);
    measured.extend(env.cu.clone());
    for f in [
        worst_mixed as fn(&mut Env) -> u64,
        worst_fills,
        lev_fills_halving,
        lev_failing,
        lev_liquidation,
        sweeps_32,
        lev_batch_max,
        roll_pages_max,
    ] {
        let mut env = Env::new();
        f(&mut env);
        for (k, v) in env.cu {
            let e = measured.entry(k).or_insert(0);
            *e = (*e).max(v);
        }
    }
    measured.retain(|k, _| !k.starts_with("spl:"));
    for (k, v) in &measured {
        println!("| {k} | {v} |");
        assert!(*v < u64::from(CU_LIMIT), "{k}: {v} CU is over the limit");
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

/// CU optimisation: measure each work bound against a `bounds-probe` build (the EVM bounds:
/// `maxFills` 8, 64 halvings, 64 liquidation examinations), to find what fits one transaction.
/// Prints one line per case; asserts nothing. The batch cases always run; `EROS_PROBE_TAKER=1`
/// adds the single-taker and liquidation grids, `EROS_PROBE_ROLL=1` the rollover pages. Run against that build with a raised meter so a
/// case over 1.4M CU still reports its cost:
///   cargo-build-sbf … --features bounds-probe --sbf-out-dir target/bounds
///   EROS_ENGINE_SO=target/bounds/eros_engine.so EROS_CU_PROFILE=- \
///     cargo test -p eros-engine-tests --test cu probe_bounds -- --ignored --nocapture
#[test]
#[ignore]
fn probe_batch_shapes() {
    for (fills, h) in [
        (vec![2usize, 2, 2, 2], 8u32),
        (vec![2, 2, 2, 2], 4),
        (vec![2, 2, 1, 1], 8),
        (vec![2, 2, 1, 1], 4),
        (vec![2, 2, 2], 8),
        (vec![3, 3], 8),
        (vec![2, 2], 8),
    ] {
        let mut env = Env::new();
        let total: usize = fills.iter().sum();
        let (lev, a, ms) = lev_market(&mut env, total);
        for (i, w) in ms.iter().enumerate() {
            let ix = env.ix_place(
                &w.pubkey(),
                &lev.k,
                place(2, false, 501 + i as u16, 200_000),
            );
            env.ok("place_order (rest)", &[ix], &[w]);
        }
        let now = env.now();
        feed_sealed(&mut env, &lev.k, now + 10, now + 80, Q / 2);
        let mut at = 0usize;
        let places: Vec<_> = fills
            .iter()
            .enumerate()
            .map(|(i, f)| {
                at += f;
                let size = if i == 0 {
                    4_100_000u64 << h
                } else {
                    200_000 * *f as u64
                };
                let mut p = place(1, true, 501 + (at - 1) as u16, size);
                p.max_fills = *f as u8;
                p
            })
            .collect();
        let i = env.ix_trade(
            &a.pubkey(),
            &lev.k,
            eros_engine::instruction::Batch {
                cancels: vec![],
                places,
            },
        );
        match env.sim(&[i], &[&a]) {
            Ok(m) => println!(
                "SHAPE {fills:?} h={h} cu={} filled={}",
                m.compute_units_consumed,
                filled(&m)
            ),
            Err(e) => println!("SHAPE {fills:?} h={h} err={:?}", e.err),
        }
    }
}

#[test]
#[ignore = "measurement against a bounds-probe build; see the doc comment"]
fn probe_bounds() {
    // Leveraged taker: n makers of 4,000,000 / n lots each, all filled, by a request h halvings
    // above the 4,100,000 lots the taker may hold.
    let grid = std::env::var("EROS_PROBE_TAKER").is_ok();
    for n in [4usize, 5, 6, 7, 8].into_iter().filter(|_| grid) {
        for h in [0u32, 1, 2, 3, 4, 6, 8, 10] {
            let mut env = Env::new();
            let (lev, a, ms) = lev_market(&mut env, n);
            let each = 4_000_000 / n as u64;
            for (i, w) in ms.iter().enumerate() {
                let ix = env.ix_place(&w.pubkey(), &lev.k, place(2, false, 501 + i as u16, each));
                env.ok("place_order (rest)", &[ix], &[w]);
            }
            let now = env.now();
            feed_sealed(&mut env, &lev.k, now + 10, now + 80, Q / 2);
            let want = 4_100_000u64 << h;
            let mut p = place(1, true, 540, want);
            p.max_fills = n as u8;
            let i = env.ix_place(&a.pubkey(), &lev.k, p);
            match env.sim(&[i], &[&a]) {
                Ok(m) => println!(
                    "PROBE taker n={n} h={h} cu={} filled={} examined={:?}",
                    m.compute_units_consumed,
                    filled(&m),
                    examined(&m)
                ),
                Err(e) => println!("PROBE taker n={n} h={h} err={:?}", e.err),
            }
        }
    }
    // Leveraged batch: k crossing places by one taker (each max_fills 1, so k steps in all),
    // each against its own maker and each h halvings above what the taker may hold.
    for k in [4usize, 6, 8] {
        for h in [0u32, 4, 8] {
            let mut env = Env::new();
            let (lev, a, ms) = lev_market(&mut env, k);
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
            let places: Vec<_> = (0..k)
                .map(|i| {
                    // At least h halvings each: the taker may hold ~4.1M lots in all.
                    let mut p = place(1, true, 501 + i as u16, 4_100_000u64 << h);
                    p.max_fills = 1;
                    p
                })
                .collect();
            let i = env.ix_trade(
                &a.pubkey(),
                &lev.k,
                eros_engine::instruction::Batch {
                    cancels: vec![],
                    places,
                },
            );
            match env.sim(&[i], &[&a]) {
                Ok(m) => println!(
                    "PROBE batch k={k} h={h} cu={} filled={}",
                    m.compute_units_consumed,
                    filled(&m)
                ),
                Err(e) => println!("PROBE batch k={k} h={h} err={:?}", e.err),
            }
        }
    }
    if std::env::var("EROS_PROBE_ROLL").is_err() {
        return;
    }
    // Rollover: p pages of 32 participants, every one holding a position (pairs trade 100 lots
    // at 0.500 on a 1x market), in one roll_pages call.
    {
        let mut env = Env::new();
        let n = 32 * 5;
        let (k, ws) = env.trading_market(n, 256);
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
        for pages in [1u8, 2, 3, 4, 5] {
            let i = Env::ix_roll_pages(&k, epoch, 0, cursor, pages);
            match env.sim(&[i], &[]) {
                Ok(m) => println!(
                    "PROBE roll_pages pages={pages} cu={} ret={:?}",
                    m.compute_units_consumed,
                    returned(&m)
                ),
                Err(x) => println!("PROBE roll_pages pages={pages} err={:?}", x.err),
            }
        }
    }
    // Leveraged liquidation of a below-maintenance long with e examinations (the pair skipped,
    // then the market maker's bids, one order per examination).
    for e in [1u16, 2, 3, 4, 5, 6, 8].into_iter().filter(|_| grid) {
        let mut env = Env::new();
        let (b, b_t) = env.fast_wallet(1_000_000);
        let (a, a_t) = env.fast_wallet(1_000);
        let tr: Vec<(&Keypair, Pk, u64)> = vec![(&a, a_t, 1_000), (&b, b_t, 1_000_000)];
        let mut lev = leveraged_market(&mut env, 100_000, &tr);
        leveraged_long(&mut env, &lev, &a, &b, 2);
        let keeper = kp();
        env.svm.airdrop(&keeper.pubkey(), 10_000_000_000).unwrap();
        let _ = until_liquidatable(&mut env, &mut lev, &keeper, 2, 3);
        // e − 1 more 1,000-lot bids behind the 500-lot quote at the same tick, so each
        // examination closes into its own order and the position stays open.
        let idx = context(&env, &lev.k).index_wad;
        let p = u16::try_from(idx / eros_math::U256::from(Q / 1000)).unwrap();
        let mm = lev.mm.insecure_clone();
        for _ in 1..e {
            rest(
                &mut env,
                &lev.k,
                &mm,
                &mut lev.live,
                place(2, true, p - 10, 1_000),
            );
        }
        let i = ix_liquidate(&lev.k, &keeper.pubkey(), 2, e, 3);
        match env.sim(&[i], &[&keeper]) {
            Ok(m) => {
                let r = returned(&m);
                println!(
                    "PROBE liquidation e={e} cu={} book_lots={}",
                    m.compute_units_consumed,
                    u64::from_le_bytes(r[10..18].try_into().unwrap())
                );
            }
            Err(x) => println!("PROBE liquidation e={e} err={:?}", x.err),
        }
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
