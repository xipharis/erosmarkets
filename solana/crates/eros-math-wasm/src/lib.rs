//! WebAssembly preview package: the same `eros-math` kernel the programs run, for frontend and SDK
//! previews (CP02 task 5). Every export takes and returns JSON; 256-bit values are decimal strings
//! (JavaScript numbers can't hold them; callers use `BigInt`). Field names follow the Solidity
//! structs (camelCase), so EVM-era callers map one to one.
//!
//! The JSON layer is the only code here: no economics, no rounding, no defaults beyond "missing
//! optional field = zero/false" as documented per export.

use eros_math::margin::{Envelope, RiskParams, Template};
use eros_math::{
    admission as oa, ledger, lifecycle as lc, liquidation as lq, margin as mg, pricing as pr,
};
use eros_math::{MathError, I256, U256};
use serde_json::{json, Value};
use wasm_bindgen::prelude::*;

type Out = Result<String, JsError>;

fn bad(what: &str) -> JsError {
    JsError::new(&format!("bad input: {what}"))
}

fn math(e: MathError) -> JsError {
    JsError::new(&format!("MathError::{e:?}"))
}

fn parse(input: &str) -> Result<Value, JsError> {
    serde_json::from_str(input).map_err(|e| JsError::new(&format!("bad JSON: {e}")))
}

fn u(v: &Value, k: &str) -> Result<U256, JsError> {
    match &v[k] {
        Value::String(s) => s.parse().map_err(|_| bad(k)),
        Value::Number(n) => n.as_u64().map(U256::from).ok_or_else(|| bad(k)),
        Value::Null => Ok(U256::ZERO),
        _ => Err(bad(k)),
    }
}

fn i(v: &Value, k: &str) -> Result<I256, JsError> {
    match &v[k] {
        Value::String(s) => s.parse().map_err(|_| bad(k)),
        Value::Number(n) => n.as_i64().map(I256::from).ok_or_else(|| bad(k)),
        Value::Null => Ok(I256::ZERO),
        _ => Err(bad(k)),
    }
}

fn u64_(v: &Value, k: &str) -> Result<u64, JsError> {
    u64::try_from(u(v, k)?).map_err(|_| bad(k))
}

fn b(v: &Value, k: &str) -> Result<bool, JsError> {
    match &v[k] {
        Value::Bool(x) => Ok(*x),
        Value::Null => Ok(false),
        _ => Err(bad(k)),
    }
}

fn s(x: impl ToString) -> Value {
    Value::String(x.to_string())
}

struct EnvelopeBuf {
    h: Vec<u64>,
    sigma: Vec<U256>,
    from: u64,
    until: u64,
}

fn envelope(v: &Value) -> Result<EnvelopeBuf, JsError> {
    let arr = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let h = arr("hSecs")
        .iter()
        .map(|x| {
            x.as_u64()
                .or_else(|| x.as_str()?.parse().ok())
                .ok_or_else(|| bad("hSecs"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sigma = arr("sigmaWad")
        .iter()
        .map(|x| match x {
            Value::String(s) => s.parse::<U256>().map_err(|_| bad("sigmaWad")),
            Value::Number(n) => n.as_u64().map(U256::from).ok_or_else(|| bad("sigmaWad")),
            _ => Err(bad("sigmaWad")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(EnvelopeBuf {
        h,
        sigma,
        from: u64_(v, "validFrom")?,
        until: u64_(v, "validUntil")?,
    })
}

fn template(v: &Value) -> Result<Template, JsError> {
    match &v["template"] {
        Value::String(t) => match t.as_str() {
            "SCHEDULED" => Ok(Template::Scheduled),
            "CONTINUOUS" => Ok(Template::Continuous),
            "DEADLINE" => Ok(Template::Deadline),
            "UNSCHEDULED" => Ok(Template::Unscheduled),
            _ => Err(bad("template")),
        },
        Value::Number(n) => match n.as_u64() {
            Some(0) => Ok(Template::Scheduled),
            Some(1) => Ok(Template::Continuous),
            Some(2) => Ok(Template::Deadline),
            Some(3) => Ok(Template::Unscheduled),
            _ => Err(bad("template")),
        },
        _ => Err(bad("template")),
    }
}

fn env(e: &EnvelopeBuf) -> Envelope<'_> {
    Envelope {
        h_secs: &e.h,
        sigma_wad: &e.sigma,
        valid_from: e.from,
        valid_until: e.until,
    }
}

/// Owned risk profile; `params()` borrows it as the kernel's `RiskParams`.
struct Profile {
    v: Value,
    realized: EnvelopeBuf,
    template_env: EnvelopeBuf,
    template: Template,
}

impl Profile {
    fn new(v: &Value) -> Result<Self, JsError> {
        Ok(Self {
            realized: envelope(&v["realized"])?,
            template_env: envelope(&v["templateEnv"])?,
            template: template(v)?,
            v: v.clone(),
        })
    }
    fn params(&self) -> Result<RiskParams<'_>, JsError> {
        Ok(RiskParams {
            h0_secs: u(&self.v, "h0Secs")?,
            absorption_claims_per_min: u(&self.v, "absorptionClaimsPerMin")?,
            queue_secs: u(&self.v, "queueSecs")?,
            hazard0_wad_per_day: u(&self.v, "hazard0WadPerDay")?,
            hazard1_wad_per_day: u(&self.v, "hazard1WadPerDay")?,
            epsilon_wad: u(&self.v, "epsilonWad")?,
            gamma_wad: u(&self.v, "gammaWad")?,
            s_wad: u(&self.v, "sWad")?,
            lambda_wad_per_claim: u(&self.v, "lambdaWadPerClaim")?,
            template: self.template,
            calibrated: b(&self.v, "calibrated")?,
            deployment_cap_x: u(&self.v, "deploymentCapX")?,
            realized: env(&self.realized),
            template_env: env(&self.template_env),
        })
    }
}

fn margin_json(m: &mg::Margin) -> Value {
    json!({"mmQ": s(m.mm_q), "imQ": s(m.im_q), "worstQ": s(m.worst_q), "fullBacking": m.full_backing, "reason": m.reason, "capX": s(m.cap_x)})
}

/// `MarginMath.sideMargin`. Input: `{absLots, isLong, qWad, secsToT, nowTs, profile}`.
#[wasm_bindgen(js_name = sideMargin)]
pub fn side_margin(input: &str) -> Out {
    let v = parse(input)?;
    let p = Profile::new(&v["profile"])?;
    let m = mg::side_margin(
        u(&v, "absLots")?,
        b(&v, "isLong")?,
        u(&v, "qWad")?,
        u(&v, "secsToT")?,
        u(&v, "nowTs")?,
        &p.params()?,
    )
    .map_err(math)?;
    Ok(margin_json(&m).to_string())
}

/// `MarginMath.health` at the account's own side margin. Input: `{cashQ, lots, qWad, secsToT, nowTs, profile}`.
#[wasm_bindgen]
pub fn health(input: &str) -> Out {
    let v = parse(input)?;
    let p = Profile::new(&v["profile"])?;
    let (cash, lots, q) = (i(&v, "cashQ")?, i(&v, "lots")?, u(&v, "qWad")?);
    let m = mg::side_margin(
        lots.unsigned_abs(),
        lots > I256::ZERO,
        q,
        u(&v, "secsToT")?,
        u(&v, "nowTs")?,
        &p.params()?,
    )
    .map_err(math)?;
    let h = mg::health(cash, lots, q, &m).map_err(math)?;
    Ok(json!({"status": h.status as u8, "e0Q": s(h.e0_q), "e1Q": s(h.e1_q), "markEquityQ": s(h.mark_equity_q),
        "mmQ": s(h.mm_q), "imQ": s(h.im_q), "fullBacking": h.full_backing, "margin": margin_json(&m)}).to_string())
}

/// `OrderAdmissionMath.admit` for a full commitment set. Input: `{cashQ, lots, orders: [{isBid, lots, tick, feeCapQ}],
/// qWad, secsToT, nowTs, profile, coverage: {d0Q, d1Q, deficitCapQ, marketOk}}`.
#[wasm_bindgen]
pub fn admit(input: &str) -> Out {
    let v = parse(input)?;
    let p = Profile::new(&v["profile"])?;
    let mut sums = oa::OrderSums::default();
    for o in v["orders"].as_array().cloned().unwrap_or_default() {
        let tick = u16::try_from(u64_(&o, "tick")?).map_err(|_| bad("tick"))?;
        sums = oa::add_order(
            sums,
            b(&o, "isBid")?,
            u(&o, "lots")?,
            tick,
            u(&o, "feeCapQ")?,
        )
        .map_err(math)?;
    }
    let c = &v["coverage"];
    let cov = oa::CoverageInput {
        d0_q: u(c, "d0Q")?,
        d1_q: u(c, "d1Q")?,
        deficit_cap_q: u(c, "deficitCapQ")?,
        market_ok: b(c, "marketOk")?,
    };
    let pricing = oa::Pricing {
        q_wad: u(&v, "qWad")?,
        secs_to_t: u(&v, "secsToT")?,
        now_ts: u(&v, "nowTs")?,
    };
    let a = oa::Account {
        cash_q: i(&v, "cashQ")?,
        lots: i(&v, "lots")?,
    };
    let (ok, reason) = oa::admit(&a, &sums, &pricing, &p.params()?, &cov).map_err(math)?;
    let e_min = oa::e_min_q(a.cash_q, a.lots, pricing.q_wad, &sums).map_err(math)?;
    Ok(json!({"ok": ok, "reason": reason as u8, "eMinQ": s(e_min)}).to_string())
}

/// `LifecycleMath.deriveStage`. Input: `{nowTs, scheduledT, haltAt, monitorRestricted, claimsReady}`.
#[wasm_bindgen(js_name = deriveStage)]
pub fn derive_stage(input: &str) -> Out {
    let v = parse(input)?;
    let sv = lc::derive_stage(
        u64_(&v, "nowTs")?,
        u64_(&v, "scheduledT")?,
        u64_(&v, "haltAt")?,
        b(&v, "monitorRestricted")?,
        b(&v, "claimsReady")?,
    );
    Ok(json!({"stage": sv.stage as u8, "fullBackingByTime": sv.full_backing_by_time, "fundingFrozen": sv.funding_frozen,
        "legacyTakeoverWindow": sv.legacy_takeover_window, "halted": sv.halted}).to_string())
}

/// `LiquidationMath.bankruptcyTick`. Input: `{xLots, closeLots, cashQ, qWad, feeQ, threshold}`; `tick` null = infeasible.
#[wasm_bindgen(js_name = bankruptcyTick)]
pub fn bankruptcy_tick(input: &str) -> Out {
    let v = parse(input)?;
    let t = lq::bankruptcy_tick(
        i(&v, "xLots")?,
        u(&v, "closeLots")?,
        i(&v, "cashQ")?,
        u(&v, "qWad")?,
        u(&v, "feeQ")?,
        i(&v, "threshold")?,
    )
    .map_err(math)?;
    Ok(json!({"tick": t}).to_string())
}

/// `LiquidationMath.sizeEstimateLots`. Input: `{imQ, emQ, xLots, sWad, lambdaWadPerClaim}`.
#[wasm_bindgen(js_name = sizeEstimateLots)]
pub fn size_estimate_lots(input: &str) -> Out {
    let v = parse(input)?;
    let (lots, full) = lq::size_estimate_lots(
        u(&v, "imQ")?,
        i(&v, "emQ")?,
        i(&v, "xLots")?,
        u(&v, "sWad")?,
        u(&v, "lambdaWadPerClaim")?,
    )
    .map_err(math)?;
    Ok(json!({"lots": s(lots), "fullClose": full}).to_string())
}

/// `FeeMath.commitment`. Input: `{valueQ, feeWad}`.
#[wasm_bindgen(js_name = feeCommitment)]
pub fn fee_commitment(input: &str) -> Out {
    let v = parse(input)?;
    Ok(json!({"feeQ": s(ledger::fee_commitment(u(&v, "valueQ")?, u(&v, "feeWad")?).map_err(math)?)}).to_string())
}

/// `LedgerMath.endpoints` + `SettlementMath`: E0, E1, claim and payout atoms at a price.
/// Input: `{lots, cashQ, priceWad}`.
#[wasm_bindgen(js_name = settlementPreview)]
pub fn settlement_preview(input: &str) -> Out {
    let v = parse(input)?;
    let lots = i128::try_from(i(&v, "lots")?).map_err(|_| bad("lots"))?;
    let a = ledger::Value {
        lots,
        cash_q: i(&v, "cashQ")?,
    };
    let (e0, e1) = ledger::endpoints(&a).map_err(math)?;
    let raw = ledger::raw_claim_q(&a, u(&v, "priceWad")?).map_err(math)?;
    Ok(json!({"e0Q": s(e0), "e1Q": s(e1), "rawClaimQ": s(raw), "payoutAtoms": s(ledger::payout_atoms(raw).map_err(math)?)}).to_string())
}

/// `PricingMath.fundingRate`. Input: `{markWad, indexWad}`.
#[wasm_bindgen(js_name = fundingRate)]
pub fn funding_rate(input: &str) -> Out {
    let v = parse(input)?;
    Ok(json!({"rateQPerLotSec": s(pr::funding_rate(u(&v, "markWad")?, u(&v, "indexWad")?).map_err(math)?)}).to_string())
}

/// `PricingMath.twap` over explicit samples. Input: `{samples: [{t, priceWad, valid}], windowEnd, windowSecs, staleSecs}`.
#[wasm_bindgen]
pub fn twap(input: &str) -> Out {
    let v = parse(input)?;
    let samples = v["samples"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|x| {
            Ok(pr::Sample {
                t: u64_(x, "t")?,
                price_wad: i(x, "priceWad")?,
                valid: b(x, "valid")?,
            })
        })
        .collect::<Result<Vec<_>, JsError>>()?;
    let r = pr::twap(
        &samples,
        u64_(&v, "windowEnd")?,
        u64_(&v, "windowSecs")?,
        u64_(&v, "staleSecs")?,
    )
    .map_err(math)?;
    Ok(json!({"available": r.available, "twapWad": s(r.twap_wad), "coveredSecs": s(r.covered_secs), "integral": s(r.integral)}).to_string())
}
