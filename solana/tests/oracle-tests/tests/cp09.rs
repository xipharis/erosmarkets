//! Deployment/setup only. All CP09 reads, trades, signatures and verification run
//! through the shipped TypeScript clients in the private validator child process.
mod support;
use support as oracle;
#[path = "../../native-tests/tests/support/perp.rs"]
#[allow(dead_code)] // Reuse the established deployment helper; trading uses the TS adapter.
mod perp;

use serde_json::json;
use solana_signer::Signer;
use support::world::{pack_for, World};
use support::*;

#[test]
#[ignore = "requires the CP09 TypeScript packages and private Agave validator"]
fn cp09_real_validator_workflows() {
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_some());
    let mut w = World::new();
    let index = kp();
    let trader = kp();
    let now = u64::try_from(w.env.now()).unwrap();
    let mut pack = pack_for(&w, [19; 32], now);
    // Real time advances while listing is staged; preserve the minimum horizon
    // with the same bounded setup allowance as the CP08 validator fixture.
    pack.listing.tau += 900;
    pack.listing.window_end = pack.listing.tau;
    pack.engine.index_signer = index.pubkey();
    let live = w.list_live(&pack);
    perp::seed_and_activate(&mut w.env, &live);
    let mint = w.env.usdc;
    w.env.fund(trader.pubkey(), 10_000_000_000);
    let token = w.env.token_account(&mint, &trader.pubkey(), 2_000_000);
    let fixture = json!({
        "payer": w.env.payer.to_bytes().to_vec(),
        "trader": trader.to_bytes().to_vec(), "token": token.to_string(),
        "governance": w.env.governance.to_bytes().to_vec(),
        "upgrade": w.env.upgrade.to_bytes().to_vec(),
        "indexSigner": index.to_bytes().to_vec(),
        // Test USDC mint authority: used only by the CP12 local dev stack to fund a browser test wallet.
        "mintAuthority": w.env.mint_auth.to_bytes().to_vec(),
        "attestor": w.attestor.to_bytes().to_vec(),
        "monitor": w.monitor.to_bytes().to_vec(),
        "committee": w.committee.iter().map(|k| k.to_bytes().to_vec()).collect::<Vec<_>>(),
        "market": {"id": live.id, "market": live.market.to_string(),
            "book": live.book.to_string(), "traders": live.traders.to_string(),
            "observations": live.observations.to_string(), "reserve": live.reserve.to_string()},
        "mint": mint.to_string(), "clusterTag": CLUSTER_TAG,
        "sourceId": pack.engine.index_source_id,
        "sourceRulesHash": pack.engine.index_rules_hash,
    });
    let result = w
        .env
        .validator
        .as_mut()
        .unwrap()
        .call(json!({"op":"cp09", "fixture":fixture}));
    assert_eq!(result["passed"], true);
    // Contains public test results only; no signing material is returned or recorded.
    println!("CP09_RESULT:{}", result["trade"]);
}
