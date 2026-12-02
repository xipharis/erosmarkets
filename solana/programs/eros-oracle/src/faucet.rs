//! TestUSDC's open, per-call capped mint. The testnet build alone exposes this instruction.
use crate::state::{OracleConfig, OracleError, ORACLE_SEED};
use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, MintTo, Token, TokenAccount};

pub const FAUCET_SEED: &[u8] = b"faucet";
#[constant]
pub const FAUCET_CAP: u64 = 100_000_000_000u64;

#[derive(Accounts)]
pub struct Faucet<'info> {
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = usdc)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, mint::decimals = 6, mint::authority = faucet_authority)]
    pub usdc: Account<'info, Mint>,
    #[account(mut, token::mint = usdc)]
    pub destination: Account<'info, TokenAccount>,
    /// CHECK: SPL mint authority, derived and signed here.
    #[account(seeds = [FAUCET_SEED], bump)]
    pub faucet_authority: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token>,
}

pub fn run_faucet(ctx: Context<Faucet>, amount: u64) -> Result<()> {
    require!(amount <= FAUCET_CAP, OracleError::AboveFaucetCap);
    token::mint_to(
        CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            MintTo {
                mint: ctx.accounts.usdc.to_account_info(),
                to: ctx.accounts.destination.to_account_info(),
                authority: ctx.accounts.faucet_authority.to_account_info(),
            },
            &[&[FAUCET_SEED, &[ctx.bumps.faucet_authority]]],
        ),
        amount,
    )
}
