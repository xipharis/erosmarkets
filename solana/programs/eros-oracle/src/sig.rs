//! SD-08 signatures (CP07 piece 3): `PanelResult` and `ReviewedProposal` are signed with ed25519
//! over `sha256(domain || borsh(payload))`, `domain = sha256("eros:" || purpose || program_id ||
//! cluster_tag || version)`. The signatures are checked by reading the Ed25519 precompile
//! instruction just before this one: every entry must sit in that instruction's own data and sign
//! exactly this 32-byte message.

use crate::state::*;
use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

pub const PANEL_PURPOSE: &[u8] = b"panel";
pub const REVIEWED_PURPOSE: &[u8] = b"reviewed";
pub const SIG_VERSION: u32 = 1;

/// `PanelResult` (EVM field order).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct PanelResult {
    pub market_id: [u8; 32],
    /// `Phase`: 1 EARLY, 2 POST_T.
    pub phase: u8,
    pub attempt: u8,
    /// `PanelLabel` per model: 0 ABSTAIN, 1 YES, 2 NO, 3 INVALID, 4 NOT_YET.
    pub labels: [u8; 3],
    pub calibrated_bps: [u16; 3],
    pub evidence_hash: [u8; 32],
    pub evidence_uri_hash: [u8; 32],
    pub gate_hash: [u8; 32],
    pub flags: u8,
    pub trust_set_id: u32,
    pub deadline: u64,
}

/// `ReviewedProposal` (EVM field order).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct ReviewedProposal {
    pub market_id: [u8; 32],
    pub outcome: u8,
    pub evidence_hash: [u8; 32],
    pub evidence_uri_hash: [u8; 32],
    pub note_hash: [u8; 32],
    pub attempt: u8,
    pub rejected_mask: u8,
    pub early: bool,
    pub trust_set_id: u32,
    pub deadline: u64,
}

/// The signed message of `payload` for `purpose` on this cluster.
pub fn message<T: AnchorSerialize>(
    purpose: &[u8],
    cluster_tag: &[u8; 32],
    payload: &T,
) -> Result<[u8; 32]> {
    let sha = |parts: &[&[u8]]| solana_sha256_hasher::hashv(parts).to_bytes();
    let domain = sha(&[
        b"eros:",
        purpose,
        crate::ID.as_ref(),
        cluster_tag,
        &SIG_VERSION.to_le_bytes(),
    ]);
    let mut body = Vec::new();
    payload
        .serialize(&mut body)
        .map_err(|_| OracleError::BadArgument)?;
    Ok(sha(&[&domain, &body]))
}

/// The keys whose signatures over `msg` the Ed25519 instruction before this one carries.
pub fn signers(ix_sysvar: &AccountInfo, msg: &[u8; 32]) -> Result<Vec<Pubkey>> {
    let bad = || error!(OracleError::BadSignature);
    let cur = load_current_index_checked(ix_sysvar)?;
    let prev = cur.checked_sub(1).ok_or_else(bad)?;
    let ix = load_instruction_at_checked(usize::from(prev), ix_sysvar)?;
    if ix.program_id != solana_sdk_ids::ed25519_program::ID {
        return Err(bad());
    }
    let d = &ix.data;
    let n = usize::from(*d.first().ok_or_else(bad)?);
    let get = |off: usize, len: usize| d.get(off..off.checked_add(len)?);
    let u16_at = |off: usize| get(off, 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let this = usize::from(u16::MAX);
    let mut keys = Vec::with_capacity(n);
    for k in 0..n {
        // Offsets record k: 7 little-endian u16 after the 2-byte header.
        let base = k
            .checked_mul(14)
            .and_then(|o| o.checked_add(2))
            .ok_or_else(bad)?;
        let f = |i: usize| u16_at(base.saturating_add(i.saturating_mul(2))).ok_or_else(bad);
        let (sig, sig_ix, pk, pk_ix, m, m_len, m_ix) =
            (f(0)?, f(1)?, f(2)?, f(3)?, f(4)?, f(5)?, f(6)?);
        if sig_ix != this || pk_ix != this || m_ix != this || m_len != 32 {
            return Err(bad());
        }
        get(sig, 64).ok_or_else(bad)?;
        if get(m, 32).ok_or_else(bad)? != msg {
            return Err(bad());
        }
        keys.push(Pubkey::try_from(get(pk, 32).ok_or_else(bad)?).map_err(|_| bad())?);
    }
    Ok(keys)
}

/// `SigLib.verifyCommittee`: threshold signatures in strictly ascending signer order, each
/// from a non-revoked member. Preserve the EVM's error precedence.
pub fn check_committee(s: &TrustSet, signed: &[Pubkey]) -> Result<()> {
    if signed.len() < usize::from(s.cfg.threshold) {
        return err!(OracleError::NotEnoughSignatures);
    }
    let mut previous = Pubkey::default();
    for key in signed {
        if key <= &previous {
            return err!(OracleError::SignersNotSorted);
        }
        previous = *key;
        let Some(i) = s.cfg.committee.iter().position(|m| m == key) else {
            msg!("NotCommitteeMember({})", key);
            return err!(OracleError::NotCommitteeMember);
        };
        let bit = 1u16
            .checked_shl(u32::try_from(i).map_err(|_| OracleError::BadArgument)?)
            .ok_or(OracleError::BadArgument)?;
        if s.member_revoked & bit != 0 {
            msg!("NotCommitteeMember({})", key);
            return err!(OracleError::NotCommitteeMember);
        }
    }
    Ok(())
}
