//! `MarketRegistry.createMarket` (CP07 piece 1c): the lister lists a market from its staged text
//! (SD-15). Rules 1-6 run in `eros-oracle-core` with the EVM codes; then the listing commits its
//! bond in the treasury (step 7), the engine market is created through CPI with the
//! `["registry_signer"]` PDA as the engine's registry (step 8), the market's core is stored
//! (step 9) and its resolution record opens (`initResolution`).

use crate::state::*;
use crate::treasury::*;
use anchor_lang::prelude::*;
use eros_oracle_core::types::{AiConfig, FeedSpec, Globals, MarketInput, UmaConfig};
use eros_oracle_core::{bond, feedspec, registry as rules};

pub const MARKET_CORE_SEED: &[u8] = b"market_core";
pub const RESOLUTION_SEED: &[u8] = b"resolution";
pub const GROUP_SEED: &[u8] = b"group";
pub const REGISTRY_SIGNER_SEED: &[u8] = b"registry_signer";
pub const RESOLUTION_SIGNER_SEED: &[u8] = b"resolution_signer";

/// `FeedSpec`, Borsh (strings are byte vectors).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct FeedSpecArgs {
    pub url_template: Vec<u8>,
    pub url_param: Vec<u8>,
    pub auth_ref: [u8; 32],
    pub final_path: Vec<u8>,
    pub final_value: Vec<u8>,
    pub value_path: Vec<u8>,
    pub value_type: u8,
    pub decimals: u8,
    pub op: u8,
    pub target: Vec<u8>,
    pub buffer_secs: u32,
    pub l1_timeout_secs: u32,
}

impl FeedSpecArgs {
    pub fn to_core(&self) -> FeedSpec {
        FeedSpec {
            url_template: self.url_template.clone(),
            url_param: self.url_param.clone(),
            auth_ref: self.auth_ref,
            final_path: self.final_path.clone(),
            final_value: self.final_value.clone(),
            value_path: self.value_path.clone(),
            value_type: self.value_type,
            decimals: self.decimals,
            op: self.op,
            target: self.target.clone(),
            buffer_secs: self.buffer_secs,
            l1_timeout_secs: self.l1_timeout_secs,
        }
    }
}

/// The variable-length part of `MarketInput`, Borsh-encoded into the staged `MarketText` (SD-15).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ListingText {
    pub question: Vec<u8>,
    pub rules: Vec<u8>,
    pub claim_template: Vec<u8>,
    pub allow_list: Vec<Vec<u8>>,
    pub feed: FeedSpecArgs,
}

/// `AIConfig` (the allow-list is in the text).
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq, InitSpace)]
pub struct AiConfigArgs {
    pub model_id_hashes: [[u8; 32]; 3],
    pub prompt_hash: [u8; 32],
    pub calibrator_hash: [u8; 32],
    pub category_id: [u8; 32],
    pub high_conf_bps: u16,
}

/// `UMAConfig` (the venue config; the claim template is in the text). Bonds in atoms.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq, InitSpace)]
pub struct VenueConfigArgs {
    pub bond_currency: Pubkey,
    pub min_bond: u64,
    pub bond_bps: u16,
    pub liveness_l1: u64,
    pub liveness_auto: u64,
    pub liveness_reviewed: u64,
}

/// The fixed-size part of `MarketInput`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ListingArgs {
    pub market_id: [u8; 32],
    pub window_start: u64,
    pub window_end: u64,
    pub tau: u64,
    pub group_id: [u8; 32],
    pub group_exclusive: bool,
    pub has_feed: bool,
    pub ai: AiConfigArgs,
    pub uma: VenueConfigArgs,
    pub l2_deadline_secs: u32,
    pub void_secs: u32,
    pub monitor: Pubkey,
    pub oi_cap_lots: u64,
    pub dry_run_hash: [u8; 32],
    pub ambiguity_log_hash: [u8; 32],
}

/// The whole listing pack, Borsh-encoded into the staged `MarketText` (SD-15): `MarketInput` and
/// the engine listing (EVM `createMarket(m, engineListing, …)` calldata). `create_market` takes
/// only the market id, the pack's keccak256 and the book capacity, so a partial or altered stage
/// lists nothing and the instruction stays small.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug)]
pub struct ListingPack {
    pub listing: Box<ListingArgs>,
    pub text: ListingText,
    pub engine: Box<eros_engine::instructions::factory::ListingArgs>,
}

/// `MarketCore` and the stored AI and venue configs, PDA `["market_core", market_id]`. The long
/// text (question, rules, claim template, allow-list, FeedSpec strings) stays in the consumed
/// `MarketText`.
#[account]
#[derive(InitSpace)]
pub struct MarketCore {
    pub market_id: [u8; 32],
    /// The eros-engine `Market` account.
    pub engine: Pubkey,
    /// The engine program it was listed through (`factory` at listing time).
    pub engine_program: Pubkey,
    pub listed_at: u64,
    pub window_start: u64,
    pub window_end: u64,
    pub tau: u64,
    pub group_id: [u8; 32],
    pub group_exclusive: bool,
    pub has_feed: bool,
    pub l2_deadline_secs: u32,
    pub void_secs: u32,
    pub retry_window_secs: u32,
    pub early_ttl_secs: u32,
    pub monitor: Pubkey,
    pub oi_cap_lots: u64,
    pub rules_hash: [u8; 32],
    pub spec_hash: [u8; 32],
    pub gate_hash: [u8; 32],
    pub text_hash: [u8; 32],
    pub buffer_secs: u32,
    pub l1_timeout_secs: u32,
    pub ai: AiConfigArgs,
    pub uma: VenueConfigArgs,
    pub bump: u8,
}

/// `Resolution`, the only mutable per-market record, PDA `["resolution", market_id]`. Opened by
/// `create_market` in state None; the lifecycle (piece 2b onwards) moves it.
#[account]
#[derive(InitSpace)]
pub struct Resolution {
    pub market_id: [u8; 32],
    pub state: u8,
    pub proposed: u8,
    pub path: u8,
    pub attempts: u8,
    pub rejected_mask: u8,
    pub outcome: u8,
    pub final_reason: u8,
    pub voided: bool,
    pub halted_at: u64,
    pub void_deadline: u64,
    pub l2_started_at: u64,
    pub retry_opens_at: u64,
    pub early_started_at: u64,
    pub last_request_at: u64,
    pub request_count: u32,
    pub trust_set_id: u32,
    pub globals_version: u32,
    pub oi_halt_lots: u64,
    pub evidence_hash: [u8; 32],
    pub value_hash: [u8; 32],
    pub assertion_id: [u8; 32],
    pub bond: u64,
    pub proposer: Pubkey,
    pub reward_atoms: u64,
    /// `_l1ObservableFrom[id]`: `tau + bufferSecs` for a feed market, else 0.
    pub l1_observable_from: u64,
    /// `_evidenceURI[id]`: the recorded proposal's evidence URI.
    #[max_len(256)]
    pub evidence_uri: Vec<u8>,
    pub bump: u8,
}

/// A market group: the registry's `{exists, exclusive}` and the oracle's `GroupState`, PDA
/// `["group", group_id]` (exists = the account exists).
#[account]
#[derive(InitSpace)]
pub struct Group {
    pub group_id: [u8; 32],
    pub exclusive: bool,
    pub yes_lock_holder: [u8; 32],
    pub final_yes: [u8; 32],
    pub bump: u8,
}

#[event]
pub struct MarketListed {
    pub market_id: [u8; 32],
    pub engine: Pubkey,
    pub tau: u64,
    pub has_feed: bool,
    pub group_id: [u8; 32],
    pub rules_hash: [u8; 32],
    pub spec_hash: [u8; 32],
    pub gate_hash: [u8; 32],
    pub venue_config_hash: [u8; 32],
    pub dry_run_hash: [u8; 32],
    pub ambiguity_log_hash: [u8; 32],
    pub text_hash: [u8; 32],
}

#[event]
pub struct ResolutionInitialized {
    pub market_id: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct CreateMarket<'info> {
    #[account(mut)]
    pub lister: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = lister @ OracleError::Unauthorized)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [GLOBALS_SEED, &config.globals_version.to_le_bytes()], bump)]
    pub globals: Box<Account<'info, GlobalsAccount>>,
    #[account(
        seeds = [TRUST_SET_SEED, &config.active_trust_set_id.to_le_bytes()],
        bump = trust_set.bump,
    )]
    pub trust_set: Box<Account<'info, TrustSet>>,
    /// The active set's venue configuration (its minimum bond, rule 6).
    #[account(
        seeds = [eros_venue::VENUE_SEED],
        bump = venue_config.bump,
        seeds::program = eros_venue::ID,
        constraint = trust_set.cfg.venue == eros_venue::ID @ OracleError::BadArgument,
    )]
    pub venue_config: Box<Account<'info, eros_venue::VenueConfig>>,
    #[account(
        mut,
        seeds = [MARKET_TEXT_SEED, market_id.as_ref()],
        bump,
        has_one = lister @ OracleError::Unauthorized,
    )]
    pub text: Box<Account<'info, MarketText>>,
    #[account(
        init,
        payer = lister,
        space = 8 + MarketCore::INIT_SPACE,
        seeds = [MARKET_CORE_SEED, market_id.as_ref()],
        bump,
    )]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(
        init,
        payer = lister,
        space = 8 + Resolution::INIT_SPACE,
        seeds = [RESOLUTION_SEED, market_id.as_ref()],
        bump,
    )]
    pub resolution: Box<Account<'info, Resolution>>,
    /// `["group", group_id]` when the market has a group (created by its first market, so the
    /// client marks it writable); the system program otherwise.
    /// CHECK: seeds, owner and contents are checked in the handler.
    pub group: UncheckedAccount<'info>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Box<Account<'info, Treasury>>,
    #[account(
        init,
        payer = lister,
        space = 8 + Commitment::INIT_SPACE,
        seeds = [COMMITMENT_SEED, market_id.as_ref()],
        bump,
    )]
    pub commitment: Box<Account<'info, Commitment>>,
    /// CHECK: the engine's registry, a PDA of this program that signs the engine CPI.
    #[account(seeds = [REGISTRY_SIGNER_SEED], bump)]
    pub registry_signer: UncheckedAccount<'info>,
    /// CHECK: the engine's `Global`; the engine checks it.
    pub engine_global: UncheckedAccount<'info>,
    /// CHECK: the engine `Market` PDA the engine creates.
    #[account(mut)]
    pub engine_market: UncheckedAccount<'info>,
    /// CHECK: `config.factory` (the eros-engine program).
    #[account(address = config.factory @ OracleError::NoFactory)]
    pub engine_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

/// Reset a listing whose engine market has not bound its large accounts (SD-23).
/// The shared Group is retained: a CREATED market cannot hold a resolution YES lock.
#[event_cpi]
#[derive(Accounts)]
#[instruction(market_id: [u8; 32])]
pub struct AbandonListing<'info> {
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(mut, seeds = [MARKET_CORE_SEED, market_id.as_ref()], bump = core.bump, close = rent_receiver)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, market_id.as_ref()], bump = resolution.bump, close = rent_receiver)]
    pub resolution: Box<Account<'info, Resolution>>,
    #[account(mut, seeds = [COMMITMENT_SEED, market_id.as_ref()], bump = commitment.bump, close = rent_receiver)]
    pub commitment: Account<'info, Commitment>,
    #[account(mut, seeds = [MARKET_TEXT_SEED, market_id.as_ref()], bump)]
    pub text: Account<'info, MarketText>,
    #[account(mut, seeds = [TREASURY_SEED], bump = treasury.bump)]
    pub treasury: Account<'info, Treasury>,
    /// CHECK: the engine registry PDA signs the close CPI.
    #[account(seeds = [REGISTRY_SIGNER_SEED], bump)]
    pub registry_signer: UncheckedAccount<'info>,
    /// CHECK: the engine checks its Global PDA.
    pub engine_global: UncheckedAccount<'info>,
    /// CHECK: bound at listing; the engine checks its owner, seeds, creator and CREATED status.
    #[account(mut, address = core.engine @ OracleError::BadArgument)]
    pub engine_market: UncheckedAccount<'info>,
    /// CHECK: the engine program recorded when this market was listed.
    #[account(address = core.engine_program @ OracleError::BadArgument)]
    pub engine_program: UncheckedAccount<'info>,
    /// CHECK: refund the lister who paid for these records and the engine market.
    #[account(mut, address = text.lister @ OracleError::Unauthorized)]
    pub rent_receiver: UncheckedAccount<'info>,
}

pub fn run_abandon_listing(mut ctx: Context<AbandonListing>, market_id: [u8; 32]) -> Result<()> {
    let a = &mut ctx.accounts;
    require_keys_eq!(
        a.engine_program.key(),
        eros_engine::ID,
        OracleError::BadArgument
    );
    let amount = a.commitment.amount;
    a.treasury.total_committed = a
        .treasury
        .total_committed
        .checked_sub(amount)
        .ok_or(OracleError::BadArgument)?;
    a.text.consumed = false;
    eros_engine::cpi::close_created_market(CpiContext::new_with_signer(
        a.engine_program.key(),
        eros_engine::cpi::accounts::CloseCreatedMarket {
            authority: a.registry_signer.to_account_info(),
            global: a.engine_global.to_account_info(),
            market: a.engine_market.to_account_info(),
            rent_receiver: a.rent_receiver.to_account_info(),
        },
        &[&[REGISTRY_SIGNER_SEED, &[ctx.bumps.registry_signer]]],
    ))?;
    emit_cpi!(crate::assertions::ListingReleased { market_id, amount });
    Ok(())
}

fn coded_err(name: &str, e: OracleError, code: u8) -> Error {
    coded(e, name, code)
}

/// Rule 3's auth-ref and rule 4's providers come as remaining accounts: the `AuthRef` PDA of the
/// feed's auth ref (feed markets with a non-zero one), then one `Provider` PDA per allow-list host
/// in order. A missing or foreign account reads as "not known" / "not allowed".
fn known_auth_ref(info: Option<&AccountInfo<'_>>, id: &[u8; 32]) -> bool {
    let Some(info) = info else { return false };
    let (want, _) = Pubkey::find_program_address(&[AUTH_REF_SEED, id], &crate::ID);
    if info.key() != want || info.owner != &crate::ID {
        return false;
    }
    let Ok(d) = info.try_borrow_data() else {
        return false;
    };
    AuthRef::try_deserialize(&mut &d[..]).is_ok_and(|a| a.known)
}

fn allowed_provider(info: Option<&AccountInfo<'_>>, host: &[u8]) -> bool {
    let Some(info) = info else { return false };
    let h = crate::keccak(&[host]);
    let (want, _) = Pubkey::find_program_address(&[PROVIDER_SEED, &h], &crate::ID);
    if info.key() != want || info.owner != &crate::ID {
        return false;
    }
    let Ok(d) = info.try_borrow_data() else {
        return false;
    };
    Provider::try_deserialize(&mut &d[..]).is_ok_and(|p| p.allowed && p.host_hash == h)
}

fn core_input(a: &ListingArgs, t: &ListingText) -> MarketInput {
    MarketInput {
        market_id: a.market_id,
        question: t.question.clone(),
        rules: t.rules.clone(),
        claim_template: t.claim_template.clone(),
        window_start: a.window_start,
        window_end: a.window_end,
        tau: a.tau,
        group_id: a.group_id,
        group_exclusive: a.group_exclusive,
        has_feed: a.has_feed,
        feed: t.feed.to_core(),
        allow_list: t.allow_list.clone(),
        ai: AiConfig {
            model_id_hashes: a.ai.model_id_hashes,
            prompt_hash: a.ai.prompt_hash,
            calibrator_hash: a.ai.calibrator_hash,
            category_id: a.ai.category_id,
            high_conf_bps: a.ai.high_conf_bps,
        },
        uma: UmaConfig {
            bond_currency: a.uma.bond_currency.to_bytes(),
            min_bond: u128::from(a.uma.min_bond),
            bond_bps: a.uma.bond_bps,
            liveness_l1: a.uma.liveness_l1,
            liveness_auto: a.uma.liveness_auto,
            liveness_reviewed: a.uma.liveness_reviewed,
        },
        l2_deadline_secs: a.l2_deadline_secs,
        void_secs: a.void_secs,
        monitor: a.monitor.to_bytes(),
        oi_cap_lots: u128::from(a.oi_cap_lots),
    }
}

/// The staged pack, whole and as hashed: `(pack, its keccak256)`.
#[inline(never)]
fn staged_pack(info: &AccountInfo<'_>, total: u32) -> Result<(Box<ListingPack>, [u8; 32])> {
    let d = info.try_borrow_data()?;
    let end = MARKET_TEXT_HEADER
        .checked_add(total as usize)
        .ok_or(OracleError::BadArgument)?;
    let bytes = d
        .get(MARKET_TEXT_HEADER..end)
        .ok_or(OracleError::TextIncomplete)?;
    let hash = crate::keccak(&[bytes]);
    let t = ListingPack::try_from_slice(bytes).map_err(|_| OracleError::TextIncomplete)?;
    Ok((Box::new(t), hash))
}

/// Step 1's group record: the first market of a group creates `["group", id]` with its
/// `exclusive` flag; later ones must match it (`GroupMismatch`).
fn record_group<'info>(
    a: &ListingArgs,
    group: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    system: &AccountInfo<'info>,
) -> Result<()> {
    if a.group_id == [0; 32] {
        if group.key() != System::id() {
            return err!(OracleError::BadArgument);
        }
        return Ok(());
    }
    let (want, bump) = Pubkey::find_program_address(&[GROUP_SEED, &a.group_id], &crate::ID);
    if group.key() != want {
        return err!(OracleError::BadArgument);
    }
    if group.owner == &crate::ID {
        let d = group.try_borrow_data()?;
        let g = Group::try_deserialize(&mut &d[..])?;
        if g.exclusive != a.group_exclusive {
            return err!(OracleError::GroupMismatch);
        }
        return Ok(());
    }
    crate::init_pda(
        payer,
        group,
        system,
        8 + Group::INIT_SPACE,
        &[GROUP_SEED, &a.group_id, &[bump]],
    )?;
    let g = Group {
        group_id: a.group_id,
        exclusive: a.group_exclusive,
        yes_lock_holder: [0; 32],
        final_yes: [0; 32],
        bump,
    };
    let mut d = group.try_borrow_mut_data()?;
    g.try_serialize(&mut &mut d[..])?;
    Ok(())
}

pub fn run_create_market<'info>(
    ctx: Context<'info, CreateMarket<'info>>,
    market_id: [u8; 32],
    text_hash: [u8; 32],
    book_capacity: u32,
) -> Result<()> {
    let now = u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| OracleError::BadArgument)?;
    // Rule 1: identity (a duplicate id meets the existing `market_core` and never gets here).
    if market_id == [0; 32] {
        return err!(OracleError::DuplicateMarket);
    }
    if ctx.accounts.config.active_trust_set_id == 0 {
        return err!(OracleError::NoActiveTrustSet);
    }
    if ctx.accounts.text.consumed {
        return err!(OracleError::TextConsumed);
    }
    let (pack, hash) = staged_pack(
        &ctx.accounts.text.to_account_info(),
        ctx.accounts.text.total_len,
    )?;
    if hash != text_hash || pack.listing.market_id != market_id {
        return err!(OracleError::TextIncomplete);
    }
    let a: &ListingArgs = &pack.listing;
    let text = &pack.text;
    record_group(
        a,
        &ctx.accounts.group.to_account_info(),
        &ctx.accounts.lister.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
    )?;
    let g: Globals = ctx.accounts.globals.globals.core();
    let m = core_input(a, text);
    let code = rules::times_code(&m, &g, now);
    if code != 0 {
        return Err(coded_err("BadTimes", OracleError::BadTimes, code));
    }
    let rest = ctx.remaining_accounts;
    let (auth_info, hosts) = if a.has_feed && m.feed.auth_ref != [0; 32] {
        (rest.first(), rest.get(1..).unwrap_or(&[]))
    } else {
        (None, rest)
    };
    let code = rules::feed_code(&m, &g, |id| known_auth_ref(auth_info, id));
    if code != 0 {
        return Err(coded_err("BadFeed", OracleError::BadFeed, code));
    }
    // Native listing adds exactly its event authority after the authenticated provider accounts.
    // Existing perp listing account order is unchanged.
    let native_event = if ctx.accounts.engine_program.key() == eros_native::ID {
        let providers = m.allow_list.len();
        require!(
            hosts.len() == providers.saturating_add(1),
            OracleError::BadArgument
        );
        let event = hosts.last().ok_or(OracleError::BadArgument)?;
        let expected = Pubkey::find_program_address(&[b"__event_authority"], &eros_native::ID).0;
        require_keys_eq!(*event.key, expected, OracleError::BadArgument);
        Some(event)
    } else {
        require_keys_eq!(
            ctx.accounts.engine_program.key(),
            eros_engine::ID,
            OracleError::NoFactory
        );
        None
    };
    // Host i of the allow-list is checked against remaining account i.
    let code = rules::allow_list_code(&m.allow_list, |h| {
        let i = m.allow_list.iter().position(|x| x.as_slice() == h);
        allowed_provider(i.and_then(|i| hosts.get(i)), h)
    });
    if code != 0 {
        return Err(coded_err("BadAllowList", OracleError::BadAllowList, code));
    }
    let code = rules::ai_code(&m.ai, &g);
    if code != 0 {
        return Err(coded_err("BadAIConfig", OracleError::BadAIConfig, code));
    }
    let venue_min = u128::from(ctx.accounts.venue_config.minimum_bond);
    let usdc = ctx.accounts.config.usdc.to_bytes();
    let code = rules::uma_code(&m, &g, venue_min, &usdc);
    if code != 0 {
        return Err(coded_err("BadUMAConfig", OracleError::BadUMAConfig, code));
    }

    // Step 7: the bond at the OI cap.
    let b = bond::bond_for(m.oi_cap_lots, &m.uma, venue_min).ok_or(OracleError::BadArgument)?;
    let b = u64::try_from(b).map_err(|_| OracleError::BadArgument)?;
    commit_listing(&mut ctx.accounts.treasury, &mut ctx.accounts.commitment, b)?;
    ctx.accounts.commitment.bump = ctx.bumps.commitment;
    let id = a.market_id;
    emit_cpi!(ListingCommitted {
        market_id: id,
        bond_at_cap: b
    });

    // Step 8: the engine market, with the registry's fields over the lister's.
    let spec_hash = if a.has_feed {
        feedspec::spec_hash(&m.feed, crate::keccak)
    } else {
        feedspec::spec_hash(&FeedSpec::default(), crate::keccak)
    };
    let rules_hash = rules::rules_hash(&m.rules, crate::keccak);
    let source_hash = rules::source_hash(&spec_hash, &m.allow_list, crate::keccak);
    let (resolution_signer, _) =
        Pubkey::find_program_address(&[RESOLUTION_SIGNER_SEED], &crate::ID);
    let mut l = (*pack.engine).clone();
    l.market_id = id;
    l.registry = ctx.accounts.registry_signer.key();
    l.resolution_authority = resolution_signer;
    l.monitor = a.monitor;
    l.scheduled_t = a.tau;
    l.listed_at = now;
    l.rules_hash = rules_hash;
    l.source_hash = source_hash;
    l.fallback_listed = 1;
    l.capture_grace_secs = eros_oracle_core::types::ENGINE_CAPTURE_GRACE_SECS;
    let mut fallback = [0u8; 32];
    fallback[..16]
        .copy_from_slice(&eros_oracle_core::types::ENGINE_FALLBACK_PRICE_WAD.to_le_bytes());
    l.fallback_price_wad = fallback;
    l.void_secs = u64::from(a.void_secs);
    let listing_hash = eros_engine::instructions::factory::listing_hash(&l.to_pod());
    let bump = ctx.bumps.registry_signer;
    if let Some(event_authority) = native_event {
        eros_native::cpi::create_spot_market(
            CpiContext::new_with_signer(
                eros_native::ID,
                eros_native::cpi::accounts::CreateSpotMarket {
                    payer: ctx.accounts.lister.to_account_info(),
                    registry: ctx.accounts.registry_signer.to_account_info(),
                    config: ctx.accounts.engine_global.to_account_info(),
                    anchor: ctx.accounts.engine_market.to_account_info(),
                    system_program: ctx.accounts.system_program.to_account_info(),
                    event_authority: event_authority.clone(),
                    program: ctx.accounts.engine_program.to_account_info(),
                },
                &[&[REGISTRY_SIGNER_SEED, &[bump]]],
            ),
            l,
            Vec::new(),
        )?;
    } else {
        eros_engine::cpi::create_market(
            CpiContext::new_with_signer(
                ctx.accounts.engine_program.key(),
                eros_engine::cpi::accounts::CreateMarket {
                    payer: ctx.accounts.lister.to_account_info(),
                    registry: ctx.accounts.registry_signer.to_account_info(),
                    global: ctx.accounts.engine_global.to_account_info(),
                    market: ctx.accounts.engine_market.to_account_info(),
                    system_program: ctx.accounts.system_program.to_account_info(),
                },
                &[&[REGISTRY_SIGNER_SEED, &[bump]]],
            ),
            l,
            listing_hash,
            book_capacity,
        )?;
    }

    // Step 9: the market's core; the text is consumed.
    let gate_hash = rules::gate_hash(&m.ai, crate::keccak);
    let c = &mut ctx.accounts.core;
    c.market_id = id;
    c.engine = ctx.accounts.engine_market.key();
    c.engine_program = ctx.accounts.engine_program.key();
    c.listed_at = now;
    c.window_start = a.window_start;
    c.window_end = a.window_end;
    c.tau = a.tau;
    c.group_id = a.group_id;
    c.group_exclusive = a.group_exclusive;
    c.has_feed = a.has_feed;
    c.l2_deadline_secs = a.l2_deadline_secs;
    c.void_secs = a.void_secs;
    c.retry_window_secs = g.retry_window_secs;
    c.early_ttl_secs = g.early_ttl_secs;
    c.monitor = a.monitor;
    c.oi_cap_lots = a.oi_cap_lots;
    c.rules_hash = rules_hash;
    c.spec_hash = spec_hash;
    c.gate_hash = gate_hash;
    c.text_hash = hash;
    c.buffer_secs = m.feed.buffer_secs;
    c.l1_timeout_secs = m.feed.l1_timeout_secs;
    c.ai = a.ai.clone();
    c.uma = a.uma.clone();
    c.bump = ctx.bumps.core;
    ctx.accounts.text.consumed = true;

    // `initResolution`: state None; a feed market's first valid Layer 1 time.
    let r = &mut ctx.accounts.resolution;
    r.market_id = id;
    r.l1_observable_from = if a.has_feed {
        a.tau
            .checked_add(u64::from(m.feed.buffer_secs))
            .ok_or(OracleError::BadArgument)?
    } else {
        0
    };
    r.bump = ctx.bumps.resolution;
    emit_cpi!(ResolutionInitialized { market_id: id });
    let venue_config_hash = crate::keccak(&[&borsh_bytes(&a.uma)?]);
    emit_cpi!(MarketListed {
        market_id: id,
        engine: ctx.accounts.engine_market.key(),
        tau: a.tau,
        has_feed: a.has_feed,
        group_id: a.group_id,
        rules_hash,
        spec_hash,
        gate_hash,
        venue_config_hash,
        dry_run_hash: a.dry_run_hash,
        ambiguity_log_hash: a.ambiguity_log_hash,
        text_hash: hash,
    });
    Ok(())
}

/// The Borsh encoding of `v`.
fn borsh_bytes<T: AnchorSerialize>(v: &T) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    v.serialize(&mut b).map_err(|_| OracleError::BadArgument)?;
    Ok(b)
}
