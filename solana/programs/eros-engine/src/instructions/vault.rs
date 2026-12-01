//! `CollateralVault`: deposit, withdraw, withdrawFees, and allocate/release together with the
//! engine callbacks they trigger (SD-09: one instruction per EVM call chain, same order).

use super::common::*;
use crate::generated::EngineError;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::*;
use anchor_lang::prelude::*;
use anchor_lang::system_program;
use anchor_spl::token::TokenAccount;
use eros_math::U256;
use eros_risk::collateral;

/// Open `vault_account` on first use: the program owns it, keyed by `owner`.
pub fn open_vault_account<'a>(
    acc: &'a AccountLoader<'_, VaultAccount>,
    owner: &Pubkey,
    bump: u8,
) -> Result<core::cell::RefMut<'a, VaultAccount>> {
    let fresh = acc.as_ref().try_borrow_data()?[..8] == [0u8; 8];
    if fresh {
        let mut v = acc.load_init()?;
        v.owner = *owner;
        v.bump = bump;
        Ok(v)
    } else {
        acc.load_mut()
    }
}

// ------------------------------------------------------------------------- deposit

#[event_cpi]
#[derive(Accounts)]
pub struct Deposit<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    pub custody: Custody<'info>,
    #[account(
        mut,
        token::mint = custody.global.mint,
        token::authority = owner,
    )]
    pub owner_token: Box<Account<'info, TokenAccount>>,
    #[account(
        init_if_needed,
        payer = owner,
        space = VAULT_ACCOUNT_SPACE,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
    pub system_program: Program<'info, System>,
}

/// `deposit(atoms)`: tokens in, then `freeAtoms[owner] += atoms`, `recognizedAtoms += atoms`.
pub fn run_deposit(ctx: Context<Deposit>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let mut events = EventBuf::new();
    {
        let mut va = open_vault_account(&a.vault_account, &owner, ctx.bumps.vault_account)?;
        let mut cv = a.custody.collateral_vault.load_mut()?;
        collateral::deposit(
            vault_of(&mut cv),
            funds_of(&mut va)?,
            U256::from(atoms),
            &mut |e| events.push(&e),
        )
        .map_err(risk)?;
    }
    a.custody.receive(
        &a.owner_token.to_account_info(),
        &a.owner.to_account_info(),
        atoms,
    )?;
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.custody.collateral_vault.key(),
        &events,
    )
}

// ------------------------------------------------------------------------- withdraw

#[derive(Accounts)]
pub struct Withdraw<'info> {
    pub owner: Signer<'info>,
    pub custody: Custody<'info>,
    #[account(
        mut,
        token::mint = custody.global.mint,
        token::authority = owner,
    )]
    pub owner_token: Box<Account<'info, TokenAccount>>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump = vault_account.load()?.bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
}

/// `withdraw(atoms)`: `freeAtoms[owner] -= atoms`, `recognizedAtoms -= atoms`, then tokens out.
pub fn run_withdraw(ctx: Context<Withdraw>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    {
        let mut va = a.vault_account.load_mut()?;
        let mut cv = a.custody.collateral_vault.load_mut()?;
        collateral::withdraw(vault_of(&mut cv), funds_of(&mut va)?, U256::from(atoms))
            .map_err(risk)?;
    }
    a.custody.send(&a.owner_token.to_account_info(), atoms)
}

// ------------------------------------------------------------------------- withdraw_fees

#[event_cpi]
#[derive(Accounts)]
pub struct WithdrawFees<'info> {
    pub owner: Signer<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    #[account(mut, seeds = [VAULT_SEED], bump = global.vault_bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump = vault_account.load()?.bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
}

/// `withdrawFees()`: whole atoms of the caller's fee escrow to their free balance.
pub fn run_withdraw_fees(ctx: Context<WithdrawFees>) -> Result<()> {
    let a = &ctx.accounts;
    let mut events = EventBuf::new();
    let atoms = {
        let mut va = a.vault_account.load_mut()?;
        let mut cv = a.collateral_vault.load_mut()?;
        let atoms = collateral::pay_fees(vault_of(&mut cv), funds_of(&mut va)?, &mut |e| {
            events.push(&e)
        })
        .map_err(risk)?;
        atoms
    };
    // Return data after the event CPIs, which clear it.
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.collateral_vault.key(),
        &events,
    )?;
    anchor_lang::solana_program::program::set_return_data(&atoms.to_le_bytes());
    Ok(())
}

// ------------------------------------------------------------------------- allocate

#[event_cpi]
#[derive(Accounts)]
pub struct Allocate<'info> {
    #[account(mut)]
    pub owner: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump = vault_account.load()?.bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
    /// `participantId[owner]`, created on the first allocation.
    #[account(
        init_if_needed,
        payer = owner,
        space = 8 + TraderIndex::INIT_SPACE,
        seeds = [TRADER_SEED, core.market.key().as_ref(), owner.key().as_ref()],
        bump,
    )]
    pub trader_index: Box<Account<'info, TraderIndex>>,
    pub system_program: Program<'info, System>,
}

/// Grow the trader table by one row, the owner paying the extra rent (SD-06).
fn grow_table<'info>(
    table: &AccountLoader<'info, TraderTable>,
    payer: &Signer<'info>,
    system: &Program<'info, System>,
) -> Result<()> {
    let info = table.as_ref();
    let rows = table.load()?.rows;
    let new_len = table_bytes(rows.checked_add(1).ok_or(EngineError::BadCapacity)?);
    if info.data_len() != table_bytes(rows) {
        return err!(EngineError::BadAccount);
    }
    let need = Rent::get()?
        .minimum_balance(new_len)
        .saturating_sub(info.lamports());
    if need > 0 {
        system_program::transfer(
            CpiContext::new(
                system.key(),
                system_program::Transfer {
                    from: payer.to_account_info(),
                    to: info.clone(),
                },
            ),
            need,
        )?;
    }
    info.resize(new_len)?;
    table.load_mut()?.rows = rows.saturating_add(1);
    Ok(())
}

/// `CollateralVault.allocate(engine, atoms, false)`: free atoms into the market, then
/// `onAllocate` (which registers a first-time trader), then `Allocation`.
pub fn run_allocate(ctx: Context<Allocate>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let market = a.core.market.key();
    let id = a.trader_index.id;
    if id == 0 {
        grow_table(&a.core.traders, &a.owner, &a.system_program)?;
    } else if a.trader_index.owner != owner || a.trader_index.market != market {
        return err!(EngineError::BadAccount);
    }
    let mut va = a.vault_account.load_mut()?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_user(funds_of(&mut va)?);
    let row = run(&a.core, None, &mut host, &[(owner, id)], |e, _| {
        e.vault_allocate(&owner.to_bytes(), U256::from(atoms), false)?;
        Ok(e.row_of(&owner.to_bytes()))
    })?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    drop(va);
    if id == 0 {
        let row = row.ok_or(EngineError::BadAccount)?;
        let ti = &mut ctx.accounts.trader_index;
        ti.market = market;
        ti.owner = owner;
        ti.id = u32::try_from(row.saturating_add(1)).map_err(|_| EngineError::BadCapacity)?;
        ti.bump = ctx.bumps.trader_index;
    }
    emit_events(
        &ctx.accounts.event_authority.to_account_info(),
        &ctx.accounts.program.to_account_info(),
        market,
        &events,
    )
}

// ------------------------------------------------------------------------- allocate_reserve

#[event_cpi]
#[derive(Accounts)]
pub struct AllocateReserve<'info> {
    pub owner: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump = vault_account.load()?.bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
}

/// `CollateralVault.allocate(engine, atoms, true)`: free atoms into the market, then
/// `onReserveAllocate` (reserve shares), then `Allocation`.
pub fn run_allocate_reserve(ctx: Context<AllocateReserve>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let mut va = a.vault_account.load_mut()?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_user(funds_of(&mut va)?);
    run(&a.core, None, &mut host, &[], |e, _| {
        e.vault_allocate(&owner.to_bytes(), U256::from(atoms), true)
    })?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    drop(va);
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &events,
    )
}

// ------------------------------------------------------------------------- release

#[event_cpi]
#[derive(Accounts)]
pub struct Release<'info> {
    pub owner: Signer<'info>,
    pub core: MarketCore<'info>,
    #[account(
        mut,
        seeds = [VAULT_ACCOUNT_SEED, owner.key().as_ref()],
        bump = vault_account.load()?.bump,
    )]
    pub vault_account: AccountLoader<'info, VaultAccount>,
    #[account(
        seeds = [TRADER_SEED, core.market.key().as_ref(), owner.key().as_ref()],
        bump = trader_index.bump,
    )]
    pub trader_index: Box<Account<'info, TraderIndex>>,
}

/// `release(atoms)` by a trader: the engine's guarded release, then `CollateralVault.release`.
pub fn run_release(ctx: Context<Release>, atoms: u64) -> Result<()> {
    let a = &ctx.accounts;
    let owner = a.owner.key();
    let mut va = a.vault_account.load_mut()?;
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?
        .with_emitter(&ev_auth, a.core.market.key())
        .with_user(funds_of(&mut va)?);
    run(
        &a.core,
        None,
        &mut host,
        &[(owner, a.trader_index.id)],
        |e, _| e.release(&owner.to_bytes(), U256::from(atoms)),
    )?;
    let events = core::mem::take(&mut host.events);
    drop(host);
    drop(va);
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &events,
    )
}

// ------------------------------------------------------------------------- backstop_fund

/// `BackstopPool.fund(engine, atoms)`: only the backstop allocator; the atoms are earmarked to
/// one market irrevocably. They are not recognized cover (nothing in the engine draws them:
/// `RecoveryAccounting` is unreachable on EVM too, see `eros-risk::payout`).
#[derive(Accounts)]
pub struct BackstopFund<'info> {
    #[account(mut)]
    pub allocator: Signer<'info>,
    #[account(
        seeds = [GLOBAL_SEED],
        bump = global.bump,
        constraint = global.backstop_allocator == allocator.key() @ EngineError::Unauthorized,
    )]
    pub global: Box<Account<'info, Global>>,
    #[account(seeds = [MARKET_SEED, market.load()?.market_id.as_ref()], bump = market.load()?.bump)]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(
        init_if_needed,
        payer = allocator,
        space = BACKSTOP_LEDGER_SPACE,
        seeds = [BACKSTOP_SEED, market.key().as_ref()],
        bump,
    )]
    pub backstop_ledger: AccountLoader<'info, BackstopLedger>,
    /// The pool's token authority (`address(this)` of `BackstopPool`); holds no data.
    /// CHECK: only its PDA address is used, as the token account's authority.
    #[account(seeds = [BACKSTOP_SEED], bump)]
    pub backstop: UncheckedAccount<'info>,
    #[account(
        init_if_needed,
        payer = allocator,
        seeds = [BACKSTOP_SEED, VAULT_TOKEN_SEED],
        bump,
        token::mint = mint,
        token::authority = backstop,
        token::token_program = token_program,
    )]
    pub backstop_token: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = global.mint, token::authority = allocator)]
    pub allocator_token: Box<Account<'info, TokenAccount>>,
    #[account(address = global.mint @ EngineError::BadMint, mint::decimals = global.decimals)]
    pub mint: Box<Account<'info, anchor_spl::token::Mint>>,
    pub token_program: Program<'info, anchor_spl::token::Token>,
    pub system_program: Program<'info, System>,
}

pub fn run_backstop_fund(mut ctx: Context<BackstopFund>, atoms: u64) -> Result<()> {
    let bump = ctx.bumps.backstop_ledger;
    let a = &mut ctx.accounts;
    let before = a.backstop_token.amount;
    anchor_spl::token::transfer_checked(
        CpiContext::new(
            a.token_program.key(),
            anchor_spl::token::TransferChecked {
                from: a.allocator_token.to_account_info(),
                mint: a.mint.to_account_info(),
                to: a.backstop_token.to_account_info(),
                authority: a.allocator.to_account_info(),
            },
        ),
        atoms,
        a.global.decimals,
    )?;
    a.backstop_token.reload()?;
    if a.backstop_token.amount.checked_sub(before) != Some(atoms) {
        return err!(EngineError::TransferFailed);
    }
    let fresh = a.backstop_ledger.as_ref().try_borrow_data()?[..8] == [0u8; 8];
    let mut l = if fresh {
        let mut l = a.backstop_ledger.load_init()?;
        l.market = a.market.key();
        l.bump = bump;
        l
    } else {
        a.backstop_ledger.load_mut()?
    };
    let earmarked = U256::from_le_bytes(bytemuck::cast(l.earmarked_atoms))
        .checked_add(U256::from(atoms))
        .ok_or_else(|| risk(eros_risk::RiskError::Arith))?;
    l.earmarked_atoms = bytemuck::cast(earmarked.to_le_bytes());
    Ok(())
}
