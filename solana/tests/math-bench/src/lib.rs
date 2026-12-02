//! Test-only SBF program: instruction data byte 0 selects one eros-math workload, so LiteSVM can
//! report its compute units (CP02 micro-benchmark, feeds CAPACITY.md). Never deployed.
#![allow(clippy::arithmetic_side_effects)]

use core::hint::black_box;
use eros_math::{
    admission as oa, funding, ledger, liquidation as lq, margin as mg, num, pricing as pr, I256,
    U256,
};

pub const CASES: &[(u8, &str)] = &[
    (0, "baseline (entrypoint only)"),
    (1, "mul_div, 512-bit path"),
    (2, "sqrt_up of a 255-bit value"),
    (3, "side_margin, leveraged path (1e6 lots, q=0.6, 29 days)"),
    (4, "side_margin, 2^40 lots"),
    (5, "tail (eps', Cantelli k)"),
    (6, "premium cumulative, 3600 s across stop + surcharge"),
    (7, "twap over 64 samples"),
    (8, "admit: 3-order book (two side margins + e_min)"),
    (9, "safe_taker_cap: 2^10 request, 11 halvings all rejected"),
    (10, "fill + both deficits + reserve slacks"),
    (11, "liquidation: size estimate + bankruptcy tick"),
    (
        12,
        "safe_taker_cap: 2^40 request, 41 halvings (over 1.4M CU before the CP06 fast paths)",
    ),
    (
        13,
        "safe_taker_cap: 64 halvings with a resting ask (over 1.4M CU)",
    ),
];

const H: [u64; 1] = [1_000_000_000_000];
const S: [U256; 1] = [U256::ZERO];

fn profile() -> mg::RiskParams<'static> {
    let env = mg::Envelope {
        h_secs: &H,
        sigma_wad: &S,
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
        deployment_cap_x: U256::new(5),
        realized: env,
        template_env: env,
    }
}

const Q6: U256 = U256::new(600_000_000_000_000_000);
const DAYS29: U256 = U256::new(29 * 86_400);

/// Runs one workload; `Err(code)` if the kernel returned an error (a broken bench, not a result).
/// Each workload is its own non-inlined function so SBF stack frames stay separate (4 KiB each).
pub fn run_case(id: u8) -> Result<(), u32> {
    match id {
        0 => Ok(()),
        1 => case_1(),
        2 => case_2(),
        3 => case_3(),
        4 => case_4(),
        5 => case_5(),
        6 => case_6(),
        7 => case_7(),
        8 => case_8(),
        9 => case_9(),
        10 => case_10(),
        11 => case_11(),
        12 => case_12(),
        13 => taker_cap_search(1 << 63),
        _ => Err(1),
    }
}

#[inline(never)]
fn case_1() -> Result<(), u32> {
    let x = U256::from_words(1 << 72, 7);
    black_box(
        num::mul_div(black_box(x), black_box(x), U256::from_words(1 << 100, 3))
            .map_err(|_| 1000 + 1u32)?,
    );
    Ok(())
}

#[inline(never)]
fn case_2() -> Result<(), u32> {
    black_box(num::sqrt_up(black_box(U256::MAX >> 1u32)).map_err(|_| 1000 + 2u32)?);
    Ok(())
}

#[inline(never)]
fn case_3() -> Result<(), u32> {
    black_box(
        mg::side_margin(
            black_box(U256::new(1_000_000)),
            true,
            Q6,
            DAYS29,
            U256::ZERO,
            &profile(),
        )
        .map_err(|_| 1000 + 3u32)?,
    );
    Ok(())
}

#[inline(never)]
fn case_4() -> Result<(), u32> {
    black_box(
        mg::side_margin(
            black_box(U256::new(1 << 40)),
            false,
            Q6,
            DAYS29,
            U256::ZERO,
            &profile(),
        )
        .map_err(|_| 1000 + 4u32)?,
    );
    Ok(())
}

#[inline(never)]
fn case_5() -> Result<(), u32> {
    black_box(
        mg::tail(
            black_box(U256::new(3_000_000_000_000_000)),
            U256::new(1_000_000_000_000_000),
            true,
            U256::new(10_000_000_000_000_000),
        )
        .map_err(|_| 1000 + 5u32)?,
    );
    Ok(())
}

#[inline(never)]
fn case_6() -> Result<(), u32> {
    let seg = funding::Segment {
        principal_cash_q: I256::from(-5_000_000i64) * num::Q.as_i256(),
        lots: 1_000_000,
        rate_q_per_lot_sec: I256::new(123_456_789),
        start: 0,
        funding_stop: 1_200,
        surcharge_until: 2_400,
    };
    let t = funding::Tariff {
        hazard0_wad_per_day: U256::new(100_000_000_000_000),
        hazard1_wad_per_day: U256::new(100_000_000_000_000),
        load_wad: num::WAD,
    };
    black_box(funding::cumulative(black_box(&seg), &t, 3_600).map_err(|_| 1000 + 6u32)?);
    Ok(())
}

#[inline(never)]
fn case_7() -> Result<(), u32> {
    let mut ss = [pr::Sample::default(); 64];
    for (k, s) in ss.iter_mut().enumerate() {
        *s = pr::Sample {
            t: 10_000 + 5 * k as u64,
            price_wad: I256::new(500_000_000_000_000_000 + k as i128),
            valid: k % 7 != 0,
        };
    }
    black_box(pr::twap(black_box(&ss), 10_320, 300, 30).map_err(|_| 1000 + 7u32)?);
    Ok(())
}

#[inline(never)]
fn case_8() -> Result<(), u32> {
    let s = oa::add_order(
        oa::OrderSums::default(),
        true,
        U256::new(3),
        620,
        U256::ZERO,
    )
    .map_err(|_| 1000 + 8u32)?;
    let s = oa::add_order(s, false, U256::new(2), 580, U256::ZERO).map_err(|_| 1000 + 8u32)?;
    let s = oa::add_order(s, false, U256::ONE, 600, U256::ZERO).map_err(|_| 1000 + 8u32)?;
    let a = oa::Account {
        cash_q: I256::from(4_000u64) * num::Q.as_i256(),
        lots: I256::new(2),
    };
    let pricing = oa::Pricing {
        q_wad: Q6,
        secs_to_t: U256::new(3600),
        now_ts: U256::ZERO,
    };
    let cov = oa::CoverageInput {
        deficit_cap_q: U256::MAX,
        market_ok: true,
        ..oa::CoverageInput::default()
    };
    black_box(oa::admit(black_box(&a), &s, &pricing, &profile(), &cov).map_err(|_| 1000 + 8u32)?);
    Ok(())
}

#[inline(never)]
fn case_9() -> Result<(), u32> {
    taker_cap_search(1 << 10)
}

#[inline(never)]
fn case_12() -> Result<(), u32> {
    taker_cap_search(1 << 40)
}

#[inline(never)]
fn taker_cap_search(requested: u128) -> Result<(), u32> {
    // A resting ask exercises both side margins in the 64-halving case. Coverage rejects
    // candidates above the margin kernel's 2^40-lot domain before evaluating either margin.
    let resting = if requested > 1 << 40 {
        oa::add_order(oa::OrderSums::default(), false, U256::ONE, 600, num::Q)
            .map_err(|_| 1009u32)?
    } else {
        oa::OrderSums::default()
    };
    let req = oa::TakerRequest {
        requested_lots: U256::new(requested),
        is_bid: true,
        limit_tick: 600,
        fee_cap_per_lot_q: num::Q,
        min_lots: U256::ONE,
    };
    let a = oa::Account {
        cash_q: I256::ONE,
        lots: I256::ZERO,
    };
    let pricing = oa::Pricing {
        q_wad: Q6,
        secs_to_t: DAYS29,
        now_ts: U256::ZERO,
    };
    // Real order-aware endpoint deficits (as in RiskDifferential.t.sol `_cov`): an account with
    // one Q of cash is underfunded at every candidate size, so every halving runs.
    let cov = |a: &oa::Account, s: &oa::OrderSums| {
        let c = a.cash_q - s.fee_cap_q.as_i256();
        let e0 = c - s.bid_value_q.as_i256();
        let unit = I256::new(1000 * 1_000_000_000_000_000_000);
        let e1 = c + unit * a.lots - unit * I256::from(s.ask_lots) + s.ask_value_q.as_i256();
        let d = |e: I256| {
            if e < I256::ZERO {
                e.unsigned_abs()
            } else {
                U256::ZERO
            }
        };
        Ok(oa::CoverageInput {
            d0_q: d(e0),
            d1_q: d(e1),
            deficit_cap_q: if s.bid_lots > 1 << 40 {
                U256::ZERO
            } else {
                U256::MAX
            },
            market_ok: true,
        })
    };
    let (cap, steps, _) = black_box(
        oa::safe_taker_cap(black_box(&req), &a, &resting, &pricing, &profile(), cov)
            .map_err(|_| 1009u32)?,
    );
    assert_eq!(cap, U256::ZERO);
    assert_eq!(steps, requested.ilog2() + 1);
    Ok(())
}

#[inline(never)]
fn case_10() -> Result<(), u32> {
    let a = ledger::Value {
        lots: 0,
        cash_q: I256::from(1_000_000u64) * num::Q.as_i256(),
    };
    let (b, s) = ledger::fill(black_box(&a), &a, 1_000, 613, U256::new(3), U256::new(7))
        .map_err(|_| 1000 + 10u32)?;
    let none = ledger::Orders::default();
    let (d0b, d1b) = ledger::deficits(&b, &none).map_err(|_| 1000 + 10u32)?;
    let (d0s, d1s) = ledger::deficits(&s, &none).map_err(|_| 1000 + 10u32)?;
    let reserve = ledger::Value {
        lots: 0,
        cash_q: I256::from(100_000_000u64) * num::Q.as_i256(),
    };
    black_box(
        ledger::slacks(&reserve, d0b + d0s, d1b + d1s, U256::ZERO, U256::ZERO)
            .map_err(|_| 1000 + 10u32)?,
    );
    Ok(())
}

#[inline(never)]
fn case_11() -> Result<(), u32> {
    black_box(
        lq::size_estimate_lots(
            black_box(U256::new(1) << 100u32),
            I256::new(1) << 90u32,
            I256::new(1_000_000),
            U256::new(5_000_000_000_000_000),
            U256::new(1_000_000_000_000),
        )
        .map_err(|_| 1000 + 11u32)?,
    );
    black_box(
        lq::bankruptcy_tick(
            black_box(I256::new(1_000_000)),
            U256::new(400_000),
            I256::from(-200_000i64) * num::Q.as_i256(),
            Q6,
            U256::new(400_000) * num::Q,
            I256::ZERO,
        )
        .map_err(|_| 1000 + 11u32)?,
    );
    Ok(())
}

#[cfg(target_os = "solana")]
mod entry {
    use solana_account_info::AccountInfo;
    use solana_program_error::{ProgramError, ProgramResult};
    use solana_pubkey::Pubkey;

    solana_program_entrypoint::entrypoint!(process_instruction);

    fn process_instruction(
        _program_id: &Pubkey,
        _accounts: &[AccountInfo],
        data: &[u8],
    ) -> ProgramResult {
        let id = *data.first().ok_or(ProgramError::InvalidInstructionData)?;
        super::run_case(id).map_err(ProgramError::Custom)
    }
}
