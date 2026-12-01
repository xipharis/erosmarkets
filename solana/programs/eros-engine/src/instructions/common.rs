//! Account groups every market instruction validates, the engine runner and the SPL transfers.

use crate::generated::EngineError;
use crate::host::ProgramHost;
use crate::state::*;
use crate::views::*;
use anchor_lang::prelude::*;
use anchor_spl::token::{self, Mint, Token, TokenAccount, TransferChecked};
use eros_risk::{Engine, RiskError};

/// A live market and its trader table, observation store and reserve vault. Every address is
/// checked against the one the market recorded (`has_one`), the market against its PDA seeds.
#[derive(Accounts)]
pub struct MarketCore<'info> {
    #[account(
        mut,
        seeds = [MARKET_SEED, market.load()?.market_id.as_ref()],
        bump = market.load()?.bump,
        constraint = market.load()?.status == STATUS_LIVE @ EngineError::DeploymentFailed,
    )]
    pub market: AccountLoader<'info, MarketAccount>,
    #[account(mut, address = market.load()?.traders @ EngineError::BadAccount)]
    pub traders: AccountLoader<'info, TraderTable>,
    #[account(mut, address = market.load()?.observations @ EngineError::BadAccount)]
    pub observations: AccountLoader<'info, ObservationStore>,
    #[account(mut, address = market.load()?.reserve @ EngineError::BadAccount)]
    pub reserve: AccountLoader<'info, ReserveVault>,
}

/// The collateral vault ledger, its token account and the mint, as recorded in `Global`.
#[derive(Accounts)]
pub struct Custody<'info> {
    #[account(seeds = [GLOBAL_SEED], bump = global.bump)]
    pub global: Box<Account<'info, Global>>,
    #[account(mut, seeds = [VAULT_SEED], bump = global.vault_bump)]
    pub collateral_vault: AccountLoader<'info, CollateralVault>,
    #[account(
        mut,
        seeds = [VAULT_SEED, VAULT_TOKEN_SEED],
        bump = global.vault_token_bump,
        token::mint = global.mint,
        token::authority = collateral_vault,
    )]
    pub vault_token: Box<Account<'info, TokenAccount>>,
    #[account(address = global.mint @ EngineError::BadMint, mint::decimals = global.decimals)]
    pub mint: Box<Account<'info, Mint>>,
    pub token_program: Program<'info, Token>,
}

impl<'info> Custody<'info> {
    /// `_send`: `atoms` from the vault's token account to `to`, signed by the vault PDA.
    pub fn send(&self, to: &AccountInfo<'info>, atoms: u64) -> Result<()> {
        let bump = [self.global.vault_bump];
        let seeds: &[&[u8]] = &[VAULT_SEED, &bump];
        token::transfer_checked(
            CpiContext::new_with_signer(
                self.token_program.key(),
                TransferChecked {
                    from: self.vault_token.to_account_info(),
                    mint: self.mint.to_account_info(),
                    to: to.clone(),
                    authority: self.collateral_vault.to_account_info(),
                },
                &[seeds],
            ),
            atoms,
            self.global.decimals,
        )
    }

    /// `atoms` from `from` (owned by `owner`, who signed) into the vault's token account.
    pub fn receive(
        &self,
        from: &AccountInfo<'info>,
        owner: &AccountInfo<'info>,
        atoms: u64,
    ) -> Result<()> {
        token::transfer_checked(
            CpiContext::new(
                self.token_program.key(),
                TransferChecked {
                    from: from.clone(),
                    mint: self.mint.to_account_info(),
                    to: self.vault_token.to_account_info(),
                    authority: owner.clone(),
                },
            ),
            atoms,
            self.global.decimals,
        )
    }
}

/// Engine atoms as an SPL amount (an amount above u64 cannot exist in a token account).
pub fn amount(atoms: eros_math::U256) -> Result<u64> {
    u64::try_from(atoms).map_err(|_| crate::views::risk(RiskError::Arith))
}

/// Run `f` on the engine over `core` (and the book when given), with `hints` of registered
/// owners. Returns the engine result after the host's failure checks.
pub fn run<'info, 'h, 'x, T>(
    core: &MarketCore<'info>,
    book: Option<&AccountInfo<'info>>,
    host: &mut ProgramHost<'h, 'x>,
    hints: &[(Pubkey, u32)],
    f: impl FnOnce(
        &mut Engine<'_, ProgramHost<'h, 'x>>,
        Option<&mut eros_book::Book<'_>>,
    ) -> core::result::Result<T, RiskError>,
) -> Result<T> {
    let mut mk = core.market.load_mut()?;
    let m = engine_of(&mut mk)?;
    let mut td = core.traders.as_ref().try_borrow_mut_data()?;
    let mut od = core.observations.as_ref().try_borrow_mut_data()?;
    let mut rd = core.reserve.as_ref().try_borrow_mut_data()?;
    let rows = rows_of(&mut td)?;
    let obs = obs_of(&mut od)?;
    let rv = reserve_of(&mut rd)?;
    let mut bd = match book {
        Some(b) => Some(b.try_borrow_mut_data()?),
        None => None,
    };
    let mut parts = match bd.as_deref_mut() {
        Some(d) => Some(book_parts(d)?),
        None => None,
    };
    let out = {
        let mut e = Engine::new(m, rows, rv, obs, host);
        for (owner, id) in hints {
            if *id != 0 {
                e.hint_row(&owner.to_bytes(), id.saturating_sub(1));
            }
        }
        match parts.as_mut() {
            Some(p) => {
                let mut b = eros_book::Book::new(p.hdr, p.levels, p.orders);
                f(&mut e, Some(&mut b))
            }
            None => f(&mut e, None),
        }
    };
    finish(host, out)
}
