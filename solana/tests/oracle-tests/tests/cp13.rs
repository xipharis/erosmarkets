//! CP13 local stack: deployment and listing only, through the World helpers (the only listing path). Everything
//! after the handoff (services, trading, clock warps, resolution and claims) runs in the CP13 runner
//! (`frontend/tests/support/cp13-stack.mts`), started by the validator driver's `cp09` op.
mod support;
use support as oracle;
#[path = "../../native-tests/tests/support/perp.rs"]
#[allow(dead_code)] // Reuse the established deployment helper; trading runs in the runner.
mod perp;
#[path = "../../engine-tests/tests/support/profile.rs"]
mod profile;

use eros_oracle::{accounts, instruction as ixn, CATEGORY_SEED, PROVIDER_SEED};
use serde_json::{json, Value};
use solana_signer::Signer;
use std::path::PathBuf;
use support::{cre::*, world::*, *};

/// The CRE test feed: jsonplaceholder's /todos/1 has id=1 and userId=1 (read independently in CP10).
const FEED_HOST: &[u8] = b"jsonplaceholder.typicode.com";

/// The forwarder state the CRE CLI simulation pins, initialized in a throwaway LiteSVM, then given to the validator
/// at genesis (a transaction cannot create an account at that address).
fn forwarder_genesis(dir: &std::path::Path, state: Pk) -> Pk {
    let deploy = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy");
    let program: Pk = std::fs::read_to_string(deploy.join("mock_forwarder.pubkey"))
        .expect("run solana/scripts/cre/build-forwarder.sh")
        .trim()
        .parse()
        .unwrap();
    let so = deploy.join("mock_forwarder.so");
    let mut svm = litesvm::LiteSVM::new();
    svm.add_program(program, &std::fs::read(&so).unwrap())
        .unwrap();
    let (payer, temp) = (kp(), kp());
    svm.airdrop(&payer.pubkey(), 1_000_000_000).unwrap();
    let i = solana_instruction::Instruction {
        program_id: program,
        accounts: vec![
            solana_instruction::AccountMeta::new(temp.pubkey(), true),
            solana_instruction::AccountMeta::new(payer.pubkey(), true),
            solana_instruction::AccountMeta::new_readonly(
                solana_sdk_ids::system_program::ID,
                false,
            ),
        ],
        data: disc("initialize"),
    };
    let tx = solana_transaction::Transaction::new_signed_with_payer(
        &[i],
        Some(&payer.pubkey()),
        &[&payer, &temp],
        svm.latest_blockhash(),
    );
    svm.send_transaction(tx).expect("forwarder initialize");
    let a = svm.get_account(&temp.pubkey()).unwrap();
    use base64::Engine;
    let account = dir.join("forwarder-state.json");
    std::fs::write(&account, json!({"pubkey": state.to_string(), "account": {"lamports": a.lamports,
        "data": [base64::engine::general_purpose::STANDARD.encode(&a.data), "base64"], "owner": a.owner.to_string(),
        "executable": false, "rentEpoch": 0, "space": a.data.len()}}).to_string()).unwrap();
    let genesis = dir.join("genesis.json");
    std::fs::write(
        &genesis,
        json!({"programs": [{"id": program.to_string(), "file": so}],
        "accounts": [{"pubkey": state.to_string(), "file": account}]})
        .to_string(),
    )
    .unwrap();
    std::env::set_var("EROS_VALIDATOR_GENESIS", genesis);
    program
}

#[test]
#[ignore = "CP13: started by solana/scripts/local_stack.py (private Agave validator and the CP13 runner)"]
fn cp13_local_stack() {
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_some());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let table: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("solana/scripts/local_stack_scenarios.json")).unwrap(),
    )
    .unwrap();
    let selected = std::env::var("EROS_CP13_SCENARIOS").unwrap();
    let rows: Vec<&Value> = selected
        .split(',')
        .map(|n| &table["scenarios"][n])
        .collect();
    assert!(
        rows.iter().all(|r| r.is_object()),
        "unknown scenario in {selected}"
    );
    let state: Pk = std::env::var("CRE_LOCAL_FORWARDER_STATE")
        .unwrap()
        .parse()
        .unwrap();
    let dir = PathBuf::from(std::env::var("EROS_CP13_KEYS").unwrap());
    let forwarder = forwarder_genesis(&dir, state);

    let mut w = World::new();
    // The Rust mirror needs the same forwarder program and state the validator received at genesis.
    let deploy = root.join("solana/target/deploy");
    w.env
        .svm
        .add_program(
            forwarder,
            &std::fs::read(deploy.join("mock_forwarder.so")).unwrap(),
        )
        .unwrap();
    let genesis: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("forwarder-state.json")).unwrap())
            .unwrap();
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD
        .decode(genesis["account"]["data"][0].as_str().unwrap())
        .unwrap();
    w.env
        .svm
        .set_account(
            state,
            solana_account::Account {
                lamports: genesis["account"]["lamports"].as_u64().unwrap(),
                data,
                owner: forwarder,
                executable: false,
                rent_epoch: 0,
            },
        )
        .unwrap();
    configure(&mut w, forwarder, state, false);
    // The keeper bonds each L1 proposal from the treasury (assertProposal); the cap is 0 until governance sets it.
    // The same limit as the CP10 CRE journeys.
    w.set_limits(3 * BOND);
    let gov = w.env.governance.insecure_clone();
    let host_hash = keccak(&[FEED_HOST]);
    w.env.ok(
        "register the CRE test feed host",
        &[ix(
            accounts::SetProvider {
                governance: gov.pubkey(),
                config: config_pda(),
                provider: pda(&[PROVIDER_SEED, &host_hash]),
                system_program: solana_sdk_ids::system_program::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetProvider {
                host_hash,
                host: FEED_HOST.to_vec(),
                allowed: true,
            },
        )],
        &[&gov],
    );

    // Each listing deposits one bond into the treasury from the funder, which starts with 1,000 USDC (4 bonds): top it up
    // by one bond per row.
    use anchor_spl::token::spl_token;
    let top_up = spl_token::instruction::mint_to(
        &spl_token::ID,
        &w.env.usdc,
        &w.funder_token,
        &w.env.mint_auth.pubkey(),
        &[],
        BOND * rows.len() as u64,
    )
    .unwrap();
    let mint_auth = w.env.mint_auth.insecure_clone();
    w.env
        .ok("fund the treasury depositor", &[top_up], &[&mint_auth]);

    let index = kp();
    let mut markets = Vec::new();
    for (name, row) in selected.split(',').zip(&rows) {
        let now = u64::try_from(w.env.now()).unwrap();
        let mut pack = pack_for(&w, [row["id"].as_u64().unwrap() as u8; 32], now);
        // Real time passes while the stack is staged: the same setup allowance as the CP08/CP09 validator fixtures.
        // `tauOffset`: the reduce-only companion is listed later, so the run's one exact moment is inside its last hour.
        pack.listing.tau += 900 + row["tauOffset"].as_u64().unwrap_or(0);
        pack.listing.window_end = pack.listing.tau;
        pack.engine.index_signer = index.pubkey();
        // The shipped watchdog refuses to watch a market whose liveness is within its 600 s dispute margin.
        pack.listing.uma.liveness_l1 = 900;
        pack.listing.uma.liveness_auto = 900;
        pack.listing.uma.liveness_reviewed = 1_200;
        // Every clock warp after the first lands up to ~6 h late (Agave 4.1.2): keep the void deadline (listed + void_secs,
        // here ~T + 59 h) beyond several of them. Globals allow up to 604,800 s.
        pack.listing.void_secs = 300_000;
        let host: &[u8] = match row["feed"].as_object() {
            Some(feed) => {
                pack.text.allow_list = vec![FEED_HOST.to_vec()];
                pack.text.feed.url_template =
                    b"https://jsonplaceholder.typicode.com/todos/{id}".to_vec();
                pack.text.feed.url_param = b"1".to_vec();
                pack.text.feed.final_path = b"id".to_vec();
                pack.text.feed.final_value = b"1".to_vec();
                pack.text.feed.value_path = b"userId".to_vec();
                pack.text.feed.op = 0;
                pack.text.feed.target = feed["target"].as_str().unwrap().as_bytes().to_vec();
                FEED_HOST
            }
            None => {
                pack.listing.has_feed = false;
                pack.text.feed = Default::default();
                HOST
            }
        };
        // `panel`: the market pins the shipped panel runner's real models, its category prompt and the placeholder
        // calibration maps (panel-runner `placeholderMaps`, hashed in RFC 8785 form as `calibratorHash` does), so the
        // runner evaluates it after an L2 request. Its category is registered for that gate.
        if let Some(panel) = row["panel"].as_object() {
            let models: Vec<&str> = panel["models"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap())
                .collect();
            let category = panel["category"].as_str().unwrap();
            let template = std::fs::read(root.join(format!(
                "oracle/services/panel-runner/src/prompts/templates/{category}.txt"
            )))
            .unwrap();
            let maps: Vec<String> = models
                .iter()
                .map(|m| {
                    format!(
                        r#"{{"breakpoints":[[0,0.49],[1,0.49]],"model":{}}}"#,
                        json!(m)
                    )
                })
                .collect();
            let ai = &mut pack.listing.ai;
            ai.model_id_hashes = [0, 1, 2].map(|i| keccak(&[models[i].as_bytes()]));
            ai.prompt_hash = keccak(&[&template]);
            ai.calibrator_hash = keccak(&[format!("[{}]", maps.join(",")).as_bytes()]);
            ai.category_id = keccak(&[category.as_bytes()]);
            pack.text.question = panel["question"].as_str().unwrap().as_bytes().to_vec();
            pack.text.rules = panel["rules"].as_str().unwrap().as_bytes().to_vec();
            let gate = eros_oracle_core::registry::gate_hash(
                &eros_oracle_core::types::AiConfig {
                    model_id_hashes: ai.model_id_hashes,
                    prompt_hash: ai.prompt_hash,
                    calibrator_hash: ai.calibrator_hash,
                    category_id: ai.category_id,
                    high_conf_bps: ai.high_conf_bps,
                },
                keccak,
            );
            let g = testnet_globals();
            w.env.ok(
                "set the panel category",
                &[ix(
                    accounts::SetCategory {
                        governance: gov.pubkey(),
                        config: config_pda(),
                        category: pda(&[CATEGORY_SEED, &ai.category_id]),
                        system_program: solana_sdk_ids::system_program::ID,
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::SetCategory {
                        category_id: ai.category_id,
                        gate_hash: gate,
                        u95_bps: g.delta_pmax_bps,
                        sample_n: g.n_min,
                        validated: false,
                    },
                )],
                &[&gov],
            );
        }
        let live = w.list_live_with_provider(&pack, host);
        // `leverageProfile`: governance stages the engine tests' calibrated 5x profile (a test fixture, not a
        // calibration; owner decision 2026-12-05). Activation is an epoch opening, so it applies from the start.
        if row["leverageProfile"].as_str() == Some("calibrated_5x") {
            let gov = w.env.governance.insecure_clone();
            let params = world::engine_pda(&[b"params", live.market.as_ref()]);
            for (n, chunk) in bytemuck::bytes_of(&profile::calibrated_5x())
                .chunks(800)
                .enumerate()
            {
                w.env.ok(
                    "write_params",
                    &[perp::ix(
                        eros_engine::accounts::WriteParams {
                            governance: gov.pubkey(),
                            market: live.market,
                            params,
                            system_program: solana_sdk_ids::system_program::ID,
                        },
                        eros_engine::instruction::WriteParams {
                            offset: (n * 800) as u32,
                            bytes: chunk.to_vec(),
                        },
                    )],
                    &[&gov],
                );
            }
            w.env.ok(
                "stage_risk_params",
                &[perp::ix(
                    eros_engine::accounts::StageRiskParams {
                        governance: gov.pubkey(),
                        core: perp::core(&live),
                        params,
                        event_authority: world::engine_pda(&[b"__event_authority"]),
                        program: eros_engine::ID,
                    },
                    eros_engine::instruction::StageRiskParams {},
                )],
                &[&gov],
            );
        }
        perp::seed_and_activate(&mut w.env, &live);
        markets.push(json!({"name": name, "id": live.id, "market": live.market.to_string(), "book": live.book.to_string(),
            "traders": live.traders.to_string(), "observations": live.observations.to_string(),
            "reserve": live.reserve.to_string(), "sourceId": pack.engine.index_source_id,
            "sourceRulesHash": pack.engine.index_rules_hash, "tau": pack.listing.tau}));
    }
    let key = |k: &solana_keypair::Keypair| k.to_bytes().to_vec();
    let fixture = json!({
        "payer": key(&w.env.payer), "governance": key(&w.env.governance), "upgrade": key(&w.env.upgrade),
        "mintAuthority": key(&w.env.mint_auth), "indexSigner": key(&index), "attestor": key(&w.attestor),
        "monitor": key(&w.monitor), "watchdog": key(&w.watchdog), "arbiter": key(&w.arbiter),
        "committee": w.committee.iter().map(key).collect::<Vec<_>>(),
        "mint": w.env.usdc.to_string(), "clusterTag": CLUSTER_TAG, "forwarder": forwarder.to_string(),
        "forwarderState": state.to_string(), "markets": markets,
    });
    // Blocks until local_stack.py stops the runner; the driver then removes the validator and its ledger.
    let result = w
        .env
        .validator
        .as_mut()
        .unwrap()
        .call(json!({"op":"cp09", "fixture": fixture}));
    assert_eq!(result["passed"], true, "{result}");
}
