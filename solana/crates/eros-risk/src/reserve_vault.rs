//! `ReserveVault` (contracts/src/vaults/ReserveVault.sol): locked, nontransferable reserve
//! shares, never a live NAV. Seeds mint shares only before activation; after settlement each
//! holder redeems its prepared atoms once, 7 days after giving notice.

use crate::engine::Engine;
use crate::error::{RiskError, R};
use crate::host::Host;
use crate::pod::{on, Addr, ZERO_ADDR};
use crate::state::{ReserveHolder, MAX_RESERVE_HOLDERS};
use eros_math::num::Ck;
use eros_math::U256;

/// Notice period before a redemption (`noticeAt + 7 days`).
pub const NOTICE_SECS: u64 = 7 * 86_400;

impl<H: Host> Engine<'_, H> {
    fn rv_count(&self) -> usize {
        usize::try_from(self.rv.holder_count).unwrap_or(usize::MAX)
    }

    /// Row of `owner` among the holders (a holder has nonzero shares by construction).
    pub fn rv_holder(&self, owner: &Addr) -> Option<usize> {
        self.rv.holders[..self.rv_count()]
            .iter()
            .position(|h| h.owner == *owner)
    }

    /// `shares[owner]`.
    pub fn rv_shares(&self, owner: &Addr) -> U256 {
        self.rv_holder(owner)
            .map(|k| self.rv.holders[k].shares.get())
            .unwrap_or(U256::ZERO)
    }

    /// `mintSeed` (engine only).
    pub fn rv_mint_seed(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        if on(self.rv.active) || atoms == U256::ZERO || *owner == ZERO_ADDR {
            return Err(RiskError::Locked);
        }
        let k = match self.rv_holder(owner) {
            Some(k) => k,
            None => {
                let n = self.rv_count();
                if n == MAX_RESERVE_HOLDERS {
                    return Err(RiskError::Locked);
                }
                self.rv.holders[n] = ReserveHolder {
                    owner: *owner,
                    ..ReserveHolder::default()
                };
                self.rv.holder_count = self.rv.holder_count.ck_add(1)?;
                n
            }
        };
        let h = &mut self.rv.holders[k];
        h.shares.set(h.shares.get().ck_add(atoms)?);
        self.rv
            .total_shares
            .set(self.rv.total_shares.get().ck_add(atoms)?);
        Ok(())
    }

    /// `activate` (engine only).
    pub fn rv_activate(&mut self) -> R<()> {
        if on(self.rv.active) {
            return Err(RiskError::Locked);
        }
        self.rv.active = 1;
        Ok(())
    }

    /// `notice()` by a shareholder: lock in the full share count and start the 7-day notice.
    pub fn rv_notice(&mut self, owner: &Addr) -> R<()> {
        let now = self.clock();
        let k = self.rv_holder(owner).ok_or(RiskError::Locked)?;
        let h = &mut self.rv.holders[k];
        if h.shares.get() == U256::ZERO || h.noticed_shares == h.shares {
            return Err(RiskError::Locked);
        }
        h.noticed_shares = h.shares;
        h.notice_at = now;
        Ok(())
    }

    /// `prepare` (engine only). Every holder is in the list, so a missing row cannot occur.
    pub fn rv_prepare(&mut self, k: usize, atoms: U256) -> R<()> {
        if on(self.rv.prepared) {
            return Err(RiskError::Locked);
        }
        self.rv.holders[k].prepared_atoms.set(atoms);
        Ok(())
    }

    /// `finish` (engine only).
    pub fn rv_finish(&mut self) -> R<()> {
        if on(self.rv.prepared) {
            return Err(RiskError::Locked);
        }
        self.rv.prepared = 1;
        Ok(())
    }

    /// `consume` (engine only): the holder's prepared atoms, once, after the notice period. The
    /// deadline is computed in 256 bits on EVM, so it saturates here instead of overflowing.
    pub fn rv_consume(&mut self, owner: &Addr) -> R<U256> {
        let now = self.clock();
        let prepared = on(self.rv.prepared);
        let k = self.rv_holder(owner).ok_or(RiskError::Locked)?;
        let h = &mut self.rv.holders[k];
        if !prepared
            || on(h.redeemed)
            || h.noticed_shares != h.shares
            || h.shares.get() == U256::ZERO
            || now < h.notice_at.saturating_add(NOTICE_SECS)
        {
            return Err(RiskError::Locked);
        }
        h.redeemed = 1;
        Ok(h.prepared_atoms.get())
    }

    /// `maxRedeem(owner)` (view).
    pub fn rv_max_redeem(&self, owner: &Addr) -> U256 {
        let Some(k) = self.rv_holder(owner) else {
            return U256::ZERO;
        };
        let h = &self.rv.holders[k];
        let due = h.notice_at.saturating_add(NOTICE_SECS);
        if !on(self.rv.prepared)
            || on(h.redeemed)
            || h.noticed_shares != h.shares
            || h.notice_at == 0
            || self.clock() < due
        {
            return U256::ZERO;
        }
        h.shares.get()
    }
}
