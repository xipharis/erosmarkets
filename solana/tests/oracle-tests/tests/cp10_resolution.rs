//! Fixture only: CP10 services perform the acceptance and HTTP-trigger CRE delivery on Agave.
mod support;
use eros_oracle::{
    accounts, instruction as ixn, CATEGORY_SEED, MARKET_CORE_SEED, MARKET_TEXT_SEED, PROVIDER_SEED,
    RESOLUTION_SEED, SIM_RELAYER_SEED,
};
use serde_json::json;
use solana_signer::Signer;
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use support::{cre::*, world::*, *};

fn private_json(path: PathBuf, value: serde_json::Value) {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(value.to_string().as_bytes()).unwrap();
    file.sync_all().unwrap();
}

#[test]
#[ignore = "exports setup for the private CP10 resolution-service validator"]
fn export_resolution_services_fixture() {
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_none());
    let dir = PathBuf::from(std::env::var("CP10_RESOLUTION_FIXTURE").unwrap());
    assert!(!dir.starts_with(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")));
    let mut w = World::new();
    let (forwarder, initialized) = load_forwarder(&mut w);
    let forwarder_state: Pk = std::env::var("CRE_LOCAL_FORWARDER_STATE")
        .unwrap()
        .parse()
        .unwrap();
    w.env
        .svm
        .set_account(
            forwarder_state,
            w.env.svm.get_account(&initialized).unwrap(),
        )
        .unwrap();
    let payer: Vec<u8> = serde_json::from_slice(
        &fs::read(std::env::var("CRE_SOLANA_PRIVATE_KEY").unwrap()).unwrap(),
    )
    .unwrap();
    w.env.payer = solana_keypair::Keypair::try_from(payer.as_slice()).unwrap();
    w.env
        .svm
        .airdrop(&w.env.payer.pubkey(), 10_000_000_000)
        .unwrap();
    configure(&mut w, forwarder, forwarder_state, false);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // The public test API was read independently: /todos/1 has id=1 and userId=1.
    let host = b"jsonplaceholder.typicode.com";
    let host_hash = keccak(&[host]);
    let governance = w.env.governance.insecure_clone();
    w.env.ok(
        "register test HTTP provider",
        &[ix(
            accounts::SetProvider {
                governance: governance.pubkey(),
                config: config_pda(),
                provider: pda(&[PROVIDER_SEED, &host_hash]),
                system_program: solana_sdk_ids::system_program::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetProvider {
                host_hash,
                host: host.to_vec(),
                allowed: true,
            },
        )],
        &[&governance],
    );
    // Same CP07 historical setup allowance: observation window already open at validator wall time.
    w.env.set_time(i64::try_from(wall - 87_000).unwrap());
    let mut pack = pack_for(&w, [35; 32], wall - 87_000);
    pack.text.allow_list = vec![host.to_vec()];
    pack.text.feed.url_template = b"https://jsonplaceholder.typicode.com/todos/{id}".to_vec();
    pack.text.feed.url_param = b"1".to_vec();
    pack.text.feed.final_path = b"id".to_vec();
    pack.text.feed.final_value = b"1".to_vec();
    pack.text.feed.value_path = b"userId".to_vec();
    pack.text.feed.op = 0;
    pack.text.feed.target = b"1".to_vec();
    let cre = w.list_live_with_provider(&pack, host);
    w.env.set_time(i64::try_from(pack.listing.tau).unwrap());
    w.halt(&cre); // A fresh ResolutionRequested is emitted by the TypeScript listener workflow.
    w.env.set_time(i64::try_from(wall).unwrap());
    let mut panel_pack = pack_for(&w, [36; 32], wall);
    panel_pack.listing.has_feed = false;
    panel_pack.text.feed = Default::default();
    let panel = w.list_live(&panel_pack);
    w.reduce_only(&panel);
    let monitor = w.monitor.insecure_clone();
    w.env.ok(
        "request early panel",
        &[World::early_check(&panel, &monitor.pubkey())],
        &[&monitor],
    );
    let request = World::halt_step(&cre, 1, ixn::RequestResolution {});
    let mut keys = BTreeSet::from([
        forwarder_state,
        w.env.payer.pubkey(),
        config_pda(),
        globals_pda(1),
        set_key(2),
        pda(&[CATEGORY_SEED, &[6; 32]]),
        pda(&[SIM_RELAYER_SEED, w.env.payer.pubkey().as_ref()]),
    ]);
    keys.extend(request.accounts.iter().map(|a| a.pubkey));
    for live in [&cre, &panel] {
        keys.extend([
            pda(&[MARKET_CORE_SEED, &live.id]),
            pda(&[MARKET_TEXT_SEED, &live.id]),
            pda(&[RESOLUTION_SEED, &live.id]),
            live.market,
            live.book,
            live.traders,
            live.observations,
            live.reserve,
        ]);
    }
    let mut genesis = Vec::new();
    for key in keys {
        if let Some(account) = w.env.svm.get_account(&key) {
            if account.executable || account.owner == solana_sdk_ids::sysvar::ID {
                continue;
            }
            genesis.push(json!({"pubkey":key.to_string(),"account":{"lamports":account.lamports,"owner":account.owner.to_string(),
                "data":account.data,"executable":false,"rentEpoch":account.rent_epoch}}));
        }
    }
    private_json(dir.join("genesis.json"), json!(genesis));
    private_json(
        dir.join("attestor.json"),
        json!(w.attestor.to_bytes().to_vec()),
    );
    for (index, member) in w.committee.iter().enumerate() {
        private_json(
            dir.join(format!("committee-{index}.json")),
            json!(member.to_bytes().to_vec()),
        );
    }
    let market = |live: &Live| {
        json!({"id":live.id,"market":live.market.to_string(),"book":live.book.to_string(),"traders":live.traders.to_string(),
        "observations":live.observations.to_string(),"reserve":live.reserve.to_string()})
    };
    private_json(
        dir.join("fixture.json"),
        json!({"panel":market(&panel),"cre":market(&cre),"payer":w.env.payer.pubkey().to_string(),
        "attestor":w.attestor.pubkey().to_string(),"committee":w.committee.iter().map(|m|m.pubkey().to_string()).collect::<Vec<_>>(),
        "oracle":id().to_string(),"engine":eros_engine::ID.to_string(),"venue":eros_venue::ID.to_string(),"forwarder":forwarder.to_string(),
        "forwarderState":forwarder_state.to_string()}),
    );
}
