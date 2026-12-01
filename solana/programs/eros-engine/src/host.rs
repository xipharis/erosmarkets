//! The program's `eros_risk::Host`: the clock, the event buffer and the global half of the
//! `CollateralVault` over the vault accounts this instruction supplied. An owner whose vault
//! account was not supplied is never created implicitly: the effect fails and the instruction
//! reverts with `MissingVaultAccount` (deny by default). Token transfers the engine asks for are
//! recorded and executed by the instruction only after the state update succeeded.

use crate::views::EventBuf;
use anchor_lang::prelude::*;
use eros_math::U256;
use eros_risk::collateral::{self, UserFundsS, VaultS};
use eros_risk::pod::{Addr, U256s};
use eros_risk::{Event, Host, RiskError, R};

pub struct ProgramHost<'a, 'info> {
    now: u64,
    slot: u64,
    pub events: EventBuf,
    vault: Option<&'a mut VaultS>,
    users: Vec<&'a mut UserFundsS>,
    keepers: Vec<(Addr, &'a mut U256s)>,
    /// Claim payouts to transfer after the engine returns: (owner, atoms).
    pub sends: Vec<(Addr, U256)>,
    /// Where full event batches go mid-instruction: (event authority, emitting market).
    emitter: Option<(&'a AccountInfo<'info>, Pubkey)>,
    cpi: Vec<u8>,
    /// A mid-instruction event CPI failed.
    pub emit_failed: bool,
    /// An effect touched an owner or keeper whose account was not supplied.
    pub missing: core::cell::Cell<bool>,
}

impl<'a, 'info> ProgramHost<'a, 'info> {
    pub fn new() -> Result<Self> {
        let c = Clock::get()?;
        Ok(Self {
            now: u64::try_from(c.unix_timestamp).unwrap_or(0),
            slot: c.slot,
            events: EventBuf::new(),
            vault: None,
            users: Vec::new(),
            keepers: Vec::new(),
            sends: Vec::new(),
            emitter: None,
            cpi: Vec::new(),
            emit_failed: false,
            missing: core::cell::Cell::new(false),
        })
    }

    /// Emit full event batches as they fill (bounded heap however many events an instruction
    /// produces); the instruction emits the rest at the end.
    pub fn with_emitter(mut self, event_authority: &'a AccountInfo<'info>, market: Pubkey) -> Self {
        self.emitter = Some((event_authority, market));
        self.cpi = Vec::with_capacity(crate::views::cpi_capacity());
        self
    }

    pub fn with_vault(mut self, v: &'a mut VaultS) -> Self {
        self.vault = Some(v);
        self
    }

    pub fn with_user(mut self, u: &'a mut UserFundsS) -> Self {
        self.users.push(u);
        self
    }

    pub fn with_keeper(mut self, keeper: Addr, q: &'a mut U256s) -> Self {
        self.keepers.push((keeper, q));
        self
    }

    fn user(&mut self, owner: &Addr) -> R<&mut UserFundsS> {
        match self.users.iter_mut().find(|u| u.owner == *owner) {
            Some(u) => Ok(&mut **u),
            None => {
                self.missing.set(true);
                Err(RiskError::TransferFailed)
            }
        }
    }

    fn vault(&mut self) -> R<&mut VaultS> {
        match self.vault.as_deref_mut() {
            Some(v) => Ok(v),
            None => {
                self.missing.set(true);
                Err(RiskError::TransferFailed)
            }
        }
    }
}

/// sha256 over each part prefixed by its length (u64 little-endian): the identifier digest the
/// off-chain tools compute too.
pub fn digest(parts: &[&[u8]]) -> [u8; 32] {
    // On the stack: hashing happens on hot paths and the bump heap never frees.
    const MAX_PARTS: usize = 16;
    // A hard error, never a silently shorter digest (the engine passes at most 9 parts).
    assert!(parts.len() <= MAX_PARTS, "digest: more than 16 parts");
    let n = parts.len();
    let mut lens = [[0u8; 8]; MAX_PARTS];
    for (l, p) in lens.iter_mut().zip(&parts[..n]) {
        *l = u64::try_from(p.len()).unwrap_or(u64::MAX).to_le_bytes();
    }
    let mut v: [&[u8]; 2 * MAX_PARTS] = [&[]; 2 * MAX_PARTS];
    for ((pair, l), p) in v.chunks_exact_mut(2).zip(&lens).zip(&parts[..n]) {
        pair[0] = l;
        pair[1] = p;
    }
    solana_sha256_hasher::hashv(&v[..n.saturating_mul(2)]).to_bytes()
}

/// Plain sha256 of the concatenated parts (the SD-08 signing digests).
pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    solana_sha256_hasher::hashv(parts).to_bytes()
}

/// SD-08 observation domain of this program under `cluster_tag`.
pub fn observation_domain(cluster_tag: &[u8; 32]) -> [u8; 32] {
    eros_risk::pricing::observation_domain(&sha256, &crate::ID.to_bytes(), cluster_tag)
}

impl Host for ProgramHost<'_, '_> {
    fn now(&self) -> u64 {
        self.now
    }

    fn slot(&self) -> u64 {
        self.slot
    }

    fn emit(&mut self, e: Event) {
        self.events.push(&e);
        if let Some((auth, market)) = self.emitter {
            if self
                .events
                .flush_complete(auth, market, &mut self.cpi)
                .is_err()
            {
                self.emit_failed = true;
            }
        }
    }

    fn hash(&self, parts: &[&[u8]]) -> [u8; 32] {
        digest(parts)
    }

    fn sha256(&self, parts: &[&[u8]]) -> [u8; 32] {
        sha256(parts)
    }

    fn vault_credit_free(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        collateral::credit_free(self.user(owner)?, atoms)
    }

    fn vault_debit_free(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        collateral::debit_free(self.user(owner)?, atoms)
    }

    fn vault_fee_escrow_add(&mut self, owner: &Addr, amount_q: U256) -> R<()> {
        collateral::fee_escrow_add(self.user(owner)?, amount_q)
    }

    fn vault_total_fee_escrow_add(&mut self, amount_q: U256) -> R<()> {
        collateral::total_fee_escrow_add(self.vault()?, amount_q)
    }

    fn vault_pay_fees(&mut self, owner: &Addr) -> R<U256> {
        if self.vault.is_none() || !self.users.iter().any(|u| u.owner == *owner) {
            self.missing.set(true);
            return Err(RiskError::TransferFailed);
        }
        let Self {
            vault,
            users,
            events,
            ..
        } = self;
        let v = vault.as_deref_mut().ok_or(RiskError::TransferFailed)?;
        let u = users
            .iter_mut()
            .find(|u| u.owner == *owner)
            .ok_or(RiskError::TransferFailed)?;
        collateral::pay_fees(v, u, &mut |e| events.push(&e))
    }

    fn vault_unrecognize(&mut self, atoms: U256) -> R<()> {
        collateral::unrecognize(self.vault()?, atoms)
    }

    fn vault_send(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.sends.push((*owner, atoms));
        Ok(())
    }

    fn keeper_q(&self, keeper: &Addr) -> U256 {
        self.keepers
            .iter()
            .find(|(k, _)| k == keeper)
            .map(|(_, q)| q.get())
            .unwrap_or_else(|| {
                self.missing.set(true);
                U256::ZERO
            })
    }

    fn set_keeper_q(&mut self, keeper: &Addr, amount_q: U256) {
        match self.keepers.iter_mut().find(|(k, _)| k == keeper) {
            Some((_, q)) => q.set(amount_q),
            None => self.missing.set(true),
        }
    }
}
