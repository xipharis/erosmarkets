//! `CollateralVault` ledger logic (contracts/src/vaults/CollateralVault.sol), without the token
//! transfers: the program moves SPL tokens around these updates (SD-09, SD-17). Custody identity
//! in Q:
//! recognizedAtoms*Q = Σ freeAtoms*Q + Σ (marketAtoms*Q - marketDebitQ) + totalFeeEscrowQ
//!                     + Σ claimAtoms*Q.
//!
//! The vault is global (one per collateral mint); `MarketCustodyS` is one market's allocation;
//! `UserFundsS` is one owner's free balance and fee escrow; a claim entitlement is one
//! (market, owner) value.

use crate::error::{RiskError, R};
use crate::event::Event;
use crate::pod::{Addr, U256s, ZERO_ADDR};
use bytemuck::{Pod, Zeroable};
use eros_math::num::{Ck, Q};
use eros_math::U256;

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct VaultS {
    pub recognized_atoms: U256s,
    /// Sum of every `feeEscrowQ` and `keeperPoolQ`.
    pub total_fee_escrow_q: U256s,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct MarketCustodyS {
    pub market_atoms: U256s,
    /// Fractional Q below `marketAtoms * Q` already reclassified out of the market (< 1 atom).
    pub market_debit_q: U256s,
    /// Keeper fee Q reclassified but not yet assigned to a keeper.
    pub keeper_pool_q: U256s,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct UserFundsS {
    pub owner: Addr,
    pub free_atoms: U256s,
    /// Global fee escrow of this beneficiary across markets, in Q.
    pub fee_escrow_q: U256s,
}

fn add(w: &mut U256s, v: U256) -> R<()> {
    w.set(w.get().ck_add(v)?);
    Ok(())
}

fn sub(w: &mut U256s, v: U256) -> R<()> {
    w.set(w.get().ck_sub(v)?);
    Ok(())
}

/// `_checkMarket`: a market can never pay out Q that was reclassified to a fee escrow.
fn check_market(m: &MarketCustodyS) -> R<()> {
    if m.market_atoms.get().ck_mul(Q)? < m.market_debit_q.get() {
        return Err(RiskError::BadUnits);
    }
    Ok(())
}

/// `_takeMarketAtoms`.
fn take_market_atoms(m: &mut MarketCustodyS, atoms: U256) -> R<()> {
    sub(&mut m.market_atoms, atoms)?;
    check_market(m)
}

/// `deposit(atoms)` after the token transfer into the vault succeeded.
pub fn deposit(
    v: &mut VaultS,
    u: &mut UserFundsS,
    atoms: U256,
    ev: &mut impl FnMut(Event),
) -> R<()> {
    if atoms == U256::ZERO {
        return Err(RiskError::TransferFailed);
    }
    add(&mut u.free_atoms, atoms)?;
    add(&mut v.recognized_atoms, atoms)?;
    ev(Event::Deposit {
        owner: u.owner,
        atoms,
    });
    Ok(())
}

/// `withdraw(atoms)`; the program then transfers the tokens out.
pub fn withdraw(v: &mut VaultS, u: &mut UserFundsS, atoms: U256) -> R<()> {
    sub(&mut u.free_atoms, atoms)?;
    sub(&mut v.recognized_atoms, atoms)
}

/// The vault half of `allocate(engine, atoms, reserve)`, before the engine callback.
pub fn allocate(u: &mut UserFundsS, m: &mut MarketCustodyS, atoms: U256) -> R<()> {
    if atoms == U256::ZERO {
        return Err(RiskError::Unauthorized);
    }
    sub(&mut u.free_atoms, atoms)?;
    add(&mut m.market_atoms, atoms)
}

/// `release(owner, atoms)` (engine only).
pub fn release(
    market: &Addr,
    m: &mut MarketCustodyS,
    u: &mut UserFundsS,
    atoms: U256,
    ev: &mut impl FnMut(Event),
) -> R<()> {
    take_market_atoms(m, atoms)?;
    add(&mut u.free_atoms, atoms)?;
    ev(Event::Released {
        market: *market,
        owner: u.owner,
        atoms,
    });
    Ok(())
}

/// `escrow(owner, atoms)` (engine only): market atoms into the owner's claim entitlement.
pub fn escrow(
    market: &Addr,
    m: &mut MarketCustodyS,
    owner: &Addr,
    claim_atoms: &mut U256s,
    atoms: U256,
    ev: &mut impl FnMut(Event),
) -> R<()> {
    if *owner == ZERO_ADDR {
        return Err(RiskError::BadUnits);
    }
    take_market_atoms(m, atoms)?;
    add(claim_atoms, atoms)?;
    ev(Event::Escrowed {
        market: *market,
        owner: *owner,
        atoms,
    });
    Ok(())
}

/// First half of `claim(engine, owner)` (the engine checked `claimsEnabled`).
pub fn take_claim(v: &mut VaultS, claim_atoms: &mut U256s) -> R<U256> {
    let atoms = claim_atoms.get();
    if atoms == U256::ZERO {
        return Err(RiskError::BadUnits);
    }
    claim_atoms.set(U256::ZERO);
    sub(&mut v.recognized_atoms, atoms)?;
    Ok(atoms)
}

/// Second half of `claim`, after `onCashClaim` and the token transfer.
pub fn paid(market: &Addr, owner: &Addr, atoms: U256, ev: &mut impl FnMut(Event)) {
    ev(Event::Paid {
        market: *market,
        owner: *owner,
        atoms,
    });
}

/// `reclassifyFees(protocolBeneficiary, protocolQ, keeperQ)` (engine only, A-I01).
pub fn reclassify_fees(
    v: &mut VaultS,
    market: &Addr,
    m: &mut MarketCustodyS,
    beneficiary: &mut UserFundsS,
    protocol_q: U256,
    keeper_q: U256,
    ev: &mut impl FnMut(Event),
) -> R<()> {
    if beneficiary.owner == ZERO_ADDR {
        return Err(RiskError::BadUnits);
    }
    let debit = m
        .market_debit_q
        .get()
        .ck_add(protocol_q)?
        .ck_add(keeper_q)?;
    sub(&mut m.market_atoms, debit.ck_div(Q)?)?;
    m.market_debit_q.set(debit.ck_rem(Q)?);
    check_market(m)?;
    add(&mut beneficiary.fee_escrow_q, protocol_q)?;
    add(&mut m.keeper_pool_q, keeper_q)?;
    add(&mut v.total_fee_escrow_q, protocol_q.ck_add(keeper_q)?)?;
    ev(Event::VaultFeesReclassified {
        market: *market,
        beneficiary: beneficiary.owner,
        protocol_q,
        keeper_q,
    });
    Ok(())
}

/// `assignKeeperFee(keeper, amountQ)` (engine only): exact Q to the keeper's escrow, then pay
/// its whole atoms.
pub fn assign_keeper_fee(
    v: &mut VaultS,
    market: &Addr,
    m: &mut MarketCustodyS,
    keeper: &mut UserFundsS,
    amount_q: U256,
    ev: &mut impl FnMut(Event),
) -> R<U256> {
    if keeper.owner == ZERO_ADDR {
        return Err(RiskError::BadUnits);
    }
    sub(&mut m.keeper_pool_q, amount_q)?;
    add(&mut keeper.fee_escrow_q, amount_q)?;
    ev(Event::KeeperFeeAssigned {
        market: *market,
        keeper: keeper.owner,
        amount_q,
    });
    pay_fees(v, keeper, ev)
}

/// `withdrawFees()` / `_payFees`: floor(feeEscrowQ / Q) atoms to the free balance.
pub fn pay_fees(v: &mut VaultS, u: &mut UserFundsS, ev: &mut impl FnMut(Event)) -> R<U256> {
    let atoms = u.fee_escrow_q.get().ck_div(Q)?;
    if atoms == U256::ZERO {
        return Ok(U256::ZERO);
    }
    let whole = atoms.ck_mul(Q)?;
    sub(&mut u.fee_escrow_q, whole)?;
    sub(&mut v.total_fee_escrow_q, whole)?;
    add(&mut u.free_atoms, atoms)?;
    ev(Event::FeesPaid {
        owner: u.owner,
        atoms,
    });
    Ok(atoms)
}
