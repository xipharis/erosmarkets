//! Fixture setup and actual Clock advances only. Keeper/maker operations are
//! performed by the shipped TypeScript services through real validator RPC.
mod support;
use support as oracle;
#[path = "../../native-tests/tests/support/perp.rs"]
#[allow(dead_code)]
mod perp;

use anchor_lang::AccountSerialize;
use serde_json::json;
use solana_signer::Signer;
use support::world::{pack_for, World};
use support::*;

#[test]
#[ignore = "requires CP10 service packages and private Agave validator"]
fn keeper_drives_market_and_maker_repairs_stress() {
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_some());
    assert!(std::env::var_os("EROS_CP10_RUNNER").is_some());
    let mut w = World::new();
    let index = kp();
    let buy = kp();
    let sell = kp();
    let taker = kp();
    let mut group_vector = Vec::new();
    eros_oracle::Group {
        group_id: [31; 32],
        exclusive: true,
        yes_lock_holder: [47; 32],
        final_yes: [59; 32],
        bump: 251,
    }
    .try_serialize(&mut group_vector)
    .unwrap();
    let now = u64::try_from(w.env.now()).unwrap();
    let mut pack = pack_for(&w, [23; 32], now);
    pack.listing.tau += 900; // Existing CP08/09 staging allowance; no deadline shortened.
    pack.listing.window_end = pack.listing.tau;
    pack.engine.index_signer = index.pubkey();
    let live = w.list_live(&pack);
    perp::seed_and_activate(&mut w.env, &live);
    let mint = w.env.usdc;
    for owner in [&buy, &sell, &taker] {
        let token = w.env.token_account(&mint, &owner.pubkey(), 2_000_000);
        perp::deposit(&mut w.env, owner, token, 2_000_000);
        perp::allocate(&mut w.env, &live, owner, 2_000_000);
    }
    let fixture = json!({
        "payer": w.env.payer.to_bytes().to_vec(),
        "buy": buy.to_bytes().to_vec(), "sell": sell.to_bytes().to_vec(),
        "taker": taker.to_bytes().to_vec(), "indexSigner": index.to_bytes().to_vec(),
        "market": {"id": live.id, "market": live.market.to_string(),
            "book": live.book.to_string(), "traders": live.traders.to_string(),
            "observations": live.observations.to_string(), "reserve": live.reserve.to_string()},
        "mint": mint.to_string(), "clusterTag": CLUSTER_TAG,
        "sourceId": pack.engine.index_source_id, "sourceRulesHash": pack.engine.index_rules_hash,
        "groupVector": group_vector,
    });
    let run = |w: &mut World, phase: &str| {
        let mut f = fixture.clone();
        f["phase"] = json!(phase);
        let r = w
            .env
            .validator
            .as_mut()
            .unwrap()
            .call(json!({"op":"cp09", "fixture":f}));
        assert_eq!(r["passed"], true, "service phase {phase}");
        r["trade"].clone()
    };
    let keeper_only = std::env::var("EROS_CP10_MARKET_OPS_FOCUS").as_deref() == Ok("keeper");
    let stress = if keeper_only {
        None
    } else {
        Some(run(&mut w, "maker"))
    };
    if let Some(ref result) = stress {
        assert_eq!(result["staleMakerOrders"], 0);
    }
    // Existing time stages: trading → T-12.5h → T-12h → T-1h → halt.
    // Each phase restarts the process and must resume its durable journals.
    for offset in [45_000, 43_200, 3_600, 0] {
        w.env.set_time((pack.listing.tau - offset) as i64);
        // CI crossed an hourly epoch during maker stress. Reuse this real
        // advance to prove the keeper restores maker readiness after restart.
        if offset == 45_000 && stress.is_some() {
            run(&mut w, "maker-rollover");
        }
        run(&mut w, "keeper");
    }
    // No off-chain result is supplied. The existing timeout path eventually
    // voids the market; the keeper captures INVALID and opens claims itself.
    w.env
        .set_time((pack.listing.tau + u64::from(pack.listing.void_secs) + 1) as i64);
    let settled = run(&mut w, "claims");
    assert_eq!(settled["claimsEnabled"], true);
    println!(
        "CP10_MARKET_OPS_RESULT:{}",
        json!({
            "claimsEnabled": settled["claimsEnabled"], "finalOutcome": settled["finalOutcome"],
            "makerStress": stress.is_some(), "staleMakerOrders": stress.as_ref().map(|s| &s["staleMakerOrders"]),
            "rpcFaults": settled["rpcFaults"].as_u64().unwrap() + stress.as_ref().map_or(0, |s| s["rpcFaults"].as_u64().unwrap()),
            "finalizedTransactions": settled["finalizedTransactions"].as_u64().unwrap() + stress.as_ref().map_or(0, |s| s["finalizedTransactions"].as_u64().unwrap()),
        })
    );
}
