//! CP05 compute units: the tour (every instruction) plus the worst-case `place_order`, a taker
//! that examines `maxFills` = 8 makers with its own orders and failing (expired) makers in front
//! of the fills. Every instruction must stay under the transaction limit and within 5% of the
//! committed snapshot `solana/snapshots/engine-cu.json`; `EROS_CU_WRITE=1` rewrites it.
mod support;

use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::path::PathBuf;
use support::*;

const TOLERANCE_PCT: u64 = 5;

fn snapshot_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../snapshots/engine-cu.json")
}

/// A seeded, activated market with `n` funded traders, the index fed for a minute.
fn trading_market(env: &mut Env, n: usize) -> (MarketKeys, Vec<Keypair>) {
    env.init_global();
    let k = env.new_market(1, 256);
    let (lp, lp_t) = env.wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    let mut ws = Vec::new();
    for _ in 0..n {
        let (w, t) = env.fast_wallet(1_000);
        let ixs = [
            env.ix_deposit(&w.pubkey(), &t, 1_000 * USDC),
            env.ix_allocate(&w.pubkey(), &k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[&w]);
        ws.push(w);
    }
    let t0 = env.now();
    env.feed(&k, t0, t0 + 60, Q / 2);
    (k, ws)
}

fn examined(m: &litesvm::types::TransactionMetadata) -> (usize, usize, usize) {
    use eros_engine::generated::EngineEvent as E;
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

/// Worst case: 2 self-trades and 3 expired makers in front of 3 fills (8 examined).
fn worst_mixed(env: &mut Env) -> u64 {
    let (k, ws) = trading_market(env, 7);
    let taker = &ws[0];
    for tick in [501, 502] {
        let i = env.ix_place(&taker.pubkey(), &k, place(2, false, tick, 10));
        env.ok("place_order (rest)", &[i], &[taker]);
    }
    let slot = env
        .svm
        .get_sysvar::<anchor_lang::solana_program::clock::Clock>()
        .slot;
    for (n, w) in ws[1..4].iter().enumerate() {
        let mut p = place(2, false, 503 + n as u16, 10);
        p.expiry_slot = slot + 1;
        let i = env.ix_place(&w.pubkey(), &k, p);
        env.ok("place_order (rest)", &[i], &[w]);
    }
    for (n, w) in ws[4..7].iter().enumerate() {
        let i = env.ix_place(&w.pubkey(), &k, place(2, false, 506 + n as u16, 10));
        env.ok("place_order (rest)", &[i], &[w]);
    }
    for _ in 0..3 {
        env.next_slot();
    }
    let i = env.ix_place(&taker.pubkey(), &k, place(1, true, 540, 1000));
    let m = env.ok(
        "place_order (worst: 2 self + 3 expired + 3 fills)",
        &[i],
        &[taker],
    );
    let shape = examined(&m);
    println!("mixed: fills/self/failing = {shape:?}");
    assert_eq!(
        shape,
        (3, 2, 3),
        "2 self-trades and 3 failing makers in front of 3 fills"
    );
    m.compute_units_consumed
}

/// Eight makers, each filled.
fn worst_fills(env: &mut Env) -> u64 {
    let (k, ws) = trading_market(env, 9);
    for (n, w) in ws[1..9].iter().enumerate() {
        let i = env.ix_place(&w.pubkey(), &k, place(2, false, 501 + n as u16, 10));
        env.ok("place_order (rest)", &[i], &[w]);
    }
    let i = env.ix_place(&ws[0].pubkey(), &k, place(1, true, 540, 80));
    let m = env.ok("place_order (worst: 8 fills)", &[i], &[&ws[0]]);
    let (fills, _, _) = examined(&m);
    assert_eq!(fills, 8, "the taker examines and fills maxFills makers");
    m.compute_units_consumed
}

#[test]
fn every_instruction_fits_and_matches_the_snapshot() {
    let mut measured: BTreeMap<String, u64> = BTreeMap::new();
    let mut env = Env::new();
    support::tour::tour(&mut env);
    measured.extend(env.cu.clone());
    for f in [worst_mixed as fn(&mut Env) -> u64, worst_fills] {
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
