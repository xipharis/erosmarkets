//! `ResolutionOracle` trust sets, guardian revocations and watchdog heartbeats (CP07 piece 2a).
//! Governance creates and activates trust sets; the guardian only revokes, with immediate effect;
//! any non-revoked watchdog of any trust set may beat.

use crate::state::*;
use anchor_lang::prelude::*;

#[event]
pub struct TrustSetCreated {
    pub set_id: u32,
    pub production: bool,
}

#[event]
pub struct TrustSetActivated {
    pub set_id: u32,
}

/// `what`: 0 workflow id, 1 attestor, 2 member, 3 watchdog.
#[event]
pub struct TrustSetRevoked {
    pub set_id: u32,
    pub what: u8,
    pub detail: [u8; 32],
}

#[event]
pub struct WatchdogHeartbeat {
    pub watchdog: Pubkey,
    pub at: u64,
}

fn bad_set(code: u8) -> Error {
    coded(OracleError::BadTrustSet, "BadTrustSet", code)
}

/// `_trustSetCode`: the first failing `BadTrustSet` code (C.3), or 0. `venue_mint` is the bond
/// currency of the venue the set names (`None` when the venue account is not that venue's
/// configuration).
pub fn trust_set_code(t: &TrustSetInput, usdc: &Pubkey, venue_mint: Option<Pubkey>) -> u8 {
    let none = Pubkey::default();
    if t.forwarder == none || t.forwarder_state == none {
        return 1;
    }
    if t.production && t.workflow_ids[0] == [0; 32] {
        return 2;
    }
    if t.production && t.workflow_owner == [0; 20] {
        return 3;
    }
    if t.runner_attestor == none {
        return 4;
    }
    let c = &t.committee;
    if c.is_empty() || c[0] == none || c.len() > MAX_COMMITTEE {
        return 5;
    }
    // Strictly ascending (by key bytes): unique and non-zero.
    if c.windows(2).any(|w| w[1].to_bytes() <= w[0].to_bytes()) {
        return 5;
    }
    if t.threshold == 0
        || t.threshold > MAX_REVIEWED_SIGNATURES
        || usize::from(t.threshold) > c.len()
    {
        return 6;
    }
    if t.watchdog == none {
        return 7;
    }
    if t.venue == none {
        return 8;
    }
    if venue_mint != Some(*usdc) {
        return 9;
    }
    0
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(t: TrustSetInput)]
pub struct CreateTrustSet<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(mut, seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(
        init,
        payer = governance,
        space = 8 + TrustSet::INIT_SPACE,
        seeds = [TRUST_SET_SEED, &config.trust_set_count.checked_add(1).ok_or(OracleError::BadArgument)?.to_le_bytes()],
        bump,
    )]
    pub trust_set: Account<'info, TrustSet>,
    #[account(
        init_if_needed,
        payer = governance,
        space = 8 + Watchdog::INIT_SPACE,
        seeds = [WATCHDOG_SEED, t.watchdog.as_ref()],
        bump,
    )]
    pub watchdog: Account<'info, Watchdog>,
    /// The named venue's configuration (`["venue"]` of `t.venue`); its bond mint must be the
    /// oracle's (`BadTrustSet(9)`).
    /// CHECK: owner, seeds and discriminator are checked in the handler.
    pub venue_config: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// The bond mint of `venue`'s configuration account, if `info` is it.
fn venue_bond_mint(venue: &Pubkey, info: &AccountInfo<'_>) -> Option<Pubkey> {
    let (want, _) = Pubkey::find_program_address(&[eros_venue::VENUE_SEED], venue);
    if info.key() != want || info.owner != venue || *venue != eros_venue::ID {
        return None;
    }
    let data = info.try_borrow_data().ok()?;
    let v = eros_venue::VenueConfig::try_deserialize(&mut &data[..]).ok()?;
    Some(v.bond_mint)
}

/// `createTrustSet(t)`: id `trustSetCount + 1`, not active until `activate_trust_set`.
pub fn run_create_trust_set(ctx: Context<CreateTrustSet>, t: TrustSetInput) -> Result<()> {
    let usdc = ctx.accounts.config.usdc;
    let mint = venue_bond_mint(&t.venue, &ctx.accounts.venue_config.to_account_info());
    let code = trust_set_code(&t, &usdc, mint);
    if code != 0 {
        return Err(bad_set(code));
    }
    let c = &mut ctx.accounts.config;
    let id = c
        .trust_set_count
        .checked_add(1)
        .ok_or(OracleError::BadArgument)?;
    c.trust_set_count = id;
    let now = u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| OracleError::BadArgument)?;
    let s = &mut ctx.accounts.trust_set;
    s.id = id;
    s.cfg = t.clone();
    s.workflow_id_revoked = [false; 2];
    s.attestor_revoked = false;
    s.watchdog_revoked = false;
    s.created_at = now;
    s.member_revoked = 0;
    s.bump = ctx.bumps.trust_set;
    let w = &mut ctx.accounts.watchdog;
    w.key = t.watchdog;
    w.sets = w.sets.checked_add(1).ok_or(OracleError::BadArgument)?;
    w.bump = ctx.bumps.watchdog;
    emit_cpi!(TrustSetCreated {
        set_id: id,
        production: t.production
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct ActivateTrustSet<'info> {
    pub governance: Signer<'info>,
    #[account(mut, seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(seeds = [TRUST_SET_SEED, &trust_set.id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Account<'info, TrustSet>,
}

/// `activateTrustSet(setId)`: markets halting from now on pin this set.
pub fn run_activate_trust_set(ctx: Context<ActivateTrustSet>) -> Result<()> {
    let id = ctx.accounts.trust_set.id;
    ctx.accounts.config.active_trust_set_id = id;
    emit_cpi!(TrustSetActivated { set_id: id });
    Ok(())
}

/// A guardian revocation of trust set `trust_set`.
#[event_cpi]
#[derive(Accounts)]
pub struct Revoke<'info> {
    pub guardian: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = guardian @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, seeds = [TRUST_SET_SEED, &trust_set.id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Account<'info, TrustSet>,
}

/// `revokeWorkflowId(setId, workflowId)`: every slot holding the id.
pub fn run_revoke_workflow_id(ctx: Context<Revoke>, workflow_id: [u8; 32]) -> Result<()> {
    if workflow_id == [0; 32] {
        return Err(bad_set(2));
    }
    let s = &mut ctx.accounts.trust_set;
    let mut found = false;
    for i in 0..2 {
        if s.cfg.workflow_ids[i] == workflow_id {
            s.workflow_id_revoked[i] = true;
            found = true;
        }
    }
    if !found {
        return Err(bad_set(2));
    }
    let set_id = s.id;
    emit_cpi!(TrustSetRevoked {
        set_id,
        what: 0,
        detail: workflow_id
    });
    Ok(())
}

/// `revokeAttestor(setId)`.
pub fn run_revoke_attestor(ctx: Context<Revoke>) -> Result<()> {
    let s = &mut ctx.accounts.trust_set;
    s.attestor_revoked = true;
    let (set_id, detail) = (s.id, s.cfg.runner_attestor.to_bytes());
    emit_cpi!(TrustSetRevoked {
        set_id,
        what: 1,
        detail
    });
    Ok(())
}

/// `revokeCommitteeMember(setId, member)`.
pub fn run_revoke_committee_member(ctx: Context<Revoke>, member: Pubkey) -> Result<()> {
    let s = &mut ctx.accounts.trust_set;
    let Some(i) = s.cfg.committee.iter().position(|m| *m == member) else {
        return err!(OracleError::NotCommitteeMember);
    };
    s.member_revoked |= 1u16
        .checked_shl(u32::try_from(i).map_err(|_| OracleError::BadArgument)?)
        .ok_or(OracleError::BadArgument)?;
    let set_id = s.id;
    emit_cpi!(TrustSetRevoked {
        set_id,
        what: 2,
        detail: member.to_bytes()
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct RevokeWatchdog<'info> {
    pub guardian: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = guardian @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, seeds = [TRUST_SET_SEED, &trust_set.id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Account<'info, TrustSet>,
    #[account(
        mut,
        seeds = [WATCHDOG_SEED, trust_set.cfg.watchdog.as_ref()],
        bump = watchdog.bump,
    )]
    pub watchdog: Account<'info, Watchdog>,
}

/// `revokeWatchdog(setId)`: once per set, the key's heartbeat authority from this set ends.
pub fn run_revoke_watchdog(ctx: Context<RevokeWatchdog>) -> Result<()> {
    let a = &mut *ctx.accounts;
    if !a.trust_set.watchdog_revoked {
        a.trust_set.watchdog_revoked = true;
        a.watchdog.sets = a
            .watchdog
            .sets
            .checked_sub(1)
            .ok_or(OracleError::BadArgument)?;
    }
    let (set_id, detail) = (a.trust_set.id, a.trust_set.cfg.watchdog.to_bytes());
    emit_cpi!(TrustSetRevoked {
        set_id,
        what: 3,
        detail
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct Heartbeat<'info> {
    pub watchdog_key: Signer<'info>,
    #[account(
        mut,
        seeds = [WATCHDOG_SEED, watchdog_key.key().as_ref()],
        bump = watchdog.bump,
    )]
    pub watchdog: Account<'info, Watchdog>,
}

/// `watchdogHeartbeat()`: any non-revoked watchdog of any trust set.
pub fn run_watchdog_heartbeat(ctx: Context<Heartbeat>) -> Result<()> {
    if ctx.accounts.watchdog.sets == 0 {
        return err!(OracleError::Unauthorized);
    }
    let now = u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| OracleError::BadArgument)?;
    ctx.accounts.watchdog.last_heartbeat = now;
    emit_cpi!(WatchdogHeartbeat {
        watchdog: ctx.accounts.watchdog_key.key(),
        at: now
    });
    Ok(())
}
