//! CP07 piece 1a: the registry's §14.4 globals bounds and `createMarket` rules 2-6. The baseline is
//! the Monad testnet deployment's globals (`oracle/deployments/params.monad-testnet.json`), valid by
//! construction; each case breaks one rule and expects that rule's code in the EVM order (the
//! `MarketRegistry` NatSpec), and a case breaking two rules expects the earlier code.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)] // JSON fixtures

use eros_oracle_core::registry::*;
use eros_oracle_core::types::*;

fn testnet() -> Globals {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../oracle/deployments/params.monad-testnet.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let g = &v["globals"];
    let n = |f: &str| g[f].as_u64().unwrap();
    Globals {
        min_horizon_secs: n("minHorizonSecs") as u32,
        max_listing_horizon: n("maxListingHorizon") as u32,
        max_void_secs: n("maxVoidSecs") as u32,
        l2_min_secs: n("l2MinSecs") as u32,
        l2_max_secs: n("l2MaxSecs") as u32,
        buffer_min_secs: n("bufferMinSecs") as u32,
        buffer_max_secs: n("bufferMaxSecs") as u32,
        l1_timeout_min_secs: n("l1TimeoutMinSecs") as u32,
        l1_timeout_max_secs: n("l1TimeoutMaxSecs") as u32,
        t_min_secs: n("tMinSecs") as u32,
        bond_bps_floor: n("bondBpsFloor") as u16,
        high_conf_floor_bps: n("highConfFloorBps") as u16,
        max_claim_bytes: n("maxClaimBytes") as u32,
        dvm_round_secs: n("dvmRoundSecs") as u32,
        dvm_max_rolls: n("dvmMaxRolls") as u8,
        review_target_secs: n("reviewTargetSecs") as u32,
        void_slack_secs: n("voidSlackSecs") as u32,
        retry_window_secs: n("retryWindowSecs") as u32,
        early_ttl_secs: n("earlyTtlSecs") as u32,
        min_request_interval_secs: n("minRequestIntervalSecs") as u32,
        heartbeat_max_age_secs: n("heartbeatMaxAgeSecs") as u32,
        delta_pmax_bps: n("deltaPmaxBps") as u16,
        n_min: n("nMin") as u32,
        review_limit_atoms: u128::from(n("reviewLimitAtoms")),
        proposer_reward_atoms: u128::from(n("proposerRewardAtoms")),
    }
}

#[test]
fn globals_bounds_return_the_first_failing_rule() {
    let base = testnet();
    assert_eq!(
        globals_code(&base, false),
        0,
        "the deployed globals are valid"
    );
    // The mainnet column is stricter: the testnet horizon (600 s) is below 86,400.
    assert_eq!(globals_code(&base, true), 1);
    type Edit = fn(&mut Globals);
    let cases: [(&str, Edit, u8); 19] = [
        ("horizon below 60", |g| g.min_horizon_secs = 59, 1),
        (
            "horizon above 30 d - 1 h",
            |g| g.max_listing_horizon = 2_588_401,
            1,
        ),
        ("l2 min below 60", |g| g.l2_min_secs = 59, 2),
        ("l2 min above max", |g| g.l2_min_secs = g.l2_max_secs + 1, 2),
        ("buffer min below 60", |g| g.buffer_min_secs = 59, 3),
        (
            "l1 timeout min above max",
            |g| g.l1_timeout_min_secs = g.l1_timeout_max_secs + 1,
            4,
        ),
        ("void above 90 d", |g| g.max_void_secs = 90 * 86_400 + 1, 5),
        ("liveness floor below 60", |g| g.t_min_secs = 59, 6),
        ("bond floor zero", |g| g.bond_bps_floor = 0, 7),
        (
            "high confidence below 50%",
            |g| g.high_conf_floor_bps = 4_999,
            8,
        ),
        (
            "claim bytes above 32 KiB",
            |g| g.max_claim_bytes = 32_769,
            9,
        ),
        ("retry window below 60", |g| g.retry_window_secs = 59, 12),
        ("early ttl above a day", |g| g.early_ttl_secs = 86_401, 13),
        (
            "request interval above an hour",
            |g| g.min_request_interval_secs = 3_601,
            14,
        ),
        (
            "heartbeat age below 300",
            |g| g.heartbeat_max_age_secs = 299,
            15,
        ),
        ("delta pmax above 200 bps", |g| g.delta_pmax_bps = 201, 16),
        ("n min zero", |g| g.n_min = 0, 16),
        (
            "proposer reward above 1,000 USDC",
            |g| g.proposer_reward_atoms = 1_000_000_001,
            17,
        ),
        (
            "two rules: the earlier wins",
            |g| {
                g.t_min_secs = 59;
                g.max_claim_bytes = 40_000;
            },
            6,
        ),
    ];
    for (name, edit, want) in cases {
        let mut g = base;
        edit(&mut g);
        assert_eq!(globals_code(&g, false), want, "{name}");
    }
}

const NOW: u64 = 1_000_000;
const HOST: &[u8] = b"api.example-sports.com";
const USDC: Key = [7; 32];
const TEMPLATE: &[u8] = b"Eros Markets market {{MARKET_ID}} (chain {{CHAIN_ID}}, oracle {{ORACLE}}).\nQuestion: {{QUESTION}}\nRules: {{RULES}}\nScheduled time T: {{TAU_UTC}} ({{TAU_UNIX}})\nAsserted outcome: {{OUTCOME}}\nEvidence: {{EVIDENCE}}, keccak256 {{EVIDENCE_HASH}}";

/// A feed market valid under the testnet globals, a day before T.
fn listing() -> MarketInput {
    MarketInput {
        market_id: [1; 32],
        question: b"Will the home team score at least two runs?".to_vec(),
        rules: b"YES if the final home score is at least 2.".to_vec(),
        claim_template: TEMPLATE.to_vec(),
        window_start: NOW,
        window_end: NOW + 86_400,
        tau: NOW + 86_400,
        has_feed: true,
        feed: FeedSpec {
            url_template: b"https://api.example-sports.com/v1/events/{id}".to_vec(),
            url_param: b"evt_1".to_vec(),
            final_path: b"event.status".to_vec(),
            final_value: b"FINAL".to_vec(),
            value_path: b"event.home".to_vec(),
            value_type: 1,
            op: 3,
            target: b"2".to_vec(),
            buffer_secs: 300,
            l1_timeout_secs: 600,
            ..FeedSpec::default()
        },
        allow_list: vec![HOST.to_vec()],
        ai: AiConfig {
            model_id_hashes: [[1; 32], [2; 32], [3; 32]],
            prompt_hash: [4; 32],
            calibrator_hash: [5; 32],
            category_id: [6; 32],
            high_conf_bps: 9_000,
        },
        uma: UmaConfig {
            bond_currency: USDC,
            min_bond: 2_000_000,
            bond_bps: 1_112,
            liveness_l1: 120,
            liveness_auto: 120,
            liveness_reviewed: 300,
        },
        l2_deadline_secs: 600,
        // >= T - now + 3,600 = 90,000 (the engine gate) and <= 604,800.
        void_secs: 100_000,
        oi_cap_lots: 2_000_000,
        ..MarketInput::default()
    }
}

/// Every rule 2-6 code for `m` (0 when it passes all of them).
fn codes(m: &MarketInput, g: &Globals) -> [u8; 5] {
    [
        times_code(m, g, NOW),
        feed_code(m, g, |_| false),
        allow_list_code(&m.allow_list, |h| h == HOST),
        ai_code(&m.ai, g),
        uma_code(m, g, 2_000_000, &USDC),
    ]
}

#[test]
fn a_valid_listing_passes_and_each_broken_rule_returns_its_code() {
    let g = testnet();
    assert_eq!(codes(&listing(), &g), [0; 5]);
    // The void bound by hand: tL1 600 + tL2 600 + 3 x (300 + 2 x 300) + 2 x (600 + 300) + 600.
    assert_eq!(min_void(&g, true, 600, 600, 300), 6_300);
    type Edit = fn(&mut MarketInput);
    // (rule index into `codes`, edit, expected code)
    let cases: Vec<(&str, usize, Edit, u8)> = vec![
        ("T too soon", 0, |m| m.tau = NOW + 599, 1),
        ("window past T", 0, |m| m.window_end = m.tau + 1, 2),
        ("l2 deadline below 60", 0, |m| m.l2_deadline_secs = 59, 3),
        ("void below the bound", 0, |m| m.void_secs = 6_299, 4),
        ("void above the maximum", 0, |m| m.void_secs = 604_801, 5),
        (
            "void before T + capture grace",
            0,
            |m| m.void_secs = 89_999,
            6,
        ),
        (
            "feed over http",
            1,
            |m| m.feed.url_template = b"http://api.example-sports.com/{id}".to_vec(),
            1,
        ),
        (
            "feed host is not allowList[0]",
            1,
            |m| m.allow_list = vec![b"other.example.com".to_vec()],
            5,
        ),
        ("unknown auth ref", 1, |m| m.feed.auth_ref = [9; 32], 12),
        ("no feed but a spec", 1, |m| m.has_feed = false, 13),
        ("empty allow list", 2, |m| m.allow_list.clear(), 1),
        (
            "malformed host",
            2,
            |m| m.allow_list.push(b"Bad_Host".to_vec()),
            2,
        ),
        (
            "host not a provider",
            2,
            |m| m.allow_list.push(b"other.example.com".to_vec()),
            3,
        ),
        (
            "duplicate model",
            3,
            |m| m.ai.model_id_hashes[2] = [1; 32],
            1,
        ),
        ("no prompt", 3, |m| m.ai.prompt_hash = [0; 32], 2),
        ("no calibrator", 3, |m| m.ai.calibrator_hash = [0; 32], 3),
        ("no category", 3, |m| m.ai.category_id = [0; 32], 4),
        (
            "confidence below the floor",
            3,
            |m| m.ai.high_conf_bps = 4_999,
            5,
        ),
        (
            "bond in another currency",
            4,
            |m| m.uma.bond_currency = [8; 32],
            1,
        ),
        (
            "bond below the venue minimum",
            4,
            |m| m.uma.min_bond = 1_999_999,
            2,
        ),
        ("bond bps below the floor", 4, |m| m.uma.bond_bps = 1_111, 3),
        (
            "reviewed liveness below L1",
            4,
            |m| m.uma.liveness_l1 = 301,
            4,
        ),
        (
            "template without OUTCOME",
            4,
            |m| {
                m.claim_template = TEMPLATE
                    .split(|c| *c == b'\n')
                    .take(4)
                    .flatten()
                    .copied()
                    .collect()
            },
            5,
        ),
        (
            "claim longer than 16 KiB",
            4,
            |m| m.question = vec![b'q'; 16_384],
            6,
        ),
    ];
    for (name, rule, edit, want) in cases {
        let mut m = listing();
        edit(&mut m);
        assert_eq!(codes(&m, &g)[rule], want, "{name}");
    }
}
