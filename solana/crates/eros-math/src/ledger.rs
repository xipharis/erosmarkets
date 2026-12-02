//! `LedgerMath.sol`, `CoverageMath.sol`, `FeeMath.sol`, `SettlementMath.sol`: the A-lane value
//! identities. E0 = c, E1 = c + 1000Q·n; fills move exactly `lots * tick * Q`.

use crate::num::{
    abs, cash, max_u, min_u, mul_div, mul_div_up, position, positive, signed, Ck, MathError, Res,
    Q, WAD,
};
use ethnum::{I256, U256};

/// `LedgerMath.UNIT`: 1000e18 = Q per winning lot.
pub const UNIT: U256 = U256::new(1_000 * 1_000_000_000_000_000_000);
const I1000: I256 = I256::new(1000);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Value {
    pub lots: i128,
    pub cash_q: I256,
}

/// `LedgerMath.equity`: c + 1000 n pWad (single WAD scale, never divided twice).
pub fn equity(a: &Value, price_wad: U256) -> Res<I256> {
    if price_wad > WAD {
        return Err(MathError::Domain);
    }
    position(I256::from(a.lots))?;
    cash(a.cash_q)?;
    a.cash_q.ck_add(
        I256::from(a.lots)
            .ck_mul(I1000)?
            .ck_mul(price_wad.as_i256())?,
    )
}

/// `LedgerMath.endpoints`: (E0, E1).
pub fn endpoints(a: &Value) -> Res<(I256, I256)> {
    Ok((equity(a, U256::ZERO)?, equity(a, WAD)?))
}

/// `LedgerMath.fill`: buyer gains lots and pays `lots * tick * Q + buyerFee`; seller mirrors.
pub fn fill(
    buyer: &Value,
    seller: &Value,
    lots: u64,
    tick: u16,
    buyer_fee: U256,
    seller_fee: U256,
) -> Res<(Value, Value)> {
    if lots == 0 || tick == 0 || tick >= 1000 {
        return Err(MathError::Domain);
    }
    let value = signed(U256::from(lots).ck_mul(U256::from(tick))?.ck_mul(Q)?)?;
    let lots_i = I256::from(lots);
    let b = Value {
        lots: position(I256::from(buyer.lots).ck_add(lots_i)?)?,
        cash_q: cash(buyer.cash_q.ck_sub(value)?.ck_sub(signed(buyer_fee)?)?)?,
    };
    let s = Value {
        lots: position(I256::from(seller.lots).ck_sub(lots_i)?)?,
        cash_q: cash(seller.cash_q.ck_add(value)?.ck_sub(signed(seller_fee)?)?)?,
    };
    Ok((b, s))
}

/// `LedgerMath.takeover`: the reserve absorbs the trader's whole value.
pub fn takeover(trader: &Value, reserve: &Value) -> Res<Value> {
    Ok(Value {
        lots: position(I256::from(trader.lots).ck_add(I256::from(reserve.lots))?)?,
        cash_q: cash(trader.cash_q.ck_add(reserve.cash_q)?)?,
    })
}

// --------------------------------------------------------------------------- CoverageMath

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Orders {
    pub bid_lots: u128,
    pub bid_value_q: U256,
    pub ask_lots: u128,
    pub ask_value_q: U256,
    pub fee_cap_q: U256,
}

/// `CoverageMath.deficits`: order-aware endpoint deficits (d0 NO, d1 YES).
pub fn deficits(a: &Value, o: &Orders) -> Res<(U256, U256)> {
    crate::prof!(b"ldefic");
    let c = a.cash_q.ck_sub(signed(o.fee_cap_q)?)?;
    let d0 = positive(signed(o.bid_value_q)?.ck_sub(c)?);
    let inner = c
        .ck_add(I256::from(a.lots).ck_mul(UNIT.as_i256())?)?
        .ck_sub(signed(U256::from(o.ask_lots).ck_mul(UNIT)?)?)?
        .ck_add(signed(o.ask_value_q)?)?;
    let d1 = positive(I256::ZERO.ck_sub(inner)?);
    Ok((d0, d1))
}

/// `CoverageMath.slacks`: reserve endpoint value minus deficits, cushion and budget.
pub fn slacks(
    reserve: &Value,
    d0: U256,
    d1: U256,
    cushion: U256,
    budget: U256,
) -> Res<(I256, I256)> {
    let (e0, e1) = endpoints(reserve)?;
    let s0 = e0.ck_sub(signed(d0.ck_add(cushion)?.ck_add(budget)?)?)?;
    let s1 = e1.ck_sub(signed(d1.ck_add(cushion)?.ck_add(budget)?)?)?;
    Ok((s0, s1))
}

/// `CoverageMath.concentration`: max(d0, d1) <= seed / 50.
pub fn concentration(d0: U256, d1: U256, seed_q: U256) -> Res<bool> {
    Ok(max_u(d0, d1) <= seed_q.ck_div(U256::new(50))?)
}

// --------------------------------------------------------------------------- FeeMath

/// `FeeMath.commitment`: ceil(value * fee / 1e18).
pub fn fee_commitment(value_q: U256, fee_wad: U256) -> Res<U256> {
    if fee_wad > WAD {
        return Err(MathError::Domain);
    }
    mul_div_up(value_q, fee_wad, WAD)
}

/// `FeeMath.fragment`: attribution of a precommitted cap between two fill prefixes.
pub fn fee_fragment(cap_q: U256, original: u64, before_lots: u64, after_lots: u64) -> Res<U256> {
    if original == 0 || after_lots > original || before_lots > after_lots {
        return Err(MathError::Domain);
    }
    let o = U256::from(original);
    mul_div(cap_q, U256::from(after_lots), o)?.ck_sub(mul_div(cap_q, U256::from(before_lots), o)?)
}

/// `FeeMath.liquidation`: one atom per lot, keeper gets the floor half.
pub fn fee_liquidation(lots: u64) -> Res<(U256, U256)> {
    let fee = U256::from(lots).ck_mul(Q)?;
    let keeper_q = fee.ck_div(U256::new(2))?;
    Ok((fee.ck_sub(keeper_q)?, keeper_q))
}

// --------------------------------------------------------------------------- SettlementMath

/// `SettlementMath.rawClaimQ`: positive equity at the settlement price.
pub fn raw_claim_q(a: &Value, p: U256) -> Res<U256> {
    Ok(positive(equity(a, p)?))
}

/// `SettlementMath.payoutAtoms`: floor to whole atoms (never rounds money up).
pub fn payout_atoms(raw_q: U256) -> Res<U256> {
    raw_q.ck_div(Q)
}

/// `SettlementMath.recoveryAtoms`: pro-rata share when liabilities exceed what's available.
pub fn recovery_atoms(raw_q: U256, total_q: U256, available_q: U256) -> Res<U256> {
    if total_q == U256::ZERO {
        return Ok(U256::ZERO);
    }
    mul_div(raw_q, min_u(total_q, available_q), total_q)?.ck_div(Q)
}

/// `SettlementMath.shareAtoms`.
pub fn share_atoms(residual_atoms: U256, shares: U256, frozen_total: U256) -> Res<U256> {
    if frozen_total == U256::ZERO {
        return Ok(U256::ZERO);
    }
    mul_div(residual_atoms, shares, frozen_total)
}

/// `SettlementMath.backstopAtoms`: at most 20% of the seed.
pub fn backstop_atoms(seed_atoms: U256, prefunded: U256, shortage: U256) -> Res<U256> {
    Ok(min_u(
        seed_atoms.ck_div(U256::new(5))?,
        min_u(prefunded, shortage),
    ))
}

/// `QMath.abs` re-exported for callers that work in ledger terms.
pub fn abs_lots(lots: i128) -> U256 {
    abs(I256::from(lots))
}
