//! Reference-vector parity (R6): every expected value comes from the independent Python reference
//! (`solana/scripts/export_math_vectors.py`), never from this crate or from Solidity.
//! Exact vectors must match bit for bit; B-lane risk values use the Solidity test's tolerance T-1.
//!
//! Test-side arithmetic uses plain operators: in a test, an overflow panics and fails the test,
//! which is the behaviour wanted. The kernel itself stays under `arithmetic_side_effects = deny`.
#![allow(clippy::arithmetic_side_effects)]

use eros_math::num::{self, MathError};
use eros_math::{funding, ledger, I256, U256};
use serde_json::Value as J;

fn load(name: &str) -> J {
    let text = match name {
        "num" => include_str!("vectors/num.json"),
        "a" => include_str!("vectors/a.json"),
        "b" => include_str!("vectors/b.json"),
        "rounding" => include_str!("vectors/rounding.json"),
        _ => unreachable!(),
    };
    serde_json::from_str(text).expect("vector JSON")
}

pub fn us(v: &J) -> U256 {
    v.as_str()
        .map(|s| s.parse::<U256>().expect("u256"))
        .unwrap_or_else(|| U256::from(v.as_u64().expect("u64")))
}

pub fn is(v: &J) -> I256 {
    v.as_str()
        .map(|s| s.parse::<I256>().expect("i256"))
        .unwrap_or_else(|| I256::from(v.as_i64().expect("i64")))
}

fn expect_u(got: Result<U256, MathError>, want: &J, what: &str) {
    match want.as_str() {
        Some("div0") => assert_eq!(got, Err(MathError::DivisionByZero), "{what}"),
        Some("overflow") => assert_eq!(got, Err(MathError::Overflow), "{what}"),
        _ => assert_eq!(got, Ok(us(want)), "{what}"),
    }
}

fn expect_i(got: Result<I256, MathError>, want: &J, what: &str) {
    match want.as_str() {
        Some("div0") => assert_eq!(got, Err(MathError::DivisionByZero), "{what}"),
        Some("overflow") => assert_eq!(got, Err(MathError::Overflow), "{what}"),
        _ => assert_eq!(got, Ok(is(want)), "{what}"),
    }
}

/// QMath + Solady primitives against Python big integers: 512-bit products, zero divisors,
/// results above 2^256, floor/ceil of signed quotients including `int256.min / -1`.
#[test]
fn reference_vectors_bit_exact() {
    let v = load("num");
    for (k, r) in v["mul_div"].as_array().unwrap().iter().enumerate() {
        let (x, y, d) = (us(&r[0]), us(&r[1]), us(&r[2]));
        expect_u(num::mul_div(x, y, d), &r[3], &format!("mul_div #{k}"));
        expect_u(num::mul_div_up(x, y, d), &r[4], &format!("mul_div_up #{k}"));
    }
    for (k, r) in v["mul_mod"].as_array().unwrap().iter().enumerate() {
        expect_u(
            num::mul_mod(us(&r[0]), us(&r[1]), us(&r[2])),
            &r[3],
            &format!("mul_mod #{k}"),
        );
    }
    for (k, r) in v["sqrt"].as_array().unwrap().iter().enumerate() {
        let x = us(&r[0]);
        assert_eq!(num::sqrt(x), Ok(us(&r[1])), "sqrt #{k}");
        assert_eq!(num::sqrt_up(x), Ok(us(&r[2])), "sqrt_up #{k}");
    }
    for (k, r) in v["signed_div"].as_array().unwrap().iter().enumerate() {
        let (a, b) = (is(&r[0]), is(&r[1]));
        expect_i(num::floor_div(a, b), &r[2], &format!("floor_div #{k}"));
        expect_i(num::ceil_div(a, b), &r[3], &format!("ceil_div #{k}"));
    }
}

/// A040 integrated walk: 256 alternating fills between two accounts with fees, replayed in Rust.
/// After every fill the positions, cash, order-free deficits of both accounts and the reserve's
/// endpoint slacks must equal the Fraction reference, and value is conserved.
#[test]
fn integrated_fill_trace_matches_reference_and_conserves_value() {
    let v = load("a");
    let q = num::Q;
    let mut a = ledger::Value {
        lots: 0,
        cash_q: I256::from(120_000_000u64).checked_mul(q.as_i256()).unwrap(),
    };
    let mut b = ledger::Value {
        lots: 0,
        cash_q: I256::from(100_000_000u64).checked_mul(q.as_i256()).unwrap(),
    };
    let reserve = ledger::Value {
        lots: 0,
        cash_q: I256::from(100_000_000_000u64)
            .checked_mul(q.as_i256())
            .unwrap(),
    };
    let start_total = a.cash_q.checked_add(b.cash_q).unwrap();
    let mut fees = U256::ZERO;
    let none = ledger::Orders::default();
    for (k, r) in v["trace"].as_array().unwrap().iter().enumerate() {
        let buy_a = r[0].as_u64() == Some(1);
        let lots = r[1].as_u64().unwrap();
        let tick = u16::try_from(r[2].as_u64().unwrap()).unwrap();
        let (bf, sf) = (us(&r[3]), us(&r[4]));
        if buy_a {
            (a, b) = ledger::fill(&a, &b, lots, tick, bf, sf).unwrap();
        } else {
            (b, a) = ledger::fill(&b, &a, lots, tick, bf, sf).unwrap();
        }
        fees = fees
            .checked_add(bf)
            .and_then(|f| f.checked_add(sf))
            .unwrap();
        assert_eq!(a.cash_q, is(&r[5]), "a cash #{k}");
        assert_eq!(b.cash_q, is(&r[6]), "b cash #{k}");
        assert_eq!(I256::from(a.lots), is(&r[7]), "a lots #{k}");
        assert_eq!(I256::from(b.lots), is(&r[8]), "b lots #{k}");
        let (d0a, d1a) = ledger::deficits(&a, &none).unwrap();
        let (d0b, d1b) = ledger::deficits(&b, &none).unwrap();
        assert_eq!(
            (d0a, d1a, d0b, d1b),
            (us(&r[9]), us(&r[10]), us(&r[11]), us(&r[12])),
            "deficits #{k}"
        );
        let s = ledger::slacks(
            &reserve,
            d0a.checked_add(d0b).unwrap(),
            d1a.checked_add(d1b).unwrap(),
            U256::ZERO,
            U256::ZERO,
        )
        .unwrap();
        assert_eq!(s, (is(&r[13]), is(&r[14])), "reserve slacks #{k}");
        // Conservation: lots net to zero and cash + fees is constant.
        assert_eq!(a.lots.checked_add(b.lots), Some(0));
        assert_eq!(
            a.cash_q
                .checked_add(b.cash_q)
                .unwrap()
                .checked_add(fees.as_i256())
                .unwrap(),
            start_total
        );
    }
}

/// Ledger equity and payout atoms across random accounts and settlement prices (exact).
#[test]
fn settlement_equity_and_payout_match_reference() {
    let v = load("a");
    for (k, r) in v["ledger"].as_array().unwrap().iter().enumerate() {
        let acct = ledger::Value {
            lots: i128::try_from(is(&r[1])).unwrap(),
            cash_q: is(&r[0]),
        };
        let e = ledger::equity(&acct, us(&r[2])).unwrap();
        assert_eq!(e, is(&r[3]), "equity #{k}");
        let raw = ledger::raw_claim_q(&acct, us(&r[2])).unwrap();
        assert_eq!(
            ledger::payout_atoms(raw).unwrap(),
            us(&r[4]),
            "payout atoms #{k}"
        );
    }
}

/// Premium accrued over funding-stop and surcharge boundaries: exact, rounded up once.
#[test]
fn premium_cumulative_matches_reference_exactly() {
    let v = load("a");
    let tariff = funding::Tariff {
        hazard0_wad_per_day: U256::new(100_000_000_000_000),
        hazard1_wad_per_day: U256::new(100_000_000_000_000),
        load_wad: num::WAD,
    };
    for (k, r) in v["premium"].as_array().unwrap().iter().enumerate() {
        let seg = funding::Segment {
            principal_cash_q: is(&r[0]),
            lots: i128::try_from(is(&r[1])).unwrap(),
            rate_q_per_lot_sec: is(&r[2]),
            start: 0,
            funding_stop: u64::try_from(us(&r[4])).unwrap(),
            surcharge_until: u64::try_from(us(&r[5])).unwrap(),
        };
        let until = u64::try_from(us(&r[3])).unwrap();
        assert_eq!(
            funding::cumulative(&seg, &tariff, until),
            Ok(us(&r[6])),
            "premium #{k}"
        );
    }
}

// --------------------------------------------------------------------------- B lane

use eros_math::{admission as oa, lifecycle as lc, liquidation as lq, margin as mg, pricing as pr};

const ENV_H: [u64; 1] = [1_000_000_000_000];
const ENV_S: [U256; 1] = [U256::ZERO];

/// `contracts/test/math/B/B011.t.sol` `RiskFixture.profile(cap, true)`; values cross-checked
/// against the `profile` block in b.json.
fn profile(cap: u128) -> mg::RiskParams<'static> {
    let env = mg::Envelope {
        h_secs: &ENV_H,
        sigma_wad: &ENV_S,
        valid_from: 0,
        valid_until: u64::MAX,
    };
    mg::RiskParams {
        h0_secs: U256::new(300),
        absorption_claims_per_min: U256::new(1000),
        queue_secs: U256::ZERO,
        hazard0_wad_per_day: U256::new(100_000_000_000_000),
        hazard1_wad_per_day: U256::new(100_000_000_000_000),
        epsilon_wad: U256::new(10_000_000_000_000_000),
        gamma_wad: U256::new(1_500_000_000_000_000_000),
        s_wad: U256::new(5_000_000_000_000_000),
        lambda_wad_per_claim: U256::new(1_000_000_000_000),
        template: mg::Template::Scheduled,
        calibrated: true,
        deployment_cap_x: U256::new(cap),
        realized: env,
        template_env: env,
    }
}

/// Tolerance T-1 from the Solidity differential test: result >= the reference's upper bracket and
/// at most max(ref / 1e12, 1000) above it.
fn assert_upper(got: U256, ref_hi: U256, what: &str) {
    assert!(got >= ref_hi, "{what}: {got} below reference {ref_hi}");
    let tol = (ref_hi / U256::new(1_000_000_000_000)).max(U256::new(1000));
    assert!(
        got - ref_hi <= tol,
        "{what}: {got} too far above reference {ref_hi}"
    );
}

#[test]
fn fixture_profile_matches_exported_profile() {
    let v = load("b");
    let p = &v["profile"];
    let f = profile(5);
    assert_eq!(f.h0_secs, us(&p["h0Secs"]));
    assert_eq!(
        f.absorption_claims_per_min,
        us(&p["absorptionClaimsPerMin"])
    );
    assert_eq!(f.hazard0_wad_per_day, us(&p["hazard0WadPerDay"]));
    assert_eq!(f.hazard1_wad_per_day, us(&p["hazard1WadPerDay"]));
    assert_eq!(f.epsilon_wad, us(&p["epsilonWad"]));
    assert_eq!(f.gamma_wad, us(&p["gammaWad"]));
    assert_eq!(f.s_wad, us(&p["sWad"]));
    assert_eq!(f.lambda_wad_per_claim, us(&p["lambdaWadPerClaim"]));
    assert_eq!(ENV_H[0], p["envelope"]["hSecs"][0].as_u64().unwrap());
}

/// Margin kernel across sizes 1..2^40 lots, prices 0.001..0.999 and 1 s..29 days to T.
#[test]
fn margin_kernel_matches_reference_within_t1() {
    let v = load("b");
    let p = profile(5);
    let mut full_seen = 0;
    for (k, r) in v["margin"].as_array().unwrap().iter().enumerate() {
        let m = mg::side_margin(
            us(&r[0]),
            r[1].as_bool().unwrap(),
            us(&r[2]),
            us(&r[3]),
            U256::ZERO,
            &p,
        )
        .unwrap();
        if r[6].as_bool().unwrap() {
            full_seen += 1;
            assert!(
                m.full_backing,
                "margin #{k}: reference requires full backing"
            );
            assert_eq!(
                m.im_q,
                us(&r[5]),
                "margin #{k}: full-backing IM = worst loss"
            );
        } else {
            assert_upper(m.mm_q, us(&r[4]), &format!("margin #{k} MM"));
            assert_upper(m.im_q, us(&r[5]), &format!("margin #{k} IM"));
        }
    }
    assert!(
        full_seen > 0,
        "vectors must exercise the full-backing branch"
    );
}

#[test]
fn tail_k_and_full_backing_match_reference() {
    let v = load("b");
    for (k, r) in v["tail"].as_array().unwrap().iter().enumerate() {
        let t = mg::tail(
            us(&r[0]),
            us(&r[1]),
            r[2].as_bool().unwrap(),
            U256::new(10_000_000_000_000_000),
        )
        .unwrap();
        assert_eq!(t.full_backing, r[3].as_bool().unwrap(), "tail #{k}");
        if !t.full_backing {
            assert_upper(t.k_wad, us(&r[4]), &format!("tail #{k} k"));
        }
    }
}

/// TWAPs over irregular, same-second-replaced and invalid samples (exact, floored).
#[test]
fn twap_windows_match_reference_exactly() {
    let v = load("b");
    for (k, r) in v["twap"].as_array().unwrap().iter().enumerate() {
        let samples: Vec<pr::Sample> = r[0]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| pr::Sample {
                t: s[0].as_u64().unwrap(),
                price_wad: is(&s[1]),
                valid: s[2].as_bool().unwrap(),
            })
            .collect();
        let t = pr::twap(&samples, r[1].as_u64().unwrap(), r[2].as_u64().unwrap(), 30).unwrap();
        assert_eq!(t.available, r[3].as_bool().unwrap(), "twap #{k} available");
        assert_eq!(t.covered_secs, us(&r[5]), "twap #{k} coverage");
        if t.available {
            assert_eq!(t.twap_wad, is(&r[4]), "twap #{k} value");
        }
    }
}

#[test]
fn liquidation_size_estimate_and_bankruptcy_tick_match_reference() {
    let v = load("b");
    for (k, r) in v["estimate"].as_array().unwrap().iter().enumerate() {
        let (lots, full) = lq::size_estimate_lots(
            us(&r[0]),
            is(&r[1]),
            is(&r[2]),
            U256::new(5_000_000_000_000_000),
            U256::new(1_000_000_000_000),
        )
        .unwrap();
        assert_eq!(full, r[4].as_bool().unwrap(), "estimate #{k} full");
        let want = us(&r[3]);
        assert!(
            lots >= want && lots <= want + U256::ONE,
            "estimate #{k}: {lots} vs {want}"
        );
    }
    for (k, r) in v["bankruptcy"].as_array().unwrap().iter().enumerate() {
        let got = lq::bankruptcy_tick(
            is(&r[0]),
            us(&r[1]),
            is(&r[2]),
            us(&r[3]),
            us(&r[4]),
            is(&r[5]),
        )
        .unwrap();
        if r[7].as_bool().unwrap() {
            assert_eq!(
                got,
                Some(u16::try_from(r[6].as_u64().unwrap()).unwrap()),
                "bankruptcy #{k}"
            );
        } else {
            assert_eq!(got, None, "bankruptcy #{k}");
        }
    }
}

/// Stage boundaries around T-12.5h, T-12h, T-1h, T and early halts (inclusive, strongest wins).
#[test]
fn wind_down_stages_match_reference() {
    let v = load("b");
    for (k, r) in v["stage"].as_array().unwrap().iter().enumerate() {
        let sv = lc::derive_stage(
            r[0].as_u64().unwrap(),
            r[1].as_u64().unwrap(),
            r[2].as_u64().unwrap(),
            r[3].as_bool().unwrap(),
            false,
        );
        assert_eq!(
            sv.stage as u8,
            u8::try_from(r[4].as_u64().unwrap()).unwrap(),
            "stage #{k}"
        );
        assert_eq!(
            sv.full_backing_by_time,
            r[5].as_bool().unwrap(),
            "stage #{k} full backing"
        );
        assert_eq!(
            sv.funding_frozen,
            r[6].as_bool().unwrap(),
            "stage #{k} funding frozen"
        );
    }
}

/// All-prefix admission: whatever the Rust kernel admits, the reference admits too, and every
/// mixture of partial fills of the resting book stays solvent (reference enumeration).
#[test]
fn admitted_order_sets_are_safe_for_every_fill_prefix() {
    let v = load("b");
    let p = profile(5);
    let books: Vec<oa::OrderSums> = v["admission_books"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bk| {
            bk.as_array()
                .unwrap()
                .iter()
                .fold(oa::OrderSums::default(), |s, o| {
                    let tick = u16::try_from(o[2].as_u64().unwrap()).unwrap();
                    oa::add_order(s, o[0].as_bool().unwrap(), us(&o[1]), tick, U256::ZERO).unwrap()
                })
        })
        .collect();
    let unit = I256::new(1000 * 1_000_000_000_000_000_000);
    let mut admitted = 0;
    for (k, r) in v["admission"].as_array().unwrap().iter().enumerate() {
        let s = books[usize::try_from(r[0].as_u64().unwrap()).unwrap()];
        let x = is(&r[1]);
        let cash = is(&r[2]);
        let e0 = cash - s.fee_cap_q.as_i256() - s.bid_value_q.as_i256();
        let e1 = cash - s.fee_cap_q.as_i256() + unit * x
            - (U256::new(1000 * 1_000_000_000_000_000_000) * U256::from(s.ask_lots)).as_i256()
            + s.ask_value_q.as_i256();
        let cov = oa::CoverageInput {
            d0_q: if e0 < I256::ZERO {
                e0.unsigned_abs()
            } else {
                U256::ZERO
            },
            d1_q: if e1 < I256::ZERO {
                e1.unsigned_abs()
            } else {
                U256::ZERO
            },
            deficit_cap_q: U256::new(2000) * U256::new(1_000_000_000_000_000_000_000_000),
            market_ok: true,
        };
        let pricing = oa::Pricing {
            q_wad: U256::new(600_000_000_000_000_000),
            secs_to_t: U256::new(3600),
            now_ts: U256::ZERO,
        };
        let (ok, _) = oa::admit(
            &oa::Account {
                cash_q: cash,
                lots: x,
            },
            &s,
            &pricing,
            &p,
            &cov,
        )
        .unwrap();
        if ok {
            admitted += 1;
            assert!(
                r[3].as_bool().unwrap(),
                "admission #{k}: Rust admits what the reference rejects"
            );
            assert!(
                r[4].as_bool().unwrap(),
                "admission #{k}: an admitted prefix is unsafe"
            );
        }
    }
    assert!(admitted > 0, "vectors must include admitted states");
}
