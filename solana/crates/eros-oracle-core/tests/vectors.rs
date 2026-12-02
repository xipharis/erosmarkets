//! CP07 piece 1a: the registry's rules against the committed oracle vectors (`oracle/vectors/*.json`,
//! produced by the Solidity tests and viem, never by this crate): FeedSpec validation codes, spec
//! hashes (keccak256 of the ABI encoding, an independent keccak here), the claim template rules and
//! worst-case length (SD-26: exactly 2 bytes above EVM's, the longer base58 oracle id), the void
//! bound and the bond.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)] // JSON fixtures

use eros_oracle_core::bond::{bond, min_void_secs, VoidInputs};
use eros_oracle_core::claim;
use eros_oracle_core::feedspec::{self, TimingBounds};
use eros_oracle_core::host;
use eros_oracle_core::types::FeedSpec;
use serde_json::Value;
use sha3::{Digest, Keccak256};

fn vectors(name: &str) -> Value {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../oracle/vectors")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
}

fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Keccak256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn hex32(s: &str) -> [u8; 32] {
    let s = s.trim_start_matches("0x");
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

fn bytes(v: &Value) -> Vec<u8> {
    v.as_str().unwrap_or("").as_bytes().to_vec()
}

fn spec(v: &Value) -> FeedSpec {
    let n = |f: &str| v[f].as_u64().unwrap();
    FeedSpec {
        url_template: bytes(&v["urlTemplate"]),
        url_param: bytes(&v["urlParam"]),
        auth_ref: hex32(v["authRef"].as_str().unwrap()),
        final_path: bytes(&v["finalPath"]),
        final_value: bytes(&v["finalValue"]),
        value_path: bytes(&v["valuePath"]),
        value_type: n("valueType") as u8,
        decimals: n("decimals") as u8,
        op: n("op") as u8,
        target: bytes(&v["target"]),
        buffer_secs: n("bufferSecs") as u32,
        l1_timeout_secs: n("l1TimeoutSecs") as u32,
    }
}

#[test]
fn every_feedspec_case_returns_its_listing_code() {
    let f = vectors("feedspec.json");
    let b = &f["bounds"];
    let bounds = TimingBounds {
        buffer_min_secs: b["bufferMinSecs"].as_u64().unwrap() as u32,
        buffer_max_secs: b["bufferMaxSecs"].as_u64().unwrap() as u32,
        l1_timeout_min_secs: b["l1TimeoutMinSecs"].as_u64().unwrap() as u32,
        l1_timeout_max_secs: b["l1TimeoutMaxSecs"].as_u64().unwrap() as u32,
    };
    let cases = f["cases"].as_array().unwrap();
    assert!(cases.len() >= 70);
    for c in cases {
        let got = feedspec::validate(
            &spec(&c["spec"]),
            c["l1Host"].as_str().unwrap().as_bytes(),
            c["authRefKnown"].as_bool().unwrap(),
            &bounds,
        );
        assert_eq!(
            u64::from(got),
            c["expectCode"].as_u64().unwrap(),
            "{}",
            c["name"]
        );
    }
}

#[test]
fn spec_hashes_equal_the_viem_abi_encoding() {
    let s = vectors("spechash.json");
    for v in s["vectors"].as_array().unwrap() {
        let got = feedspec::spec_hash(&spec(&v["spec"]), keccak);
        assert_eq!(got, hex32(v["specHash"].as_str().unwrap()), "{}", v["name"]);
    }
    // The all-zero spec (markets without a feed) is a value too, and it is "zero".
    assert!(feedspec::is_zero(&FeedSpec::default()));
}

#[test]
fn claim_templates_and_worst_case_lengths_follow_the_token_rules() {
    let c = vectors("claim.json");
    let mut checked = 0;
    for v in c["vectors"].as_array().unwrap() {
        let name = v["name"].as_str().unwrap();
        let t = bytes(&v["template"]);
        let invalid = v["error"].as_str() == Some("InvalidTemplate");
        assert_eq!(claim::is_valid_template(&t), !invalid, "{name}");
        let q = bytes(&v["fields"]["question"]).len();
        let r = bytes(&v["fields"]["rules"]).len();
        let url = bytes(&v["l1Url"]).len();
        match v["worstCase"].as_u64() {
            // SD-26: the base58 program id is 2 bytes longer than a checksummed address.
            Some(evm) => {
                assert_eq!(
                    claim::worst_case_length(&t, q, r, url),
                    Some(evm as usize + 2),
                    "{name}"
                );
                checked += 1;
            }
            None => assert_eq!(claim::worst_case_length(&t, q, r, url), None, "{name}"),
        }
    }
    assert!(checked >= 20);
}

#[test]
fn void_bounds_and_bonds_match_appendix_c7() {
    let v = vectors("voidbound.json");
    for k in ["production", "testnet"] {
        let x = &v[k];
        let n = |f: &str| x[f].as_u64().unwrap();
        assert_eq!(n("aMax"), 3);
        let got = min_void_secs(&VoidInputs {
            has_feed: true,
            l1_timeout_secs: n("tL1") as u32,
            l2_deadline_secs: n("tL2") as u32,
            liveness_reviewed: n("tLive"),
            dvm_max_rolls: n("rMax") as u8,
            dvm_round_secs: n("tRound") as u32,
            review_target_secs: n("tR") as u32,
            retry_window_secs: n("tRetry") as u32,
            void_slack_secs: n("tSlack") as u32,
        });
        assert_eq!(got, u128::from(n("expectedSecs")), "{k}");
    }
    let b = vectors("bond.json");
    for x in b["vectors"].as_array().unwrap() {
        let n = |f: &str| u128::from(x[f].as_u64().unwrap());
        assert_eq!(
            bond(
                n("oiHaltLots"),
                n("minBond"),
                n("bondBps") as u16,
                n("venueMinimumBond")
            ),
            Some(n("expectedAtoms")),
            "{}",
            x["name"]
        );
    }
    // Hand arithmetic: the proportional term rounds up (1 lot at 1 bps = 1000/10000 -> 1 atom).
    assert_eq!(bond(1, 0, 1, 0), Some(1));
    assert_eq!(
        bond(u128::MAX, 0, 1, 0),
        None,
        "overflow is refused, never wrapped"
    );
}

#[test]
fn hosts_and_url_substitution_follow_hostlib() {
    // Hand cases of the HostLib rules (the feedspec vectors cover the codes end to end).
    assert!(host::is_valid_host(b"api.example-sports.com"));
    for bad in [
        &b"localhost"[..],
        b"API.example.com",
        b"-a.com",
        b"a-.com",
        b"a..com",
        b"a.com:443",
        b"u@a.com",
        b"",
    ] {
        assert!(
            !host::is_valid_host(bad),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    assert_eq!(
        host::substitute(b"https://a.com/v1/{id}?x=1", b"evt_1"),
        b"https://a.com/v1/evt_1?x=1".to_vec()
    );
    assert_eq!(host::check_template(b"https://a.com{id}/x"), host::BAD_HOST);
    assert_eq!(
        host::check_template(b"https://a.com/{id}/{id}"),
        host::BAD_ID
    );
    assert_eq!(host::check_template(b"http://a.com/"), host::NOT_HTTPS);
}
