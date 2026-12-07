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
    /// Plain sha256 of the concatenated parts (no length prefixes): the SD-08 signing digests.
    fn sha256(&self, parts: &[&[u8]]) -> [u8; 32];

    // ---------------------------------------------------------------- CollateralVault (global half)
    // The per-market half (market atoms, debit, keeper pool, claims) is engine storage.
    /// `freeAtoms[owner] += atoms` (the target of `release`).
    fn vault_credit_free(&mut self, owner: &Addr, atoms: U256) -> R<()>;
    /// `freeAtoms[owner] -= atoms` (the source of `allocate`).
    fn vault_debit_free(&mut self, owner: &Addr, atoms: U256) -> R<()>;
    /// `feeEscrowQ[owner] += amountQ`.
    fn vault_fee_escrow_add(&mut self, owner: &Addr, amount_q: U256) -> R<()>;
    /// `totalFeeEscrowQ += amountQ`.
    fn vault_total_fee_escrow_add(&mut self, amount_q: U256) -> R<()>;
    /// `_payFees(owner)`: whole atoms of the fee escrow to the free balance (emits `FeesPaid`).
    fn vault_pay_fees(&mut self, owner: &Addr) -> R<U256>;
    /// `recognizedAtoms -= atoms` (a claim leaves custody).
    fn vault_unrecognize(&mut self, atoms: U256) -> R<()>;
    /// The token transfer of a claim: `atoms` from the vault to the owner.
    fn vault_send(&mut self, owner: &Addr, atoms: U256) -> R<()>;

    // ---------------------------------------------------------------- per-keeper ledger
    /// `keeperQ[keeper]` of this market (a per-(market, keeper) account on-chain).
    fn keeper_q(&self, keeper: &Addr) -> U256;
    fn set_keeper_q(&mut self, keeper: &Addr, amount_q: U256);
}
