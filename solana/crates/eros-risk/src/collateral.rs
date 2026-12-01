//! `CollateralVault` ledger logic (contracts/src/vaults/CollateralVault.sol), without the token
//! transfers: the program moves SPL tokens around these updates (SD-09, SD-17). Custody identity
//! in Q:
//! recognizedAtoms*Q = Σ freeAtoms*Q + Σ (marketAtoms*Q - marketDebitQ) + totalFeeEscrowQ
//!                     + Σ claimAtoms*Q.
//!
//! The vault is global (one per collateral mint) and `UserFundsS` is one owner's free balance and
//! fee escrow: these are the host's. `MarketCustodyS` (one market's allocation) and the claim
//! entitlements are the market's own storage, updated by `custody`.

use crate::error::{RiskError, R};
use crate::event::Event;
use crate::pod::{Addr, U256s};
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

/// `freeAtoms[owner] += atoms`.
pub fn credit_free(u: &mut UserFundsS, atoms: U256) -> R<()> {
    add(&mut u.free_atoms, atoms)
}

/// `freeAtoms[owner] -= atoms`.
pub fn debit_free(u: &mut UserFundsS, atoms: U256) -> R<()> {
    sub(&mut u.free_atoms, atoms)
}

/// `feeEscrowQ[owner] += amountQ`.
pub fn fee_escrow_add(u: &mut UserFundsS, amount_q: U256) -> R<()> {
    add(&mut u.fee_escrow_q, amount_q)
}

/// `totalFeeEscrowQ += amountQ`.
pub fn total_fee_escrow_add(v: &mut VaultS, amount_q: U256) -> R<()> {
    add(&mut v.total_fee_escrow_q, amount_q)
}

/// `recognizedAtoms -= atoms`.
pub fn unrecognize(v: &mut VaultS, atoms: U256) -> R<()> {
    sub(&mut v.recognized_atoms, atoms)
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
