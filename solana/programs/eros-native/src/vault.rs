//! Complete sets backed by a separate, six-decimal collateral escrow.
use crate::{anchor::native_now, events, state::*, NativeError};
use anchor_lang::{prelude::*, Discriminator};
use anchor_spl::token::{self, Burn, Mint, MintTo, Token, TokenAccount, TransferChecked};
use eros_engine::state::{MarketAccount, MARKET_SEED, STATUS_LIVE};
use eros_math::{num::Ck, types::FinalOutcome, U256};
use eros_risk::Market;

#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct CreateOutcomeVault<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    pub governance: Signer<'info>,
    #[account(seeds = [CONFIG_SEED], bump = config.bump,
              has_one = governance @ NativeError::RiskUnauthorized, has_one = collateral @ NativeError::BadConfig)]
    pub config: Account<'info, NativeConfig>,
    #[account(init, payer = payer, space = 8 + OutcomeVault::INIT_SPACE, seeds = [VAULT_SEED, &market_id], bump)]
    pub vault: Box<Account<'info, OutcomeVault>>,
    #[account(mint::decimals = DECIMALS)]
    pub collateral: Box<Account<'info, Mint>>,
    #[account(init, payer = payer, seeds = [YES_SEED, &market_id], bump,
              mint::decimals = DECIMALS, mint::authority = vault, mint::token_program = token_program)]
    pub yes: Box<Account<'info, Mint>>,
    #[account(init, payer = payer, seeds = [NO_SEED, &market_id], bump,
              mint::decimals = DECIMALS, mint::authority = vault, mint::token_program = token_program)]
    pub no: Box<Account<'info, Mint>>,
    #[account(init, payer = payer, seeds = [ESCROW_SEED, &market_id], bump,
              token::mint = collateral, token::authority = vault, token::token_program = token_program)]
    pub escrow: Box<Account<'info, TokenAccount>>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

pub fn run_create_outcome_vault(
    ctx: Context<CreateOutcomeVault>,
    market_id: [u8; 32],
    rules_hash: [u8; 32],
    scheduled_t: u64,
    issuance_cap: [u8; 32],
) -> Result<()> {
    let cap = U256::from_le_bytes(issuance_cap);
    require!(
        market_id != [0; 32]
            && rules_hash != [0; 32]
            && scheduled_t > native_now()?
            && cap != U256::ZERO
            && cap <= U256::new(MAX_ISSUANCE_CAP),
        NativeError::BadConfig
    );
    let a = ctx.accounts;
    let v = &mut a.vault;
    v.market_id = market_id;
    v.registry = Pubkey::find_program_address(&[REGISTRY_SIGNER_SEED], &a.config.oracle_program).0;
    v.collateral = a.collateral.key();
    v.rules_hash = rules_hash;
    v.scheduled_t = scheduled_t;
    v.issuance_cap = issuance_cap;
    v.yes = a.yes.key();
    v.no = a.no.key();
    v.bump = ctx.bumps.vault;
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct BindMarket<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, NativeConfig>,
    #[account(mut, seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump,
              constraint = program.key() == crate::ID @ NativeError::BadAccount)]
    pub vault: Account<'info, OutcomeVault>,
    /// CHECK: canonical oracle PDA, verified owner, discriminator and typed prefix in the handler.
    #[account(seeds = [b"market_core", &vault.market_id], bump, seeds::program = config.oracle_program)]
    pub registry_core: UncheckedAccount<'info>,
    /// CHECK: registry-selected address; with_source validates owner, PDA and account layout.
    pub market: UncheckedAccount<'info>,
}

/// Serialized prefix of eros_oracle::listing::MarketCore, through rules_hash. A program crate
/// dependency here would form a CPI cycle. Keep the intervening fixed-width Borsh fields in order.
#[derive(AnchorDeserialize)]
pub struct CoreBinding {
    pub market_id: [u8; 32],
    pub engine: Pubkey,
    pub engine_program: Pubkey,
    _listed_at_and_window: [u64; 3],
    pub tau: u64,
    _group_id: [u8; 32],
    _group_exclusive: bool,
    _has_feed: bool,
    _deadlines: [u32; 4],
    _monitor: Pubkey,
    _oi_cap_lots: u64,
    pub rules_hash: [u8; 32],
}

enum Source<'a> {
    Perp(&'a MarketAccount, &'a Market),
    Spot(&'a SpotAnchor),
}

/// Borrows the engine's zero-copy state. Never copy the 9 KiB Market to the SBF stack.
fn with_source<T>(
    info: &AccountInfo,
    program: Pubkey,
    market_id: &[u8; 32],
    read: impl FnOnce(Source<'_>) -> Result<T>,
) -> Result<T> {
    require_keys_eq!(*info.owner, program, NativeError::BadAccount);
    let seed = if program == eros_engine::ID {
        MARKET_SEED
    } else if program == crate::ID {
        ANCHOR_SEED
    } else {
        return err!(NativeError::BadAccount);
    };
    require_keys_eq!(
        info.key(),
        Pubkey::find_program_address(&[seed, market_id], &program).0,
        NativeError::BadAccount
    );
    let data = info.try_borrow_data()?;
    if program == crate::ID {
        let anchor = SpotAnchor::try_deserialize(&mut data.as_ref())?;
        return read(Source::Spot(&anchor));
    }
    let body = data
        .strip_prefix(MarketAccount::DISCRIMINATOR)
        .ok_or(NativeError::BadAccount)?;
    let header =
        bytemuck::try_from_bytes::<MarketAccount>(body).map_err(|_| NativeError::BadAccount)?;
    // Only a LIVE engine is permanent: the oracle can abandon a CREATED engine and reuse its id.
    require!(
        header.market_id == *market_id && header.status == STATUS_LIVE,
        NativeError::BadAccount
    );
    let engine = bytemuck::try_from_bytes(&header.engine).map_err(|_| NativeError::BadAccount)?;
    read(Source::Perp(header, engine))
}

fn binding_field(field: u8, matches: bool) -> Result<()> {
    if !matches {
        msg!("BindingMismatch({})", field);
        return err!(NativeError::BindingMismatch);
    }
    Ok(())
}

pub fn run_bind_market(ctx: Context<BindMarket>) -> Result<Pubkey> {
    let a = &mut *ctx.accounts;
    let v = &mut a.vault;
    require!(v.engine == Pubkey::default(), NativeError::AlreadyBound);
    let oracle = a.config.oracle_program;
    let info = &a.registry_core;
    if info.owner == &System::id() && info.data_is_empty() {
        return err!(NativeError::NotListed);
    }
    require_keys_eq!(*info.owner, oracle, NativeError::BadAccount);
    let data = info.try_borrow_data()?;
    let digest = solana_sha256_hasher::hash(b"account:MarketCore").to_bytes();
    let mut prefix = data
        .strip_prefix(&digest[..8])
        .ok_or(NativeError::BadAccount)?;
    let core = CoreBinding::deserialize(&mut prefix).map_err(|_| NativeError::BadAccount)?;
    drop(data);
    require!(core.market_id == v.market_id, NativeError::BadAccount);
    require!(core.engine != Pubkey::default(), NativeError::NotListed);
    binding_field(1, core.tau == v.scheduled_t)?;
    binding_field(2, core.rules_hash == v.rules_hash)?;
    require_keys_eq!(a.market.key(), core.engine, NativeError::BadAccount);
    let (resolution_authority, listing_hash) =
        with_source(&a.market, core.engine_program, &v.market_id, |source| {
            let spot_listing;
            let (l, hash) = match source {
                Source::Perp(header, engine) => (&engine.cfg.listing, header.listing_hash),
                Source::Spot(anchor) => {
                    spot_listing = anchor.listing.to_pod();
                    (&spot_listing, anchor.listing_hash)
                }
            };
            binding_field(3, l.market_id == v.market_id)?;
            binding_field(4, l.token == v.collateral.to_bytes())?;
            binding_field(5, l.registry == v.registry.to_bytes())?;
            binding_field(6, l.scheduled_t == v.scheduled_t)?;
            binding_field(7, l.rules_hash == v.rules_hash)?;
            let authority = Pubkey::find_program_address(&[RESOLUTION_SIGNER_SEED], &oracle).0;
            binding_field(8, l.resolution_authority == authority.to_bytes())?;
            Ok((authority, hash))
        })?;
    v.engine = core.engine;
    v.engine_program = core.engine_program;
    emit_cpi!(events::Bound {
        engine: core.engine,
        resolution_authority,
        listing_hash
    });
    Ok(core.engine)
}

#[derive(Accounts)]
pub struct ReadIssuance<'info> {
    #[account(seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump)]
    pub vault: Account<'info, OutcomeVault>,
    /// CHECK: bound address; issuance_open reads only a validated source when still before T.
    #[account(address = vault.engine @ NativeError::BadAccount)]
    pub market: UncheckedAccount<'info>,
}

fn issuance_open(v: &OutcomeVault, market: &AccountInfo) -> Result<bool> {
    if v.engine == Pubkey::default() || v.resolved || native_now()? >= v.scheduled_t {
        return Ok(false);
    }
    with_source(market, v.engine_program, &v.market_id, |source| {
        Ok(match source {
            Source::Perp(_, engine) => engine.res.halted == 0,
            Source::Spot(anchor) => !anchor.halted,
        })
    })
}

pub fn run_view_issuance_open(ctx: Context<ReadIssuance>) -> Result<bool> {
    issuance_open(&ctx.accounts.vault, &ctx.accounts.market)
}

#[event_cpi]
#[derive(Accounts)]
pub struct SplitSets<'info> {
    pub owner: Signer<'info>,
    #[account(mut, seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump,
              constraint = program.key() == crate::ID @ NativeError::BadAccount,
              has_one = collateral, has_one = yes, has_one = no)]
    pub vault: Box<Account<'info, OutcomeVault>>,
    #[account(mint::decimals = DECIMALS)]
    pub collateral: Box<Account<'info, Mint>>,
    #[account(mut, mint::decimals = DECIMALS, mint::authority = vault)]
    pub yes: Box<Account<'info, Mint>>,
    #[account(mut, mint::decimals = DECIMALS, mint::authority = vault)]
    pub no: Box<Account<'info, Mint>>,
    #[account(mut, seeds = [ESCROW_SEED, &vault.market_id], bump, token::mint = collateral, token::authority = vault)]
    pub escrow: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = collateral, token::authority = owner)]
    pub collateral_from: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = yes)]
    pub yes_to: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = no, token::authority = yes_to.owner)]
    pub no_to: Box<Account<'info, TokenAccount>>,
    /// CHECK: bound address; issuance_open checks the source's layout and halt.
    #[account(address = vault.engine @ NativeError::BadAccount)]
    pub market: UncheckedAccount<'info>,
    pub token_program: Program<'info, Token>,
}

pub fn run_split(ctx: Context<SplitSets>, atoms: u64) -> Result<()> {
    let a = &mut *ctx.accounts;
    require!(atoms != 0, NativeError::ZeroAmount);
    require!(
        issuance_open(&a.vault, &a.market)?,
        NativeError::IssuanceClosed
    );
    let amount = U256::from(atoms);
    let sets = U256::from_le_bytes(a.vault.outstanding_sets)
        .checked_add(amount)
        .ok_or(NativeError::ArithmeticOverflow)?;
    require!(
        sets <= U256::from_le_bytes(a.vault.issuance_cap),
        NativeError::CapExceeded
    );
    token::transfer_checked(
        CpiContext::new(
            a.token_program.key(),
            TransferChecked {
                from: a.collateral_from.to_account_info(),
                mint: a.collateral.to_account_info(),
                to: a.escrow.to_account_info(),
                authority: a.owner.to_account_info(),
            },
        ),
        atoms,
        DECIMALS,
    )?;
    let seeds: &[&[u8]] = &[VAULT_SEED, &a.vault.market_id, &[a.vault.bump]];
    for (mint, to) in [(&a.yes, &a.yes_to), (&a.no, &a.no_to)] {
        token::mint_to(
            CpiContext::new_with_signer(
                a.token_program.key(),
                MintTo {
                    mint: mint.to_account_info(),
                    to: to.to_account_info(),
                    authority: a.vault.to_account_info(),
                },
                &[seeds],
            ),
            atoms,
        )?;
    }
    a.vault.outstanding_sets = sets.to_le_bytes();
    let event = events::Split {
        payer: a.owner.key(),
        receiver: a.yes_to.owner,
        atoms: amount.to_le_bytes(),
    };
    emit_cpi!(event);
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct BurnSets<'info> {
    pub owner: Signer<'info>,
    #[account(mut, seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump,
              constraint = program.key() == crate::ID @ NativeError::BadAccount,
              has_one = collateral, has_one = yes, has_one = no)]
    pub vault: Box<Account<'info, OutcomeVault>>,
    #[account(mint::decimals = DECIMALS)]
    pub collateral: Box<Account<'info, Mint>>,
    #[account(mut, mint::decimals = DECIMALS)]
    pub yes: Box<Account<'info, Mint>>,
    #[account(mut, mint::decimals = DECIMALS)]
    pub no: Box<Account<'info, Mint>>,
    #[account(mut, seeds = [ESCROW_SEED, &vault.market_id], bump, token::mint = collateral, token::authority = vault)]
    pub escrow: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = yes, token::authority = owner)]
    pub yes_from: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = no, token::authority = owner)]
    pub no_from: Box<Account<'info, TokenAccount>>,
    #[account(mut, token::mint = collateral)]
    pub collateral_to: Box<Account<'info, TokenAccount>>,
    pub token_program: Program<'info, Token>,
}

impl BurnSets<'_> {
    fn burn_and_pay(&self, yes: u64, no: u64, paid: u64) -> Result<()> {
        for (mint, from, atoms) in [
            (&self.yes, &self.yes_from, yes),
            (&self.no, &self.no_from, no),
        ] {
            if atoms != 0 {
                token::burn(
                    CpiContext::new(
                        self.token_program.key(),
                        Burn {
                            mint: mint.to_account_info(),
                            from: from.to_account_info(),
                            authority: self.owner.to_account_info(),
                        },
                    ),
                    atoms,
                )?;
            }
        }
        if paid != 0 {
            let seeds: &[&[u8]] = &[VAULT_SEED, &self.vault.market_id, &[self.vault.bump]];
            token::transfer_checked(
                CpiContext::new_with_signer(
                    self.token_program.key(),
                    TransferChecked {
                        from: self.escrow.to_account_info(),
                        mint: self.collateral.to_account_info(),
                        to: self.collateral_to.to_account_info(),
                        authority: self.vault.to_account_info(),
                    },
                    &[seeds],
                ),
                paid,
                DECIMALS,
            )?;
        }
        Ok(())
    }
}

pub fn run_merge(ctx: Context<BurnSets>, atoms: u64) -> Result<()> {
    let a = &mut *ctx.accounts;
    require!(atoms != 0, NativeError::ZeroAmount);
    require!(a.vault.engine != Pubkey::default(), NativeError::NotBound);
    require!(!a.vault.resolved, NativeError::Resolved);
    a.burn_and_pay(atoms, atoms, atoms)?;
    let amount = U256::from(atoms);
    a.vault.outstanding_sets = U256::from_le_bytes(a.vault.outstanding_sets)
        .checked_sub(amount)
        .ok_or(NativeError::ArithmeticOverflow)?
        .to_le_bytes();
    let event = events::Merged {
        owner: a.owner.key(),
        receiver: a.collateral_to.owner,
        atoms: amount.to_le_bytes(),
    };
    emit_cpi!(event);
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct SyncResolution<'info> {
    #[account(mut, seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump,
              constraint = program.key() == crate::ID @ NativeError::BadAccount)]
    pub vault: Account<'info, OutcomeVault>,
    /// CHECK: bound address; with_source reads its authenticated finality/price.
    #[account(address = vault.engine @ NativeError::BadAccount)]
    pub market: UncheckedAccount<'info>,
}

pub fn run_sync_resolution(ctx: Context<SyncResolution>) -> Result<[u8; 32]> {
    let v = &mut ctx.accounts.vault;
    if v.resolved {
        return Ok(v.payout_yes_wad);
    }
    require!(v.engine != Pubkey::default(), NativeError::NotBound);
    let (outcome, price, snapshot) = with_source(
        &ctx.accounts.market,
        v.engine_program,
        &v.market_id,
        |source| {
            let (outcome, invalid_price, snapshot) = match source {
                Source::Perp(_, engine) => {
                    let r = &engine.res;
                    (
                        r.final_outcome,
                        (r.invalid_captured != 0).then(|| r.invalid_price_wad.get()),
                        r.snapshot_id,
                    )
                }
                Source::Spot(a) => (
                    a.final_outcome,
                    Some(U256::from(INVALID_PRICE_WAD)),
                    a.snapshot_id,
                ),
            };
            let price = match outcome {
                o if o == FinalOutcome::Yes as u8 => U256::from(WAD),
                o if o == FinalOutcome::No as u8 => U256::ZERO,
                o if o == FinalOutcome::Invalid as u8 => {
                    let p = invalid_price.ok_or(NativeError::InvalidPricePending)?;
                    require!(p <= U256::from(WAD), NativeError::BadSettlementPrice);
                    p
                }
                _ => return err!(NativeError::FinalityNotAccepted),
            };
            Ok((outcome, price.to_le_bytes(), snapshot))
        },
    )?;
    v.resolved = true;
    v.final_outcome = outcome;
    v.payout_yes_wad = price;
    emit_cpi!(events::ResolutionSynced {
        outcome,
        payout_yes_wad: price,
        snapshot_id: snapshot,
        outstanding_sets: v.outstanding_sets,
    });
    Ok(price)
}

#[derive(Accounts)]
pub struct ReadVault<'info> {
    #[account(seeds = [VAULT_SEED, &vault.market_id], bump = vault.bump)]
    pub vault: Account<'info, OutcomeVault>,
}

fn redeem_value(v: &OutcomeVault, yes: U256, no: U256) -> Result<U256> {
    require!(v.resolved, NativeError::NotResolved);
    let wad = U256::from(WAD);
    let p = U256::from_le_bytes(v.payout_yes_wad);
    let value = || -> eros_math::Res<U256> {
        let y = yes.ck_mul(p)?;
        let n = no.ck_mul(wad.ck_sub(p)?)?;
        y.ck_add(n)?.ck_div(wad)
    };
    value().map_err(|_| error!(NativeError::ArithmeticOverflow))
}

pub fn run_view_redeem_value(
    ctx: Context<ReadVault>,
    yes_atoms: [u8; 32],
    no_atoms: [u8; 32],
) -> Result<[u8; 32]> {
    Ok(redeem_value(
        &ctx.accounts.vault,
        U256::from_le_bytes(yes_atoms),
        U256::from_le_bytes(no_atoms),
    )?
    .to_le_bytes())
}

pub fn run_redeem(ctx: Context<BurnSets>, yes_atoms: u64, no_atoms: u64) -> Result<u64> {
    let a = &mut *ctx.accounts;
    require!(yes_atoms != 0 || no_atoms != 0, NativeError::ZeroAmount);
    let yes = U256::from(yes_atoms);
    let no = U256::from(no_atoms);
    let value = redeem_value(&a.vault, yes, no)?;
    let paid = u64::try_from(value).map_err(|_| NativeError::ArithmeticOverflow)?;
    a.burn_and_pay(yes_atoms, no_atoms, paid)?;
    a.vault.total_redeemed_atoms = U256::from_le_bytes(a.vault.total_redeemed_atoms)
        .checked_add(value)
        .ok_or(NativeError::ArithmeticOverflow)?
        .to_le_bytes();
    let event = events::Redeemed {
        owner: a.owner.key(),
        receiver: a.collateral_to.owner,
        yes_atoms: yes.to_le_bytes(),
        no_atoms: no.to_le_bytes(),
        paid: value.to_le_bytes(),
    };
    emit_cpi!(event);
    Ok(paid)
}
