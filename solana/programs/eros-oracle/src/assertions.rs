//! `ResolutionOracle` assertions and outcomes (CP07 piece 2c): a recorded team proposal is
//! posted on the pinned venue with a treasury bond (`assert_proposal`), the venue's state is
//! pulled (`sync_assertion`, `finalize_market`), and `void_market` ends any halted market at its
//! void deadline. `Final` settles the engine by CPI in the same transaction, books the bond in
//! the treasury and releases the listing commitment.

use crate::lifecycle::*;
use crate::listing::*;
use crate::proposals::*;
use crate::state::*;
use crate::treasury::*;
use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::{get_return_data, set_return_data};
use eros_oracle_core::{bond, claim, host};

pub const S_DISPUTED: u8 = 8;
pub const S_VOIDED: u8 = 9;
pub const S_FINAL: u8 = 10;
pub const PATH_L1: u8 = 1;
pub const PATH_PERMISSIONLESS: u8 = 4;
/// `FinalReason`.
pub const ASSERTED_TRUE: u8 = 1;
pub const REJECTED_YES_AND_NO: u8 = 2;
pub const VOID_DEADLINE: u8 = 3;
const A_MAX: u8 = 3;
const MASK_YES_AND_NO: u8 = 2 | 4;

#[event]
pub struct Asserted {
    pub market_id: [u8; 32],
    pub assertion_id: [u8; 32],
    pub outcome: u8,
    pub path: u8,
    pub bond: u64,
    pub liveness: u64,
    pub expires_at: u64,
    pub asserter: Pubkey,
}

#[event]
pub struct AssertionFunded {
    pub market_id: [u8; 32],
    pub attempt: u8,
    pub bond: u64,
}

#[event]
pub struct BondBooked {
    pub market_id: [u8; 32],
    pub attempt: u8,
    pub amount: u64,
    /// 0 returned (credited to ASSERTION), 1 lost, 2 stuck.
    pub how: u8,
}

#[event]
pub struct ListingReleased {
    pub market_id: [u8; 32],
    pub amount: u64,
}

#[event]
pub struct GroupLock {
    pub group_id: [u8; 32],
    pub market_id: [u8; 32],
    pub locked: bool,
}

#[event]
pub struct GroupConflict {
    pub group_id: [u8; 32],
    pub market_id: [u8; 32],
}

#[event]
pub struct Disputed {
    pub market_id: [u8; 32],
    pub assertion_id: [u8; 32],
}

#[event]
pub struct AssertionRejected {
    pub market_id: [u8; 32],
    pub assertion_id: [u8; 32],
    pub outcome: u8,
    pub rejected_mask: u8,
    pub retry_opens_at: u64,
}

#[event]
pub struct Voided {
    pub market_id: [u8; 32],
    pub reason: u8,
}

#[event]
pub struct Finalized {
    pub market_id: [u8; 32],
    pub outcome: u8,
    pub reason: u8,
}

/// The pinned venue's accounts (eros-venue).
#[derive(Accounts)]
pub struct VenueAccounts<'info> {
    #[account(mut, seeds = [eros_venue::VENUE_SEED], bump = config.bump, seeds::program = eros_venue::ID)]
    pub config: Box<Account<'info, eros_venue::VenueConfig>>,
    /// CHECK: the venue's escrow; the venue checks it.
    #[account(mut)]
    pub escrow: UncheckedAccount<'info>,
    /// CHECK: the venue's `Assertion` account (created by `assert_outcome`, read afterwards).
    #[account(mut)]
    pub assertion: UncheckedAccount<'info>,
    /// CHECK: the venue's event authority; the venue checks it.
    pub event_authority: UncheckedAccount<'info>,
    /// CHECK: the eros-venue program (address-checked).
    #[account(address = eros_venue::ID @ OracleError::BadArgument)]
    pub program: UncheckedAccount<'info>,
}

impl VenueAccounts<'_> {
    /// `statusOf`: the live assertion, which must be this one.
    fn status(&self, id: &[u8; 32]) -> Result<eros_venue::Assertion> {
        let d = self.assertion.try_borrow_data()?;
        let a = eros_venue::Assertion::try_deserialize(&mut &d[..])?;
        if self.assertion.owner != &eros_venue::ID || a.id != *id {
            return err!(OracleError::BadArgument);
        }
        Ok(a)
    }
}

/// `assert_proposal`: the records, the liveness inputs, the claim text, the treasury and the
/// venue.
#[event_cpi]
#[derive(Accounts)]
pub struct AssertStep<'info> {
    /// Pays the venue's assertion account; on the permissionless path also the proposer, who
    /// funds the bond.
    #[account(mut)]
    pub keeper: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    #[account(seeds = [TRUST_SET_SEED, &resolution.trust_set_id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Box<Account<'info, TrustSet>>,
    #[account(seeds = [WATCHDOG_SEED, trust_set.cfg.watchdog.as_ref()], bump = watchdog.bump)]
    pub watchdog: Box<Account<'info, Watchdog>>,
    #[account(seeds = [GLOBALS_SEED, &resolution.globals_version.to_le_bytes()], bump)]
    pub globals: Box<Account<'info, GlobalsAccount>>,
    #[account(seeds = [MARKET_TEXT_SEED, core.market_id.as_ref()], bump)]
    pub text: Box<Account<'info, MarketText>>,
    /// CHECK: `["group", group_id]` of an exclusive group (the YES lock; the client marks it
    /// writable); else any account.
    pub group: UncheckedAccount<'info>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    /// CHECK: the bond's source: the treasury's token account on a team path (checked in the
    /// handler), the proposer's on the permissionless one (the venue checks its authority).
    #[account(mut)]
    pub bond_token: UncheckedAccount<'info>,
    #[account(mut, seeds = [COMMITMENT_SEED, core.market_id.as_ref()], bump = commitment.bump)]
    pub commitment: Box<Account<'info, Commitment>>,
    pub venue: VenueAccounts<'info>,
    /// CHECK: the SPL token program (address-checked).
    #[account(address = anchor_spl::token::ID @ OracleError::BadArgument)]
    pub token_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// `assertProposal(id)`: posts a recorded team proposal with a treasury bond; returns 1 when it
/// asserted, 0 when not Proposed without a live assertion or another market's YES is live (a YES
/// in a group that already has a Final YES goes back to Review, ORC-7).
pub fn run_assert_proposal(ctx: Context<AssertStep>) -> Result<()> {
    let r = &ctx.accounts.resolution;
    if r.state != S_PROPOSED || r.assertion_id != [0; 32] {
        set_return_data(&[0]);
        return Ok(());
    }
    if r.attempts >= A_MAX {
        return err!(OracleError::MaxAttempts);
    }
    check_outcome(r, r.proposed)?;
    if r.proposed == 1 {
        if let Some(mut g) = exclusive_group(&ctx.accounts.core, &ctx.accounts.group)? {
            let id = r.market_id;
            if g.final_yes != [0; 32] {
                let retry = now()?.saturating_add(u64::from(ctx.accounts.core.retry_window_secs));
                let r = &mut ctx.accounts.resolution;
                r.proposed = 0;
                r.retry_opens_at = retry;
                r.state = S_REVIEW;
                emit_cpi!(StateChanged {
                    market_id: id,
                    from: S_PROPOSED,
                    to: S_REVIEW
                });
                emit_cpi!(GroupConflict {
                    group_id: g.group_id,
                    market_id: id
                });
                set_return_data(&[0]);
                return Ok(());
            }
            if g.yes_lock_holder != [0; 32] {
                set_return_data(&[0]);
                return Ok(());
            }
            g.yes_lock_holder = id;
            write_group(&ctx.accounts.group, &g)?;
            emit_cpi!(GroupLock {
                group_id: g.group_id,
                market_id: id,
                locked: true
            });
        }
    }
    let (funded, asserted) = assert(&mut *ctx.accounts, true)?;
    if let Some(f) = funded {
        emit_cpi!(f);
    }
    emit_cpi!(asserted);
    set_return_data(&[1]);
    Ok(())
}

pub fn write_group(info: &AccountInfo<'_>, g: &Group) -> Result<()> {
    let mut d = info.try_borrow_mut_data()?;
    g.try_serialize(&mut &mut d[..])
}

/// `_assert`: liveness (D11), the void-deadline guard (D10), the bond (§6.5), the claim (§6.4),
/// then the venue. Team paths: the treasury is asserter and payer, funding the bond from
/// ASSERTION (`fundAssertion`). Permissionless: the caller.
fn assert(a: &mut AssertStep, team: bool) -> Result<(Option<AssertionFunded>, Asserted)> {
    let t = now()?;
    let r = &a.resolution;
    let c = &a.core;
    let uma = uma(c);
    let fresh = bond::is_watchdog_fresh(
        t,
        a.watchdog.last_heartbeat,
        a.globals.globals.heartbeat_max_age_secs,
        a.trust_set.watchdog_revoked,
    );
    let liveness = bond::liveness(path_of(r.path), &uma, fresh).ok_or(OracleError::BadArgument)?;
    let expires_at = t.checked_add(liveness).ok_or(OracleError::BadArgument)?;
    if expires_at > r.void_deadline {
        return err!(OracleError::ExpiryAfterVoidDeadline);
    }
    let b = bond::bond_for(
        u128::from(r.oi_halt_lots),
        &uma,
        u128::from(a.venue.config.minimum_bond),
    )
    .and_then(|b| u64::try_from(b).ok())
    .ok_or(OracleError::BadArgument)?;
    let attempt = r.attempts;
    let claim = render_claim(a)?;
    let venue = eros_venue::cpi::accounts::AssertOutcome {
        rent_payer: a.keeper.to_account_info(),
        payer: a.keeper.to_account_info(),
        payer_token: a.bond_token.to_account_info(),
        venue: a.venue.config.to_account_info(),
        escrow: a.venue.escrow.to_account_info(),
        assertion: a.venue.assertion.to_account_info(),
        token_program: a.token_program.to_account_info(),
        system_program: a.system_program.to_account_info(),
        event_authority: a.venue.event_authority.to_account_info(),
        program: a.venue.program.to_account_info(),
    };
    let id = r.market_id;
    if !team {
        let asserter = a.keeper.key();
        eros_venue::cpi::assert_outcome(
            CpiContext::new(a.venue.program.key(), venue),
            id,
            claim,
            asserter,
            liveness,
            b,
        )?;
        let asserted = after_assert(a, attempt, b, liveness, expires_at, asserter)?;
        return Ok((None, asserted));
    }
    // `fundAssertion`.
    let (tt, _) = Pubkey::find_program_address(&[TREASURY_SEED, TREASURY_TOKEN_SEED], &crate::ID);
    if a.bond_token.key() != tt {
        return err!(OracleError::BadArgument);
    }
    let have = a.treasury.ledgers[usize::from(LEDGER_ASSERTION)];
    if have < b {
        msg!("TreasuryShort({}, {})", b, have);
        return err!(OracleError::TreasuryShort);
    }
    let funded = a
        .commitment
        .funded_total
        .checked_add(b)
        .ok_or(OracleError::BadArgument)?;
    if funded > a.treasury.max_per_market {
        return err!(OracleError::PerMarketCapExceeded);
    }
    a.treasury.ledgers[usize::from(LEDGER_ASSERTION)] =
        have.checked_sub(b).ok_or(OracleError::BadArgument)?;
    a.treasury.total_outstanding = a
        .treasury
        .total_outstanding
        .checked_add(b)
        .ok_or(OracleError::BadArgument)?;
    a.commitment.funded_total = funded;
    a.commitment.outstanding[usize::from(attempt)] = b;
    let treasury = a.treasury.key();
    let venue = eros_venue::cpi::accounts::AssertOutcome {
        payer: a.treasury.to_account_info(),
        ..venue
    };
    eros_venue::cpi::assert_outcome(
        CpiContext::new_with_signer(
            a.venue.program.key(),
            venue,
            &[&[TREASURY_SEED, &[a.treasury.bump]]],
        ),
        id,
        claim,
        treasury,
        liveness,
        b,
    )?;
    let asserted = after_assert(a, attempt, b, liveness, expires_at, treasury)?;
    Ok((
        Some(AssertionFunded {
            market_id: id,
            attempt,
            bond: b,
        }),
        asserted,
    ))
}

/// The venue's assertion id, recorded with the attempt it used (then incremented, ADJ-27).
fn after_assert(
    a: &mut AssertStep,
    attempt: u8,
    b: u64,
    liveness: u64,
    expires_at: u64,
    asserter: Pubkey,
) -> Result<Asserted> {
    let (from, data) = get_return_data().ok_or(OracleError::BadArgument)?;
    let id: [u8; 32] = data.try_into().map_err(|_| OracleError::BadArgument)?;
    if from != eros_venue::ID {
        return err!(OracleError::BadArgument);
    }
    let r = &mut a.resolution;
    r.attempts = attempt.checked_add(1).ok_or(OracleError::BadArgument)?;
    r.assertion_id = id;
    r.assertion_venue = eros_venue::ID;
    r.bond = b;
    Ok(Asserted {
        market_id: r.market_id,
        assertion_id: id,
        outcome: r.proposed,
        path: r.path,
        bond: b,
        liveness,
        expires_at,
        asserter,
    })
}

fn path_of(p: u8) -> bond::Path {
    match p {
        1 => bond::Path::L1,
        2 => bond::Path::L2Auto,
        3 => bond::Path::Reviewed,
        4 => bond::Path::Permissionless,
        _ => bond::Path::None,
    }
}

fn uma(c: &MarketCore) -> eros_oracle_core::types::UmaConfig {
    eros_oracle_core::types::UmaConfig {
        bond_currency: c.uma.bond_currency.to_bytes(),
        min_bond: u128::from(c.uma.min_bond),
        bond_bps: c.uma.bond_bps,
        liveness_l1: c.uma.liveness_l1,
        liveness_auto: c.uma.liveness_auto,
        liveness_reviewed: c.uma.liveness_reviewed,
    }
}

/// `_claim`: the market's template with its question, rules, T, the proposed outcome and the
/// evidence (the URI, or for Layer 1 the value hash and the substituted source URL).
fn render_claim(a: &AssertStep) -> Result<Vec<u8>> {
    let d = a.text.to_account_info();
    let d = d.try_borrow_data()?;
    let end = MARKET_TEXT_HEADER
        .checked_add(a.text.total_len as usize)
        .ok_or(OracleError::BadArgument)?;
    let pack = ListingPack::try_from_slice(
        d.get(MARKET_TEXT_HEADER..end)
            .ok_or(OracleError::BadArgument)?,
    )
    .map_err(|_| OracleError::BadArgument)?;
    let r = &a.resolution;
    let evidence = if r.path == PATH_L1 {
        let f = &pack.text.feed;
        claim::l1_evidence(
            &r.value_hash,
            &host::substitute(&f.url_template, &f.url_param),
        )
    } else {
        r.evidence_uri.clone()
    };
    let chain = a.config.cre_chain_selector.to_string();
    let oracle = crate::ID.to_string();
    claim::render(
        &pack.text.claim_template,
        &claim::Fields {
            market_id: r.market_id,
            chain_id: chain.as_bytes(),
            oracle: oracle.as_bytes(),
            question: &pack.text.question,
            rules: &pack.text.rules,
            tau: a.core.tau,
            outcome: r.proposed,
            evidence: &evidence,
            evidence_hash: r.evidence_hash,
        },
    )
    .map_err(|_| error!(OracleError::BadArgument))
}

/// `syncAssertion(id)`: Proposed → Disputed once the venue shows the live assertion disputed.
#[event_cpi]
#[derive(Accounts)]
pub struct Sync<'info> {
    #[account(mut, seeds = [RESOLUTION_SEED, resolution.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    pub venue: VenueAccounts<'info>,
}

pub fn run_sync_assertion(ctx: Context<Sync>) -> Result<()> {
    let r = &ctx.accounts.resolution;
    if r.state != S_PROPOSED || r.assertion_id == [0; 32] {
        set_return_data(&[0]);
        return Ok(());
    }
    let st = ctx.accounts.venue.status(&r.assertion_id)?;
    if st.disputer == Pubkey::default() {
        set_return_data(&[0]);
        return Ok(());
    }
    let r = &mut ctx.accounts.resolution;
    r.state = S_DISPUTED;
    let (id, aid) = (r.market_id, r.assertion_id);
    emit_cpi!(StateChanged {
        market_id: id,
        from: S_PROPOSED,
        to: S_DISPUTED
    });
    emit_cpi!(Disputed {
        market_id: id,
        assertion_id: aid
    });
    set_return_data(&[1]);
    Ok(())
}

/// Finalizing and voiding: the records, the venue (to settle the live assertion), the treasury
/// and the engine (to settle the market).
#[event_cpi]
#[derive(Accounts)]
pub struct Outcome<'info> {
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    /// CHECK: `["group", group_id]` of an exclusive group (its YES lock and Final YES; the client
    /// marks it writable); else any account.
    pub group: UncheckedAccount<'info>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    #[account(mut, seeds = [COMMITMENT_SEED, core.market_id.as_ref()], bump = commitment.bump)]
    pub commitment: Box<Account<'info, Commitment>>,
    /// CHECK: the treasury's token account (seeds-checked); a permissionless reward leaves it.
    #[account(mut, seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: UncheckedAccount<'info>,
    /// CHECK: the permissionless proposer's token account; any other account makes the reward an
    /// IOU instead.
    #[account(mut)]
    pub proposer_token: UncheckedAccount<'info>,
    /// CHECK: `["owed", resolution.proposer]` (created for an IOU); checked when used.
    #[account(mut)]
    pub owed: UncheckedAccount<'info>,
    /// Pays an IOU account's rent.
    #[account(mut)]
    pub payer: Signer<'info>,
    pub system_program: Program<'info, System>,
    pub venue: VenueAccounts<'info>,
    /// CHECK: the venue's bond mint, writable for the losing bond burn; the venue checks it.
    #[account(mut)]
    pub bond_mint: UncheckedAccount<'info>,
    /// CHECK: the winner's token account for a settlement now; the venue checks its owner.
    #[account(mut)]
    pub winner_token: UncheckedAccount<'info>,
    /// CHECK: the SPL token program (address-checked).
    #[account(address = anchor_spl::token::ID @ OracleError::BadArgument)]
    pub token_program: UncheckedAccount<'info>,
    /// CHECK: the engine's resolution authority, a PDA of this program that signs the settlement.
    #[account(seeds = [RESOLUTION_SIGNER_SEED], bump)]
    pub resolution_signer: UncheckedAccount<'info>,
    pub engine: EngineMarket<'info>,
}

/// What `_applyVenue` found: 0 NOT_READY, 1 FINAL, 2 REJECTED, 3 DISPUTED.
const NOT_READY: u8 = 0;
const FINAL: u8 = 1;
const REJECTED: u8 = 2;
const DISPUTED: u8 = 3;

impl<'info> Outcome<'info> {
    /// `_applyVenue`: try to settle the live assertion, then apply what the venue shows (anyone
    /// may have settled on the venue directly).
    fn apply_venue(&mut self, bump: u8, ev: &mut Vec<Ev>) -> Result<u8> {
        let aid = self.resolution.assertion_id;
        eros_venue::cpi::try_settle(CpiContext::new(
            self.venue.program.key(),
            eros_venue::cpi::accounts::Settle {
                venue: self.venue.config.to_account_info(),
                escrow: self.venue.escrow.to_account_info(),
                bond_mint: self.bond_mint.to_account_info(),
                assertion: self.venue.assertion.to_account_info(),
                winner_token: self.winner_token.to_account_info(),
                token_program: self.token_program.to_account_info(),
                event_authority: self.venue.event_authority.to_account_info(),
                program: self.venue.program.to_account_info(),
            },
        ))?;
        let st = self.venue.status(&aid)?;
        if st.settled {
            if st.truthful {
                let o = self.resolution.proposed;
                self.finalize(o, ASSERTED_TRUE, bump, ev)?;
                return Ok(FINAL);
            }
            self.reject(bump, ev)?;
            return Ok(REJECTED);
        }
        if st.disputer == Pubkey::default() {
            return Ok(NOT_READY);
        }
        if self.resolution.state == S_PROPOSED {
            self.resolution.state = S_DISPUTED;
            ev.push(Ev::State(StateChanged {
                market_id: self.resolution.market_id,
                from: S_PROPOSED,
                to: S_DISPUTED,
            }));
            ev.push(Ev::Disputed(Disputed {
                market_id: self.resolution.market_id,
                assertion_id: aid,
            }));
        }
        Ok(DISPUTED)
    }

    /// `_reject`: books the rejected outcome (ORC-6) and the lost team bond; YES and NO both
    /// rejected → Voided → Final INVALID, else Review until `retryOpensAt`.
    fn reject(&mut self, bump: u8, ev: &mut Vec<Ev>) -> Result<()> {
        let t = now()?;
        let retry = u64::from(self.core.retry_window_secs);
        let r = &mut self.resolution;
        let o = r.proposed;
        let aid = r.assertion_id;
        let mask = r.rejected_mask | 1u8.checked_shl(u32::from(o)).unwrap_or(0);
        r.rejected_mask = mask;
        r.assertion_id = [0; 32];
        r.proposed = 0;
        let team = r.path != PATH_PERMISSIONLESS;
        if !team {
            r.proposer = Pubkey::default();
            r.reward_atoms = 0;
        }
        let both = mask & MASK_YES_AND_NO == MASK_YES_AND_NO;
        let retry_opens_at = if both { 0 } else { t.saturating_add(retry) };
        if !both {
            r.retry_opens_at = retry_opens_at;
        }
        let (id, attempt) = (r.market_id, r.attempts.saturating_sub(1));
        ev.push(Ev::Rejected(AssertionRejected {
            market_id: id,
            assertion_id: aid,
            outcome: o,
            rejected_mask: mask,
            retry_opens_at,
        }));
        self.release_yes_lock(ev)?;
        if both {
            self.void(REJECTED_YES_AND_NO, bump, ev)?;
        } else {
            let r = &mut self.resolution;
            ev.push(Ev::State(StateChanged {
                market_id: id,
                from: r.state,
                to: S_REVIEW,
            }));
            r.state = S_REVIEW;
        }
        if team {
            self.book_bond(attempt, 1, ev);
        }
        Ok(())
    }

    /// `_void`: Voided, then Final INVALID.
    fn void(&mut self, reason: u8, bump: u8, ev: &mut Vec<Ev>) -> Result<()> {
        self.release_yes_lock(ev)?;
        let r = &mut self.resolution;
        r.voided = true;
        let id = r.market_id;
        ev.push(Ev::State(StateChanged {
            market_id: id,
            from: r.state,
            to: S_VOIDED,
        }));
        r.state = S_VOIDED;
        ev.push(Ev::Voided(Voided {
            market_id: id,
            reason,
        }));
        self.finalize(3, reason, bump, ev)
    }

    /// `_final`: Final, the engine settled by CPI in the same transaction, the treasury booking
    /// for ASSERTED_TRUE, and the listing commitment released.
    fn finalize(&mut self, o: u8, reason: u8, bump: u8, ev: &mut Vec<Ev>) -> Result<()> {
        let r = &mut self.resolution;
        r.outcome = o;
        r.final_reason = reason;
        let id = r.market_id;
        if o == 1 {
            if let Some(mut g) = exclusive_group(&self.core, &self.group)? {
                g.final_yes = id; // the YES lock is kept
                write_group(&self.group, &g)?;
            }
        }
        let r = &mut self.resolution;
        ev.push(Ev::State(StateChanged {
            market_id: id,
            from: r.state,
            to: S_FINAL,
        }));
        r.state = S_FINAL;
        ev.push(Ev::Finalized(Finalized {
            market_id: id,
            outcome: o,
            reason,
        }));
        self.engine.check(&self.core)?;
        let e = &self.engine;
        let accounts = eros_engine::cpi::accounts::Resolve {
            resolution_authority: self.resolution_signer.to_account_info(),
            global: e.global.to_account_info(),
            core: eros_engine::cpi::accounts::MarketCore {
                market: e.market.to_account_info(),
                traders: e.traders.to_account_info(),
                observations: e.observations.to_account_info(),
                reserve: e.reserve.to_account_info(),
            },
            event_authority: e.event_authority.to_account_info(),
            program: e.program.to_account_info(),
        };
        let seeds: &[&[&[u8]]] = &[&[RESOLUTION_SIGNER_SEED, &[bump]]];
        let cpi = CpiContext::new_with_signer(e.program.key(), accounts, seeds);
        match o {
            1 => eros_engine::cpi::settle(cpi, 1)?,
            2 => eros_engine::cpi::settle(cpi, 0)?,
            _ => eros_engine::cpi::settle_invalid(cpi)?,
        }
        if reason == ASSERTED_TRUE {
            if self.resolution.path == PATH_PERMISSIONLESS {
                self.pay_reward(ev)?;
            } else {
                let attempt = self.resolution.attempts.saturating_sub(1);
                self.book_bond(attempt, 0, ev);
            }
        }
        // `releaseListing`.
        let c = &mut self.commitment;
        if c.state == COMMITMENT_OPEN {
            let amount = c.amount;
            c.state = COMMITMENT_RELEASED;
            c.amount = 0;
            self.treasury.total_committed = self.treasury.total_committed.saturating_sub(amount);
            ev.push(Ev::Released(ListingReleased {
                market_id: id,
                amount,
            }));
        }
        Ok(())
    }

    /// `payProposerReward`: from PROPOSER_REWARD to the proposer's token account; when the ledger
    /// is short or that is not the proposer's account of the bond mint, an IOU (`owed`) instead.
    /// It never blocks Final.
    fn pay_reward(&mut self, ev: &mut Vec<Ev>) -> Result<()> {
        let (who, amount) = (self.resolution.proposer, self.resolution.reward_atoms);
        if amount == 0 {
            return Ok(());
        }
        let id = self.resolution.market_id;
        let i = usize::from(LEDGER_PROPOSER_REWARD);
        let have = self.treasury.ledgers[i];
        let to_ok = token_account_of(&self.proposer_token, &who, &self.treasury_token).is_some();
        if have >= amount && to_ok {
            self.treasury.ledgers[i] = have.saturating_sub(amount);
            let bump = self.treasury.bump;
            anchor_spl::token::transfer(
                CpiContext::new_with_signer(
                    self.token_program.key(),
                    anchor_spl::token::Transfer {
                        from: self.treasury_token.to_account_info(),
                        to: self.proposer_token.to_account_info(),
                        authority: self.treasury.to_account_info(),
                    },
                    &[&[TREASURY_SEED, &[bump]]],
                ),
                amount,
            )?;
            ev.push(Ev::Reward(RewardPaid {
                market_id: id,
                proposer: who,
                amount,
                owed: false,
            }));
            return Ok(());
        }
        add_owed(&self.owed, &who, amount, &self.payer, &self.system_program)?;
        ev.push(Ev::Reward(RewardPaid {
            market_id: id,
            proposer: who,
            amount,
            owed: true,
        }));
        Ok(())
    }

    /// `onBondReturned` (how 0: credited to ASSERTION), `onBondLost` (1) or `markStuck` (2).
    fn book_bond(&mut self, attempt: u8, how: u8, ev: &mut Vec<Ev>) {
        let i = usize::from(attempt.min(2));
        let amount = core::mem::take(&mut self.commitment.outstanding[i]);
        if amount == 0 {
            return;
        }
        let t = &mut self.treasury;
        t.total_outstanding = t.total_outstanding.saturating_sub(amount);
        if how == 0 {
            let l = &mut t.ledgers[usize::from(LEDGER_ASSERTION)];
            *l = l.saturating_add(amount);
        }
        ev.push(Ev::Bond(BondBooked {
            market_id: self.resolution.market_id,
            attempt,
            amount,
            how,
        }));
    }

    /// `_releaseYesLock`: frees the group's YES lock if this market holds it.
    fn release_yes_lock(&mut self, ev: &mut Vec<Ev>) -> Result<()> {
        let id = self.resolution.market_id;
        if let Some(mut g) = exclusive_group(&self.core, &self.group)? {
            if g.yes_lock_holder == id {
                g.yes_lock_holder = [0; 32];
                write_group(&self.group, &g)?;
                ev.push(Ev::Lock(GroupLock {
                    group_id: g.group_id,
                    market_id: id,
                    locked: false,
                }));
            }
        }
        Ok(())
    }
}

/// Events gathered while the accounts are borrowed, emitted afterwards.
pub enum Ev {
    State(StateChanged),
    Disputed(Disputed),
    Rejected(AssertionRejected),
    Voided(Voided),
    Finalized(Finalized),
    Released(ListingReleased),
    Bond(BondBooked),
    Lock(GroupLock),
    Reward(RewardPaid),
}

fn emit_all(ctx: &Context<Outcome>, ev: Vec<Ev>) -> Result<()> {
    for e in ev {
        match e {
            Ev::State(x) => emit_cpi!(x),
            Ev::Disputed(x) => emit_cpi!(x),
            Ev::Rejected(x) => emit_cpi!(x),
            Ev::Voided(x) => emit_cpi!(x),
            Ev::Finalized(x) => emit_cpi!(x),
            Ev::Released(x) => emit_cpi!(x),
            Ev::Bond(x) => emit_cpi!(x),
            Ev::Lock(x) => emit_cpi!(x),
            Ev::Reward(x) => emit_cpi!(x),
        }
    }
    Ok(())
}

/// `finalizeMarket(id)`: returns 0 NOT_READY, 1 FINAL, 2 REJECTED or 3 DISPUTED.
pub fn run_finalize_market(ctx: Context<Outcome>) -> Result<()> {
    let r = &ctx.accounts.resolution;
    if (r.state != S_PROPOSED && r.state != S_DISPUTED) || r.assertion_id == [0; 32] {
        set_return_data(&[NOT_READY]);
        return Ok(());
    }
    let mut ev = Vec::new();
    let s = ctx
        .accounts
        .apply_venue(ctx.bumps.resolution_signer, &mut ev)?;
    emit_all(&ctx, ev)?;
    set_return_data(&[s]);
    Ok(())
}

/// `voidMarket(id)`: from the void deadline, any halted market that is not Final reaches Final.
/// A live assertion is applied first; a live team bond left after that is written off.
pub fn run_void_market(ctx: Context<Outcome>) -> Result<()> {
    let t = now()?;
    let r = &ctx.accounts.resolution;
    if r.state == S_FINAL || r.void_deadline == 0 || t < r.void_deadline {
        set_return_data(&[0]);
        return Ok(());
    }
    let bump = ctx.bumps.resolution_signer;
    let mut ev = Vec::new();
    if r.assertion_id != [0; 32] {
        ctx.accounts.apply_venue(bump, &mut ev)?;
    }
    if ctx.accounts.resolution.state != S_FINAL {
        let r = &ctx.accounts.resolution;
        let stuck = r.assertion_id != [0; 32] && r.path != PATH_PERMISSIONLESS;
        let attempt = r.attempts.saturating_sub(1);
        ctx.accounts.void(VOID_DEADLINE, bump, &mut ev)?;
        if stuck {
            ctx.accounts.book_bond(attempt, 2, &mut ev);
        }
    }
    emit_all(&ctx, ev)?;
    set_return_data(&[1]);
    Ok(())
}

#[event]
pub struct RewardPaid {
    pub market_id: [u8; 32],
    pub proposer: Pubkey,
    pub amount: u64,
    /// The reward became an IOU (`RewardOwed`).
    pub owed: bool,
}

/// `info` as a token account of the treasury's mint owned by `owner`.
fn token_account_of(
    info: &AccountInfo<'_>,
    owner: &Pubkey,
    treasury_token: &AccountInfo<'_>,
) -> Option<()> {
    use anchor_lang::AccountDeserialize;
    if info.owner != &anchor_spl::token::ID || info.key() == treasury_token.key() {
        return None;
    }
    let t =
        anchor_spl::token::TokenAccount::try_deserialize(&mut &info.try_borrow_data().ok()?[..])
            .ok()?;
    let m = anchor_spl::token::TokenAccount::try_deserialize(
        &mut &treasury_token.try_borrow_data().ok()?[..],
    )
    .ok()?;
    (t.owner == *owner && t.mint == m.mint).then_some(())
}

/// `owed[proposer] += amount`, creating `["owed", proposer]` on first use.
fn add_owed<'info>(
    info: &AccountInfo<'info>,
    who: &Pubkey,
    amount: u64,
    payer: &Signer<'info>,
    system: &Program<'info, System>,
) -> Result<()> {
    let (want, bump) = Pubkey::find_program_address(&[OWED_SEED, who.as_ref()], &crate::ID);
    if info.key() != want {
        return err!(OracleError::BadArgument);
    }
    if info.owner != &crate::ID {
        let space = 8 + Owed::INIT_SPACE;
        anchor_lang::system_program::create_account(
            CpiContext::new_with_signer(
                system.key(),
                anchor_lang::system_program::CreateAccount {
                    from: payer.to_account_info(),
                    to: info.clone(),
                },
                &[&[OWED_SEED, who.as_ref(), &[bump]]],
            ),
            Rent::get()?.minimum_balance(space),
            space as u64,
            &crate::ID,
        )?;
        let o = Owed {
            proposer: *who,
            amount: 0,
            bump,
        };
        o.try_serialize(&mut &mut info.try_borrow_mut_data()?[..])?;
    }
    let mut o = Owed::try_deserialize(&mut &info.try_borrow_data()?[..])?;
    o.amount = o
        .amount
        .checked_add(amount)
        .ok_or(OracleError::BadArgument)?;
    o.try_serialize(&mut &mut info.try_borrow_mut_data()?[..])
}

/// `proposePermissionless(id, outcome, evidenceURI, evidenceHash)`: anyone, in Open, with their own
/// bond: records the proposal and asserts it at once (asserter = payer = caller, reviewed
/// liveness). A Final permissionless proposal earns the pinned globals' proposer reward.
pub fn run_propose_permissionless(
    ctx: Context<AssertStep>,
    outcome: u8,
    uri: Vec<u8>,
    evidence_hash: [u8; 32],
) -> Result<()> {
    let r = &ctx.accounts.resolution;
    if r.state != S_OPEN {
        msg!("WrongState({})", r.state);
        return err!(OracleError::WrongState);
    }
    check_outcome(r, outcome)?;
    if r.attempts >= A_MAX {
        return err!(OracleError::MaxAttempts);
    }
    if evidence_hash == [0; 32] {
        return Err(coded(OracleError::BadPayload, "BadPayload", 5));
    }
    check_uri(&uri, &crate::keccak(&[&uri]))?;
    let id = r.market_id;
    if outcome == 1 {
        if let Some(mut g) = exclusive_group(&ctx.accounts.core, &ctx.accounts.group)? {
            // A Final YES keeps the lock, so this also refuses a YES after a Final YES.
            if g.yes_lock_holder != [0; 32] {
                return err!(OracleError::GroupYesTaken);
            }
            g.yes_lock_holder = id;
            write_group(&ctx.accounts.group, &g)?;
            emit_cpi!(GroupLock {
                group_id: g.group_id,
                market_id: id,
                locked: true
            });
        }
    }
    let reward = u64::try_from(ctx.accounts.globals.globals.proposer_reward_atoms)
        .map_err(|_| OracleError::BadArgument)?;
    let proposer = ctx.accounts.keeper.key();
    let (x, y) = record_proposal(
        &mut ctx.accounts.resolution,
        outcome,
        PATH_PERMISSIONLESS,
        evidence_hash,
        &uri,
    );
    emit_cpi!(x);
    emit_cpi!(y);
    let r = &mut ctx.accounts.resolution;
    r.proposer = proposer;
    r.reward_atoms = reward;
    let (_, asserted) = assert(&mut *ctx.accounts, false)?;
    emit_cpi!(asserted);
    set_return_data(&ctx.accounts.resolution.assertion_id);
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct ClaimOwed<'info> {
    pub proposer: Signer<'info>,
    #[account(mut, seeds = [OWED_SEED, proposer.key().as_ref()], bump = owed.bump)]
    pub owed: Box<Account<'info, Owed>>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    #[account(mut, seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: Account<'info, anchor_spl::token::TokenAccount>,
    #[account(mut, token::mint = treasury_token.mint, token::authority = proposer)]
    pub to: Account<'info, anchor_spl::token::TokenAccount>,
    pub token_program: Program<'info, anchor_spl::token::Token>,
}

#[event]
pub struct OwedClaimed {
    pub proposer: Pubkey,
    pub amount: u64,
}

/// `claimOwed()`: the caller's IOU from PROPOSER_REWARD (`InsufficientLedger` while short).
pub fn run_claim_owed(ctx: Context<ClaimOwed>) -> Result<()> {
    let amount = ctx.accounts.owed.amount;
    if amount == 0 {
        return Ok(());
    }
    let i = usize::from(LEDGER_PROPOSER_REWARD);
    let have = ctx.accounts.treasury.ledgers[i];
    let Some(left) = have.checked_sub(amount) else {
        msg!(
            "InsufficientLedger({}, {}, {})",
            LEDGER_PROPOSER_REWARD,
            amount,
            have
        );
        return err!(OracleError::InsufficientLedger);
    };
    ctx.accounts.owed.amount = 0;
    ctx.accounts.treasury.ledgers[i] = left;
    let bump = ctx.accounts.treasury.bump;
    anchor_spl::token::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            anchor_spl::token::Transfer {
                from: ctx.accounts.treasury_token.to_account_info(),
                to: ctx.accounts.to.to_account_info(),
                authority: ctx.accounts.treasury.to_account_info(),
            },
            &[&[TREASURY_SEED, &[bump]]],
        ),
        amount,
    )?;
    emit_cpi!(OwedClaimed {
        proposer: ctx.accounts.proposer.key(),
        amount
    });
    Ok(())
}

pub const DISPUTE_SEED: &[u8] = b"dispute";

/// A watchdog dispute the treasury funded, PDA `["dispute", assertion_id]` (`disputes[id]`).
#[account]
#[derive(InitSpace)]
pub struct DisputeRecord {
    pub market_id: [u8; 32],
    pub bond: u64,
    /// Paid the record's rent; gets it back on close.
    pub payer: Pubkey,
    pub bump: u8,
}

#[event]
pub struct DisputeFunded {
    pub market_id: [u8; 32],
    pub assertion_id: [u8; 32],
    pub bond: u64,
}

#[event]
pub struct DisputeClosed {
    pub assertion_id: [u8; 32],
}

/// `disputeViaVenue(id)`: the market's pinned watchdog.
#[event_cpi]
#[derive(Accounts)]
pub struct WatchdogDispute<'info> {
    #[account(mut)]
    pub watchdog: Signer<'info>,
    #[account(seeds = [RESOLUTION_SEED, resolution.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    #[account(
        seeds = [TRUST_SET_SEED, &resolution.trust_set_id.to_le_bytes()],
        bump = trust_set.bump,
        constraint = trust_set.cfg.watchdog == watchdog.key() && !trust_set.watchdog_revoked @ OracleError::Unauthorized,
    )]
    pub trust_set: Box<Account<'info, TrustSet>>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    /// CHECK: the treasury's token account (seeds-checked); the dispute bond leaves it.
    #[account(mut, seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: UncheckedAccount<'info>,
    #[account(
        init,
        payer = watchdog,
        space = 8 + DisputeRecord::INIT_SPACE,
        seeds = [DISPUTE_SEED, resolution.assertion_id.as_ref()],
        bump,
    )]
    pub record: Box<Account<'info, DisputeRecord>>,
    pub venue: VenueAccounts<'info>,
    /// CHECK: the SPL token program (address-checked).
    #[account(address = anchor_spl::token::ID @ OracleError::BadArgument)]
    pub token_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

pub fn run_dispute_via_venue(ctx: Context<WatchdogDispute>) -> Result<()> {
    let r = &ctx.accounts.resolution;
    if r.assertion_id == [0; 32] {
        return err!(OracleError::NoLiveAssertion);
    }
    let st = ctx.accounts.venue.status(&r.assertion_id)?;
    if st.settled || st.disputer != Pubkey::default() || now()? >= st.expires_at {
        return err!(OracleError::NoLiveAssertion);
    }
    let t = &mut ctx.accounts.treasury;
    if t.open_disputes >= t.max_open_disputes {
        return err!(OracleError::TooManyOpenDisputes);
    }
    let i = usize::from(LEDGER_WATCHDOG_FLOAT);
    let Some(left) = t.ledgers[i].checked_sub(st.bond) else {
        msg!(
            "InsufficientLedger({}, {}, {})",
            LEDGER_WATCHDOG_FLOAT,
            st.bond,
            t.ledgers[i]
        );
        return err!(OracleError::InsufficientLedger);
    };
    t.ledgers[i] = left;
    t.open_disputes = t.open_disputes.saturating_add(1);
    t.open_dispute_bonds = t.open_dispute_bonds.saturating_add(st.bond);
    let (id, aid) = (r.market_id, r.assertion_id);
    let rec = &mut ctx.accounts.record;
    rec.market_id = id;
    rec.bond = st.bond;
    rec.payer = ctx.accounts.watchdog.key();
    rec.bump = ctx.bumps.record;
    let a = &ctx.accounts;
    eros_venue::cpi::dispute(
        CpiContext::new_with_signer(
            a.venue.program.key(),
            eros_venue::cpi::accounts::Dispute {
                payer: a.treasury.to_account_info(),
                payer_token: a.treasury_token.to_account_info(),
                venue: a.venue.config.to_account_info(),
                escrow: a.venue.escrow.to_account_info(),
                assertion: a.venue.assertion.to_account_info(),
                token_program: a.token_program.to_account_info(),
                event_authority: a.venue.event_authority.to_account_info(),
                program: a.venue.program.to_account_info(),
            },
            &[&[TREASURY_SEED, &[a.treasury.bump]]],
        ),
        a.treasury.key(),
    )?;
    emit_cpi!(DisputeFunded {
        market_id: id,
        assertion_id: aid,
        bond: st.bond
    });
    Ok(())
}

/// `closeDispute(assertionId)`: anyone, once the venue shows the assertion settled or its market
/// is Final with VOID_DEADLINE; returns 1 when it closed the record.
#[event_cpi]
#[derive(Accounts)]
pub struct CloseDispute<'info> {
    /// CHECK: `["dispute", assertion id]`, checked in the handler; an absent record is a no-op.
    #[account(mut)]
    pub record: UncheckedAccount<'info>,
    /// CHECK: receives the record's rent.
    #[account(mut)]
    pub payer: UncheckedAccount<'info>,
    #[account(seeds = [RESOLUTION_SEED, resolution.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    /// CHECK: the venue `Assertion` account the record names (read for its state).
    #[account(owner = eros_venue::ID @ OracleError::BadArgument)]
    pub venue_assertion: UncheckedAccount<'info>,
}

pub fn run_close_dispute<'info>(ctx: Context<'info, CloseDispute<'info>>) -> Result<()> {
    let d = ctx.accounts.venue_assertion.try_borrow_data()?;
    let st = eros_venue::Assertion::try_deserialize(&mut &d[..])?;
    drop(d);
    let (want, _) = Pubkey::find_program_address(&[DISPUTE_SEED, &st.id], &crate::ID);
    if ctx.accounts.record.key() != want {
        return err!(OracleError::BadArgument);
    }
    let (assertion, _) =
        Pubkey::find_program_address(&[eros_venue::ASSERTION_SEED, &st.id], &eros_venue::ID);
    require_keys_eq!(
        ctx.accounts.venue_assertion.key(),
        assertion,
        OracleError::BadArgument
    );
    if ctx.accounts.record.owner == &anchor_lang::system_program::ID
        && ctx.accounts.record.data_is_empty()
    {
        set_return_data(&[0]);
        return Ok(());
    }
    let record = Account::<DisputeRecord>::try_from(ctx.accounts.record.as_ref())?;
    let r = &ctx.accounts.resolution;
    require_keys_eq!(
        record.payer,
        ctx.accounts.payer.key(),
        OracleError::BadArgument
    );
    require!(
        record.market_id == r.market_id && st.market_id == r.market_id,
        OracleError::BadArgument
    );
    let voided = r.state == S_FINAL && r.final_reason == VOID_DEADLINE;
    if !(st.settled || voided) {
        set_return_data(&[0]);
        return Ok(());
    }
    let bond = record.bond;
    let t = &mut ctx.accounts.treasury;
    t.open_disputes = t.open_disputes.saturating_sub(1);
    t.open_dispute_bonds = t.open_dispute_bonds.saturating_sub(bond);
    record.close(ctx.accounts.payer.to_account_info())?;
    emit_cpi!(DisputeClosed {
        assertion_id: st.id
    });
    set_return_data(&[1]);
    Ok(())
}
