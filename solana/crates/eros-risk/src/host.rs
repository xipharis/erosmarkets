//! What the state machine needs from outside: the clock, an event sink and the custody effects
//! the EVM engine performed by calling `CollateralVault`. On-chain the program implements it over
//! the vault accounts in the same instruction (SD-09); tests implement it with a port of the
//! vault ledger. Signature checks also happen outside: the state machine receives verified inputs.

use crate::error::R;
use crate::event::Event;
use crate::pod::Addr;
use eros_math::U256;

pub trait Host {
    /// Raw unix time (the engine applies the SD-02 monotonic guard).
    fn now(&self) -> u64;
    /// Current slot (SD-01: replaces `block.number`).
    fn slot(&self) -> u64;
    fn emit(&mut self, e: Event);
    /// A 32-byte digest of the concatenated parts (keccak256 on EVM; a syscall on-chain). Used
    /// only for identifiers that are compared for equality (profile, listing, book fingerprints).
    fn hash(&self, parts: &[&[u8]]) -> [u8; 32];

    // ---------------------------------------------------------------- CollateralVault (this market)
    /// `collateralVault.release(owner, atoms)`: market atoms back to the owner's free balance.
    fn vault_release(&mut self, owner: &Addr, atoms: U256) -> R<()>;
    /// `collateralVault.escrow(owner, atoms)`: market atoms into the owner's claim entitlement.
    fn vault_escrow(&mut self, owner: &Addr, atoms: U256) -> R<()>;
    /// First half of `collateralVault.claim(engine, owner)`: take the owner's whole entitlement
    /// (`BadUnits` if none). The engine then runs `onCashClaim` and the vault pays it.
    fn vault_take_claim(&mut self, owner: &Addr) -> R<U256>;
    /// Second half of `claim`: transfer `atoms` to the owner (emits `Paid`).
    fn vault_pay_claim(&mut self, owner: &Addr, atoms: U256) -> R<()>;
    /// `collateralVault.reclassifyFees(treasury, protocolQ, keeperQ)` (A-I01).
    fn vault_reclassify_fees(&mut self, treasury: &Addr, protocol_q: U256, keeper_q: U256)
        -> R<()>;
    /// `collateralVault.assignKeeperFee(keeper, amountQ)`; returns the atoms paid.
    fn vault_assign_keeper_fee(&mut self, keeper: &Addr, amount_q: U256) -> R<U256>;

    // ---------------------------------------------------------------- per-keeper ledger
    /// `keeperQ[keeper]` of this market (a per-(market, keeper) account on-chain).
    fn keeper_q(&self, keeper: &Addr) -> U256;
    fn set_keeper_q(&mut self, keeper: &Addr, amount_q: U256);
}
