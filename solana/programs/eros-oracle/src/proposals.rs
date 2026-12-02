//! `ResolutionOracle` panel results and proposals (CP07 piece 2c with piece 3's signatures). The
//! runner attestor's `PanelResult` routes an EarlyCheck market (EARLY, the active set) or an
//! L2Pending one (POST_T, the pinned set); a proposal is recorded as Proposed with no live
//! assertion yet (`assert_proposal` posts it).

use crate::lifecycle::*;
use crate::listing::*;
use crate::sig::*;
use crate::state::*;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::set_return_data;

pub const S_PROPOSED: u8 = 7;
/// `Path`.
pub const PATH_L2_AUTO: u8 = 2;
/// `PanelLabel`.
const YES: u8 = 1;
const NO: u8 = 2;
const INVALID: u8 = 3;
const NOT_YET: u8 = 4;
const MAX_EVIDENCE_URI_BYTES: usize = 256;

#[event]
pub struct PanelResultAccepted {
    pub market_id: [u8; 32],
    pub phase: u8,
    pub labels: [u8; 3],
    pub calibrated_bps: [u16; 3],
    pub evidence_hash: [u8; 32],
    pub evidence_uri: Vec<u8>,
    pub routed_to: u8,
}

#[event]
pub struct PanelNotYet {
    pub market_id: [u8; 32],
    pub attempt: u8,
}

#[event]
pub struct ProposalRecorded {
    pub market_id: [u8; 32],
    pub outcome: u8,
    pub path: u8,
    pub evidence_hash: [u8; 32],
    pub evidence_uri: Vec<u8>,
    pub attempt: u8,
}

fn bad_payload(code: u8) -> Error {
    coded(OracleError::BadPayload, "BadPayload", code)
}

fn wrong_state(s: u8) -> Error {
    msg!("WrongState({})", s);
    error!(OracleError::WrongState)
}

/// `_checkURI`: 1..=256 bytes whose keccak256 is `uri_hash`, else `BadPayload(5)`.
pub fn check_uri(uri: &[u8], uri_hash: &[u8; 32]) -> Result<()> {
    if uri.is_empty() || uri.len() > MAX_EVIDENCE_URI_BYTES || crate::keccak(&[uri]) != *uri_hash {
        return Err(bad_payload(5));
    }
    Ok(())
}

/// A panel result for a market, with the set it must be signed under and the registry state the
/// auto gate reads.
#[event_cpi]
#[derive(Accounts)]
pub struct Panel<'info> {
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    /// The active set (EarlyCheck) or the pinned one (L2Pending); checked in the handler.
    #[account(seeds = [TRUST_SET_SEED, &trust_set.id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Box<Account<'info, TrustSet>>,
    /// The market's category (`["category", ai.category_id]`); read by the auto gate.
    /// CHECK: seeds and owner are checked when read; a missing category does not pass the gate.
    pub category: UncheckedAccount<'info>,
    /// `_globals(r)`: the version pinned at the halt, the current one before it (checked in the
    /// handler).
    pub globals: Box<Account<'info, GlobalsAccount>>,
    /// CHECK: the instructions sysvar (address-checked).
    #[account(address = solana_sdk_ids::sysvar::instructions::ID @ OracleError::BadArgument)]
    pub instructions: UncheckedAccount<'info>,
}

impl Panel<'_> {
    /// `_checkPanel`: BadPayload 7 market, `SignatureExpired`, 2 attempt, 4 trust set, 5 URI,
    /// 1 phase, 3 gate hash; `BadSignature` unless the set's unrevoked attestor signed it.
    fn check(&self, p: &PanelResult, uri: &[u8], phase: u8, set_id: u32, now: u64) -> Result<()> {
        let r = &self.resolution;
        if p.market_id != r.market_id {
            return Err(bad_payload(7));
        }
        if now > p.deadline {
            return err!(OracleError::SignatureExpired);
        }
        if p.attempt != r.attempts {
            return Err(bad_payload(2));
        }
        if p.trust_set_id != set_id || self.trust_set.id != set_id {
            return Err(bad_payload(4));
        }
        check_uri(uri, &p.evidence_uri_hash)?;
        if p.phase != phase {
            return Err(bad_payload(1));
        }
        if p.gate_hash != self.core.gate_hash {
            return Err(bad_payload(3));
        }
        let v = if r.globals_version != 0 {
            r.globals_version
        } else {
            self.config.globals_version
        };
        let (want, _) = Pubkey::find_program_address(&[GLOBALS_SEED, &v.to_le_bytes()], &crate::ID);
        if self.globals.key() != want {
            return err!(OracleError::BadArgument);
        }
        let s = &self.trust_set;
        let msg = message(PANEL_PURPOSE, &self.config.cluster_tag, p)?;
        let keys = signers(&self.instructions.to_account_info(), &msg)?;
        if s.attestor_revoked || keys != [s.cfg.runner_attestor] {
            return err!(OracleError::BadSignature);
        }
        Ok(())
    }

    /// `_autoGate` on the pinned globals: 0 passes, else the `GateClosed` code (1 not 3/3 YES or
    /// NO, 2 a confidence below the floor, 3 category, 4 OI above the review limit, 5 flags,
    /// 6 no evidence hash).
    fn auto_gate(&self, p: &PanelResult) -> u8 {
        if !unanimous(&p.labels, true) {
            return 1;
        }
        if !confident(&p.calibrated_bps, self.core.ai.high_conf_bps) {
            return 2;
        }
        let g = &self.globals.globals;
        let cat = read_category(&self.category, &self.core.ai.category_id);
        let ok = cat.is_some_and(|c| {
            c.validated
                && c.gate_hash == p.gate_hash
                && c.validated_at <= self.resolution.halted_at
                && c.u95_bps <= g.delta_pmax_bps
                && c.sample_n >= g.n_min
        });
        if !ok {
            return 3;
        }
        let oi_atoms = u128::from(self.resolution.oi_halt_lots).saturating_mul(1000);
        if oi_atoms > g.review_limit_atoms {
            return 4;
        }
        if p.flags != 0 {
            return 5;
        }
        if p.evidence_hash == [0; 32] {
            return 6;
        }
        0
    }
}

fn read_category(info: &AccountInfo<'_>, id: &[u8; 32]) -> Option<Category> {
    let (want, _) = Pubkey::find_program_address(&[CATEGORY_SEED, id], &crate::ID);
    if info.key() != want || info.owner != &crate::ID {
        return None;
    }
    let d = info.try_borrow_data().ok()?;
    Category::try_deserialize(&mut &d[..]).ok()
}

/// Three identical labels: YES or NO when `binary`, else also INVALID.
fn unanimous(l: &[u8; 3], binary: bool) -> bool {
    l[0] == l[1] && l[0] == l[2] && (l[0] == YES || l[0] == NO || (!binary && l[0] == INVALID))
}

fn confident(bps: &[u16; 3], floor: u16) -> bool {
    bps.iter().all(|b| *b >= floor)
}

/// `_record`: Proposed with no live assertion.
pub fn record_proposal(
    r: &mut Resolution,
    outcome: u8,
    path: u8,
    evidence_hash: [u8; 32],
    uri: &[u8],
) -> (StateChanged, ProposalRecorded) {
    let from = r.state;
    r.proposed = outcome;
    r.path = path;
    r.evidence_hash = evidence_hash;
    r.evidence_uri = uri.to_vec();
    r.state = S_PROPOSED;
    (
        StateChanged {
            market_id: r.market_id,
            from,
            to: S_PROPOSED,
        },
        ProposalRecorded {
            market_id: r.market_id,
            outcome,
            path,
            evidence_hash,
            evidence_uri: uri.to_vec(),
            attempt: r.attempts,
        },
    )
}

/// `submitPanelResult(id, p, evidenceURI, sig)`; returns the state it routed to.
pub fn run_submit_panel_result(ctx: Context<Panel>, p: PanelResult, uri: Vec<u8>) -> Result<()> {
    let t = now()?;
    let st = ctx.accounts.resolution.state;
    if st == S_EARLY_CHECK {
        // A delayed keeper must not renew an expired check or enter early review after T.
        let c = &ctx.accounts.core;
        let ttl_end = ctx
            .accounts
            .resolution
            .early_started_at
            .saturating_add(u64::from(c.early_ttl_secs));
        if t >= c.tau || t >= ttl_end {
            return Err(wrong_state(st));
        }
        ctx.accounts
            .check(&p, &uri, 1, ctx.accounts.config.active_trust_set_id, t)?;
        let to = if p.flags != 0
            || (unanimous(&p.labels, false) && confident(&p.calibrated_bps, c.ai.high_conf_bps))
        {
            ctx.accounts.resolution.early_started_at = t;
            S_EARLY_REVIEW
        } else {
            ctx.accounts.resolution.early_started_at = 0;
            S_NONE
        };
        let r = &mut ctx.accounts.resolution;
        r.state = to;
        let id = r.market_id;
        emit_cpi!(StateChanged {
            market_id: id,
            from: st,
            to
        });
        if to == S_NONE {
            emit_cpi!(EarlyCheckCleared {
                market_id: id,
                reason: 0
            });
        }
    } else if st == S_L2_PENDING {
        let set_id = ctx.accounts.resolution.trust_set_id;
        ctx.accounts.check(&p, &uri, 2, set_id, t)?;
        let not_yet = p.labels.iter().filter(|l| **l == NOT_YET).count();
        if not_yet >= 2 {
            emit_cpi!(PanelNotYet {
                market_id: p.market_id,
                attempt: p.attempt
            });
        } else if ctx.accounts.auto_gate(&p) == 0 {
            let (a, b) = record_proposal(
                &mut ctx.accounts.resolution,
                p.labels[0],
                PATH_L2_AUTO,
                p.evidence_hash,
                &uri,
            );
            emit_cpi!(a);
            emit_cpi!(b);
        } else {
            let r = &mut ctx.accounts.resolution;
            r.state = S_REVIEW;
            emit_cpi!(StateChanged {
                market_id: r.market_id,
                from: st,
                to: S_REVIEW
            });
        }
    } else {
        return Err(wrong_state(st));
    }
    let routed_to = ctx.accounts.resolution.state;
    emit_cpi!(PanelResultAccepted {
        market_id: p.market_id,
        phase: p.phase,
        labels: p.labels,
        calibrated_bps: p.calibrated_bps,
        evidence_hash: p.evidence_hash,
        evidence_uri: uri,
        routed_to,
    });
    set_return_data(&[routed_to]);
    Ok(())
}

/// `submitPanelProposal(id, p, evidenceURI, sig)`: L2Pending only; records the L2_AUTO proposal,
/// or refuses `GateClosed(code)`.
pub fn run_submit_panel_proposal(ctx: Context<Panel>, p: PanelResult, uri: Vec<u8>) -> Result<()> {
    let st = ctx.accounts.resolution.state;
    if st != S_L2_PENDING {
        return Err(wrong_state(st));
    }
    let set_id = ctx.accounts.resolution.trust_set_id;
    ctx.accounts.check(&p, &uri, 2, set_id, now()?)?;
    let code = ctx.accounts.auto_gate(&p);
    if code != 0 {
        return Err(coded(OracleError::GateClosed, "GateClosed", code));
    }
    emit_cpi!(PanelResultAccepted {
        market_id: p.market_id,
        phase: p.phase,
        labels: p.labels,
        calibrated_bps: p.calibrated_bps,
        evidence_hash: p.evidence_hash,
        evidence_uri: uri.clone(),
        routed_to: S_PROPOSED,
    });
    let (a, b) = record_proposal(
        &mut ctx.accounts.resolution,
        p.labels[0],
        PATH_L2_AUTO,
        p.evidence_hash,
        &uri,
    );
    emit_cpi!(a);
    emit_cpi!(b);
    Ok(())
}

pub const PATH_REVIEWED: u8 = 3;

/// A committee proposal: the market, the trust set it is signed under, its group, and the engine
/// (an early proposal halts the market).
#[event_cpi]
#[derive(Accounts)]
pub struct Reviewed<'info> {
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    /// The active set (EarlyReview) or the pinned one; checked in the handler.
    #[account(seeds = [TRUST_SET_SEED, &trust_set.id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Box<Account<'info, TrustSet>>,
    /// `["group", group_id]` of an exclusive group (its Final YES refuses a YES); else any account.
    /// CHECK: seeds and owner are checked when read.
    pub group: UncheckedAccount<'info>,
    /// CHECK: the instructions sysvar (address-checked).
    #[account(address = solana_sdk_ids::sysvar::instructions::ID @ OracleError::BadArgument)]
    pub instructions: UncheckedAccount<'info>,
    /// CHECK: the engine's resolution authority, a PDA of this program (early halt).
    #[account(seeds = [RESOLUTION_SIGNER_SEED], bump)]
    pub resolution_signer: UncheckedAccount<'info>,
    pub engine: EngineMarket<'info>,
}

/// The market's exclusive group state, when it has one.
pub fn exclusive_group(core: &MarketCore, info: &AccountInfo<'_>) -> Result<Option<Group>> {
    if !core.group_exclusive || core.group_id == [0; 32] {
        return Ok(None);
    }
    let (want, _) = Pubkey::find_program_address(&[GROUP_SEED, &core.group_id], &crate::ID);
    if info.key() != want || info.owner != &crate::ID {
        return err!(OracleError::BadArgument);
    }
    let d = info.try_borrow_data()?;
    Ok(Some(Group::try_deserialize(&mut &d[..])?))
}

/// `_checkOutcome`: YES, NO or INVALID, and not one the venue already rejected (ORC-6).
pub fn check_outcome(r: &Resolution, o: u8) -> Result<()> {
    let bit = 1u8.checked_shl(u32::from(o)).unwrap_or(0);
    if o == 0 || o > INVALID || r.rejected_mask & bit != 0 {
        return err!(OracleError::OutcomeNotAllowed);
    }
    Ok(())
}

/// `submitReviewedProposal(id, p, evidenceURI, sigs)`: from Review or Open under the pinned set;
/// from EarlyReview (before T, within the early TTL) under the active set, halting the engine.
pub fn run_submit_reviewed_proposal(
    ctx: Context<Reviewed>,
    p: ReviewedProposal,
    uri: Vec<u8>,
) -> Result<()> {
    let t = now()?;
    let a = &ctx.accounts;
    let r = &a.resolution;
    let st = r.state;
    let early = st == S_EARLY_REVIEW;
    if !early && st != S_REVIEW && st != S_OPEN {
        return Err(wrong_state(st));
    }
    let ttl_end = r
        .early_started_at
        .saturating_add(u64::from(a.core.early_ttl_secs));
    if early && (t >= a.core.tau || t >= ttl_end) {
        return Err(wrong_state(st));
    }
    let set_id = if early {
        a.config.active_trust_set_id
    } else {
        r.trust_set_id
    };
    // `_checkReviewedPayload`: BadPayload 7, SignatureExpired, 2, 6, 1, 4, 5; OutcomeNotAllowed;
    // GroupYesTaken.
    if p.market_id != r.market_id {
        return Err(bad_payload(7));
    }
    if t > p.deadline {
        return err!(OracleError::SignatureExpired);
    }
    if p.attempt != r.attempts {
        return Err(bad_payload(2));
    }
    if p.rejected_mask != r.rejected_mask {
        return Err(bad_payload(6));
    }
    if p.early != early {
        return Err(bad_payload(1));
    }
    if p.trust_set_id != set_id || a.trust_set.id != set_id {
        return Err(bad_payload(4));
    }
    check_uri(&uri, &p.evidence_uri_hash)?;
    check_outcome(r, p.outcome)?;
    if p.outcome == YES {
        if let Some(g) = exclusive_group(&a.core, &a.group)? {
            if g.final_yes != [0; 32] {
                return err!(OracleError::GroupYesTaken);
            }
        }
    }
    let msg = message(REVIEWED_PURPOSE, &a.config.cluster_tag, &p)?;
    check_committee(
        &a.trust_set,
        &signers(&a.instructions.to_account_info(), &msg)?,
    )?;
    a.engine.check(&a.core)?;
    if early {
        let a = &mut *ctx.accounts;
        let h = record_halt(
            &a.config,
            &a.core,
            &mut a.resolution,
            &a.engine,
            &a.resolution_signer.to_account_info(),
            ctx.bumps.resolution_signer,
        )?;
        emit_cpi!(h);
    }
    let (x, y) = record_proposal(
        &mut ctx.accounts.resolution,
        p.outcome,
        PATH_REVIEWED,
        p.evidence_hash,
        &uri,
    );
    emit_cpi!(x);
    emit_cpi!(y);
    Ok(())
}
