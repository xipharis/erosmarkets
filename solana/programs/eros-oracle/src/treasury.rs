//! `BondTreasury` (CP07 piece 5), the parts listing needs first: the ledgers, `deposit` and the
//! listing commitment (`commitListing`, called by `create_market`). Funding, returns, disputes,
//! owed rewards and `skim` arrive with the rest of piece 5.

use crate::state::*;
use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, Transfer};

pub const TREASURY_SEED: &[u8] = b"treasury";
pub const TREASURY_TOKEN_SEED: &[u8] = b"token";
pub const COMMITMENT_SEED: &[u8] = b"commitment";

/// `Ledger`: ASSERTION 0, WATCHDOG_FLOAT 1, PROPOSER_REWARD 2.
pub const LEDGER_ASSERTION: u8 = 0;
pub const LEDGER_WATCHDOG_FLOAT: u8 = 1;
pub const LEDGER_PROPOSER_REWARD: u8 = 2;
pub const OWED_SEED: &[u8] = b"owed";

/// `owed[proposer]`: reward IOUs, PDA `["owed", proposer]`.
#[account]
#[derive(InitSpace)]
pub struct Owed {
    pub proposer: Pubkey,
    pub amount: u64,
    pub bump: u8,
}
pub const LEDGERS: usize = 3;

/// `BondTreasury` storage, PDA `["treasury"]`. Amounts are bond-mint atoms (SPL amounts are u64).
#[account]
#[derive(InitSpace)]
pub struct Treasury {
    /// `_ledgers[ASSERTION, WATCHDOG_FLOAT, PROPOSER_REWARD]`.
    pub ledgers: [u64; LEDGERS],
    /// `totalCommitted`: Σ open listing commitments.
    pub total_committed: u64,
    /// `totalOutstanding`: Σ funded team bonds not yet returned, lost or stuck.
    pub total_outstanding: u64,
    /// `openDisputeBonds`: Σ bonds of the recorded open watchdog disputes.
    pub open_dispute_bonds: u64,
    /// `maxPerMarket` (0 until `set_limits`: no bond can be funded).
    pub max_per_market: u64,
    /// `maxOpenDisputes` (0 until `set_limits`).
    pub max_open_disputes: u32,
    pub open_disputes: u32,
    pub bump: u8,
    pub token_bump: u8,
}

/// The treasury's record of one market, PDA `["commitment", market_id]`: `_commitment[id]`,
/// `committedListing[id]`, `outstanding[id][attempt]` and `fundedTotal[id]`.
#[account]
#[derive(InitSpace)]
pub struct Commitment {
    /// 1 open, 2 released (the account exists only once committed).
    pub state: u8,
    pub amount: u64,
    /// Funded team bonds not yet returned, lost or stuck, by attempt (`A_MAX` = 3).
    pub outstanding: [u64; 3],
    /// Every bond ever funded for the market (at most `maxPerMarket`).
    pub funded_total: u64,
    pub bump: u8,
}
pub const COMMITMENT_OPEN: u8 = 1;
pub const COMMITMENT_RELEASED: u8 = 2;

#[event]
pub struct Deposited {
    pub ledger: u8,
    pub from: Pubkey,
    pub amount: u64,
}

#[event]
pub struct ListingCommitted {
    pub market_id: [u8; 32],
    pub bond_at_cap: u64,
}

#[derive(Accounts)]
pub struct InitializeTreasury<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized, has_one = usdc @ OracleError::BadArgument)]
    pub config: Account<'info, OracleConfig>,
    #[account(init, payer = governance, space = 8 + Treasury::INIT_SPACE, seeds = [TREASURY_SEED], bump)]
    pub treasury: Account<'info, Treasury>,
    #[account(
        init,
        payer = governance,
        seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED],
        bump,
        token::mint = usdc,
        token::authority = treasury,
        token::token_program = token_program,
    )]
    pub treasury_token: Account<'info, TokenAccount>,
    pub usdc: Account<'info, Mint>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

/// The treasury and its token account (EVM: the `BondTreasury` constructor).
pub fn run_initialize_treasury(ctx: Context<InitializeTreasury>) -> Result<()> {
    let t = &mut ctx.accounts.treasury;
    t.bump = ctx.bumps.treasury;
    t.token_bump = ctx.bumps.treasury_token;
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct Deposit<'info> {
    pub from: Signer<'info>,
    #[account(mut, token::mint = treasury_token.mint, token::authority = from)]
    pub from_token: Account<'info, TokenAccount>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Account<'info, Treasury>,
    #[account(mut, seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

/// `deposit(ledger, amount)` (anyone): the received atoms credit `ledger`.
pub fn run_deposit(ctx: Context<Deposit>, ledger: u8, amount: u64) -> Result<()> {
    let i = usize::from(ledger);
    if i >= LEDGERS || amount == 0 {
        return err!(OracleError::BadArgument);
    }
    let before = ctx.accounts.treasury_token.amount;
    token::transfer(
        CpiContext::new(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.from_token.to_account_info(),
                to: ctx.accounts.treasury_token.to_account_info(),
                authority: ctx.accounts.from.to_account_info(),
            },
        ),
        amount,
    )?;
    ctx.accounts.treasury_token.reload()?;
    let received = ctx
        .accounts
        .treasury_token
        .amount
        .checked_sub(before)
        .ok_or(OracleError::BadArgument)?;
    let t = &mut ctx.accounts.treasury;
    t.ledgers[i] = t.ledgers[i]
        .checked_add(received)
        .ok_or(OracleError::BadArgument)?;
    emit_cpi!(Deposited {
        ledger,
        from: ctx.accounts.from.key(),
        amount: received
    });
    Ok(())
}

/// `commitListing(id, bondAtCap)`: the ASSERTION ledger must cover every open commitment plus
/// this one (§6.3 step 7, §6.6). `c` is the market's fresh commitment account.
pub fn commit_listing(t: &mut Treasury, c: &mut Commitment, bond_at_cap: u64) -> Result<()> {
    if c.state != 0 {
        return err!(OracleError::AlreadyCommitted);
    }
    let need = t
        .total_committed
        .checked_add(bond_at_cap)
        .ok_or(OracleError::BadArgument)?;
    let have = t.ledgers[usize::from(LEDGER_ASSERTION)];
    if have < need {
        msg!("BelowCommitments({}, {})", need, have);
        return err!(OracleError::BelowCommitments);
    }
    c.state = COMMITMENT_OPEN;
    c.amount = bond_at_cap;
    t.total_committed = need;
    Ok(())
}

#[event]
pub struct Withdrawn {
    pub ledger: u8,
    pub to: Pubkey,
    pub amount: u64,
}

#[event]
pub struct LimitsSet {
    pub max_per_market: u64,
    pub max_open_disputes: u32,
}

#[event]
pub struct Skimmed {
    pub amount: u64,
}

#[event_cpi]
#[derive(Accounts)]
pub struct Withdraw<'info> {
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Account<'info, Treasury>,
    #[account(mut, seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: Account<'info, TokenAccount>,
    #[account(mut, token::mint = treasury_token.mint)]
    pub to: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

/// `withdraw(ledger, to, amount)` (governance): ASSERTION only down to `totalCommitted`.
pub fn run_withdraw(ctx: Context<Withdraw>, ledger: u8, amount: u64) -> Result<()> {
    let i = usize::from(ledger);
    let t = &mut ctx.accounts.treasury;
    let have = *t.ledgers.get(i).ok_or(OracleError::BadArgument)?;
    let Some(left) = have.checked_sub(amount) else {
        msg!("InsufficientLedger({}, {}, {})", ledger, amount, have);
        return err!(OracleError::InsufficientLedger);
    };
    if ledger == LEDGER_ASSERTION && left < t.total_committed {
        msg!(
            "BelowCommitments({}, {})",
            t.total_committed.saturating_add(amount),
            have
        );
        return err!(OracleError::BelowCommitments);
    }
    t.ledgers[i] = left;
    let bump = t.bump;
    token::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            Transfer {
                from: ctx.accounts.treasury_token.to_account_info(),
                to: ctx.accounts.to.to_account_info(),
                authority: ctx.accounts.treasury.to_account_info(),
            },
            &[&[TREASURY_SEED, &[bump]]],
        ),
        amount,
    )?;
    let to = ctx.accounts.to.key();
    emit_cpi!(Withdrawn { ledger, to, amount });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct SetLimits<'info> {
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Account<'info, Treasury>,
}

/// `setLimits(maxPerMarket, maxOpenDisputes)` (governance).
pub fn run_set_limits(
    ctx: Context<SetLimits>,
    max_per_market: u64,
    max_open_disputes: u32,
) -> Result<()> {
    let t = &mut ctx.accounts.treasury;
    t.max_per_market = max_per_market;
    t.max_open_disputes = max_open_disputes;
    emit_cpi!(LimitsSet {
        max_per_market,
        max_open_disputes
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct Skim<'info> {
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Account<'info, Treasury>,
    #[account(seeds = [TREASURY_SEED, TREASURY_TOKEN_SEED], bump = treasury.token_bump)]
    pub treasury_token: Account<'info, TokenAccount>,
}

/// `skim()` (anyone): credits WATCHDOG_FLOAT with whatever no ledger, outstanding bond or open
/// dispute accounts for (dispute winnings, donations); returns the amount (0 when there is none).
pub fn run_skim(ctx: Context<Skim>) -> Result<()> {
    let t = &mut ctx.accounts.treasury;
    let mut held = t.total_outstanding.checked_add(t.open_dispute_bonds);
    for l in t.ledgers {
        held = held.and_then(|h| h.checked_add(l));
    }
    let held = held.ok_or(OracleError::BadArgument)?;
    let credited = ctx.accounts.treasury_token.amount.saturating_sub(held);
    if credited != 0 {
        let w = &mut t.ledgers[usize::from(LEDGER_WATCHDOG_FLOAT)];
        *w = w.checked_add(credited).ok_or(OracleError::BadArgument)?;
        emit_cpi!(Skimmed { amount: credited });
    }
    anchor_lang::solana_program::program::set_return_data(&credited.to_le_bytes());
    Ok(())
}
