//! The per-market half of `CollateralVault` (contracts/src/vaults/CollateralVault.sol), kept in
//! this market's storage: `marketAtoms`, `marketDebitQ`, `keeperPoolQ` and the claim
//! entitlements `claimAtoms[engine][owner]` (in the owner's trader row, reserve-holder row or the
//! treasury slot). The global half (recognized atoms, free balances, fee escrows) and the token
//! transfers stay with the host. Every step and event keeps the EVM order of
//! `allocate`, `release`, `escrow`, `claim`, `reclassifyFees` and `assignKeeperFee`.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::event::Event;
use crate::host::Host;
use crate::pod::{on, Addr, U256s, ZERO_ADDR};
use eros_math::num::{Ck, Q};
use eros_math::U256;

/// Where an escrowed entitlement is recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimSlot {
    /// A participant's trader row.
    Trader(usize),
    /// A reserve holder's row.
    Holder(usize),
    /// The market treasury.
    Treasury,
}

fn add(w: &mut U256s, v: U256) -> R<()> {
    w.set(w.get().ck_add(v)?);
    Ok(())
}

impl<H: Host> Engine<'_, H> {
    fn market_key(&self) -> Addr {
        self.m.cfg.market_key
    }

    /// `_checkMarket`: a market never pays out Q reclassified to a fee escrow.
    fn check_market(&self) -> R<()> {
        let c = &self.m.custody;
        if c.market_atoms.get().ck_mul(Q)? < c.market_debit_q.get() {
            return Err(RiskError::BadUnits);
        }
        Ok(())
    }

    /// `_takeMarketAtoms`.
    fn take_market_atoms(&mut self, atoms: U256) -> R<()> {
        let c = &mut self.m.custody;
        c.market_atoms.set(c.market_atoms.get().ck_sub(atoms)?);
        self.check_market()
    }

    /// `CollateralVault.allocate(engine, atoms, reserve)` by `owner`: free atoms into this
    /// market, then the engine callback, then the `Allocation` event.
    pub fn vault_allocate(&mut self, owner: &Addr, atoms: U256, reserve: bool) -> R<()> {
        if atoms == U256::ZERO {
            return Err(RiskError::Unauthorized);
        }
        self.host.vault_debit_free(owner, atoms)?;
        add(&mut self.m.custody.market_atoms, atoms)?;
        if reserve {
            self.on_reserve_allocate(owner, atoms)?;
        } else {
            self.on_allocate(owner, atoms)?;
        }
        let market = self.market_key();
        self.host.emit(Event::Allocation {
            market,
            owner: *owner,
            atoms,
            reserve,
        });
        Ok(())
    }

    /// `release(owner, atoms)` (engine only): market atoms back to the owner's free balance.
    pub fn custody_release(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.take_market_atoms(atoms)?;
        self.host.vault_credit_free(owner, atoms)?;
        let market = self.market_key();
        self.host.emit(Event::Released {
            market,
            owner: *owner,
            atoms,
        });
        Ok(())
    }

    /// `escrow(owner, atoms)` (engine only): market atoms into the owner's claim entitlement.
    pub fn custody_escrow(&mut self, slot: ClaimSlot, atoms: U256) -> R<()> {
        let owner = match slot {
            ClaimSlot::Trader(i) => self.acct(i).owner,
            ClaimSlot::Holder(k) => self.rv.holders[k].owner,
            ClaimSlot::Treasury => self.m.acct.treasury,
        };
        if owner == ZERO_ADDR {
            return Err(RiskError::BadUnits);
        }
        self.take_market_atoms(atoms)?;
        match slot {
            ClaimSlot::Trader(i) => add(&mut self.rows[i].settle.claim_atoms, atoms)?,
            ClaimSlot::Holder(k) => add(&mut self.rv.holders[k].claim_atoms, atoms)?,
            ClaimSlot::Treasury => add(&mut self.m.settle.treasury_claim_atoms, atoms)?,
        }
        let market = self.market_key();
        self.host.emit(Event::Escrowed {
            market,
            owner,
            atoms,
        });
        Ok(())
    }

    /// `claimAtoms(engine, owner)`: every entitlement of `owner` in this market.
    pub fn claim_atoms(&self, owner: &Addr) -> R<U256> {
        let mut total = U256::ZERO;
        if let Some(i) = self.row_of(owner) {
            total = total.ck_add(self.rows[i].settle.claim_atoms.get())?;
        }
        if let Some(k) = self.rv_holder(owner) {
            total = total.ck_add(self.rv.holders[k].claim_atoms.get())?;
        }
        if *owner == self.m.acct.treasury {
            total = total.ck_add(self.m.settle.treasury_claim_atoms.get())?;
        }
        Ok(total)
    }

    /// `CollateralVault.claim(engine, owner)`: anyone may deliver; the recipient is the owner.
    pub fn custody_claim(&mut self, owner: &Addr) -> R<U256> {
        if !on(self.m.acct.claims_enabled) {
            return Err(RiskError::Unauthorized);
        }
        let atoms = self.claim_atoms(owner)?;
        if atoms == U256::ZERO {
            return Err(RiskError::BadUnits);
        }
        if let Some(i) = self.row_of(owner) {
            self.rows[i].settle.claim_atoms = U256s::default();
        }
        if let Some(k) = self.rv_holder(owner) {
            self.rv.holders[k].claim_atoms = U256s::default();
        }
        if *owner == self.m.acct.treasury {
            self.m.settle.treasury_claim_atoms = U256s::default();
        }
        self.host.vault_unrecognize(atoms)?;
        self.on_cash_claim(owner, atoms)?;
        self.host.vault_send(owner, atoms)?;
        let market = self.market_key();
        self.host.emit(Event::Paid {
            market,
            owner: *owner,
            atoms,
        });
        Ok(atoms)
    }

    /// `reclassifyFees(protocolBeneficiary, protocolQ, keeperQ)` (engine only, A-I01).
    pub fn custody_reclassify_fees(
        &mut self,
        beneficiary: &Addr,
        protocol_q: U256,
        keeper_q: U256,
    ) -> R<()> {
        if *beneficiary == ZERO_ADDR {
            return Err(RiskError::BadUnits);
        }
        let c = &mut self.m.custody;
        let debit = c
            .market_debit_q
            .get()
            .ck_add(protocol_q)?
            .ck_add(keeper_q)?;
        c.market_atoms
            .set(c.market_atoms.get().ck_sub(debit.ck_div(Q)?)?);
        c.market_debit_q.set(debit.ck_rem(Q)?);
        self.check_market()?;
        self.host.vault_fee_escrow_add(beneficiary, protocol_q)?;
        add(&mut self.m.custody.keeper_pool_q, keeper_q)?;
        self.host
            .vault_total_fee_escrow_add(protocol_q.ck_add(keeper_q)?)?;
        let market = self.market_key();
        self.host.emit(Event::VaultFeesReclassified {
            market,
            beneficiary: *beneficiary,
            protocol_q,
            keeper_q,
        });
        Ok(())
    }

    /// `assignKeeperFee(keeper, amountQ)` (engine only): exact Q from this market's keeper pool
    /// to the keeper's escrow, then its whole atoms to the keeper's free balance.
    pub fn custody_assign_keeper_fee(&mut self, keeper: &Addr, amount_q: U256) -> R<U256> {
        if *keeper == ZERO_ADDR {
            return Err(RiskError::BadUnits);
        }
        let c = &mut self.m.custody;
        c.keeper_pool_q.set(c.keeper_pool_q.get().ck_sub(amount_q)?);
        self.host.vault_fee_escrow_add(keeper, amount_q)?;
        let market = self.market_key();
        self.host.emit(Event::KeeperFeeAssigned {
            market,
            keeper: *keeper,
            amount_q,
        });
        self.host.vault_pay_fees(keeper)
    }
}
