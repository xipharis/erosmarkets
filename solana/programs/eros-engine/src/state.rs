//! Account layouts and PDA seeds (MAPPING.md §2). Small accounts mirror an `eros-risk` Pod
//! struct field for field, so the program views them as that struct without copying; every
//! mirror has a compile-time size check. The large market accounts are keypair accounts created
//! by the client (`#[account(zero)]` on first use): an Anchor header, then the `eros-risk` /
//! `eros-book` storage at an 8-aligned offset.

use anchor_lang::prelude::*;
use core::mem::size_of;
use eros_risk::collateral::{UserFundsS, VaultS};
use eros_risk::state::{ObsStore, ReserveVaultS};
use eros_risk::{Market, TraderRow};

pub const GLOBAL_SEED: &[u8] = b"global";
pub const VAULT_SEED: &[u8] = b"collateral_vault";
pub const VAULT_TOKEN_SEED: &[u8] = b"token";
pub const VAULT_ACCOUNT_SEED: &[u8] = b"vault_account";
pub const MARKET_SEED: &[u8] = b"market";
pub const TRADER_SEED: &[u8] = b"trader";
pub const KEEPER_SEED: &[u8] = b"keeper";

/// Bytes of the `eros-risk` market state stored in `MarketAccount`.
pub const ENGINE_BYTES: usize = size_of::<Market>();

/// SD-05: the order slab holds at most this many orders (slot 0 is the null order).
pub const MAX_BOOK_CAPACITY: u32 = 16_384;
/// A book must hold at least this many slots when created.
pub const MIN_BOOK_CAPACITY: u32 = 64;
/// SD-03b: the book's bound on makers one taker examines, the EVM value (`_initBook(8)`). After
/// the CP06 CU optimisation a leveraged fill costs ≈ 104k CU: 8 fills with 8 halvings measure
/// 1,229,336 CU (owner, 2026-11-30: raised from 4 to 8).
#[cfg(not(feature = "bounds-probe"))]
pub const DEFAULT_MAX_FILLS: u8 = 8;
/// The EVM value, in measurement builds only (`bounds-probe`, never deployed).
#[cfg(feature = "bounds-probe")]
pub const DEFAULT_MAX_FILLS: u8 = 8;
/// SD-03a/SD-03e: on-chain bound on the taker-cap halvings per instruction, shared by every place
/// of a batch (EVM `MAX_HALVINGS = 64` per order). A halving costs ≈ 37k CU after the CP06
/// optimisation; `DEFAULT_MAX_FILLS` leveraged fills plus this many halvings measure 1,229,336
/// CU (owner, 2026-11-30: raised from 1 to 8). A request that finds no passing size within the
/// remaining budget is rejected.
#[cfg(not(feature = "bounds-probe"))]
pub const MAX_HALVINGS: u64 = 8;
/// The EVM value, in measurement builds only (`bounds-probe`, never deployed).
#[cfg(feature = "bounds-probe")]
pub const MAX_HALVINGS: u64 = 64;
/// SD-03c: on-chain bound on the makers one liquidation examines (EVM `MAX_EXAMINED = 64`, and
/// 8 through the production book). After the CP06 optimisation each examination that closes
/// costs ≈ 260k CU: 3 measure 1,176,912 CU, 4 exceed the limit (owner, 2026-11-30: 1 → 3).
#[cfg(not(feature = "bounds-probe"))]
pub const MAX_LIQ_EXAMINATIONS: u16 = 3;
/// The EVM value, in measurement builds only (`bounds-probe`, never deployed).
#[cfg(feature = "bounds-probe")]
pub const MAX_LIQ_EXAMINATIONS: u16 = 64;

/// SD-03d: rollover pages one `roll_pages` call runs (EVM `RolloverBatcher` allows 32). A page of
/// 32 participants with positions costs ≈ 274k CU after the CP06 optimisation: 4 pages measure
/// 1,112,742 CU (owner, 2026-11-30: 2 → 4).
#[cfg(not(feature = "bounds-probe"))]
pub const MAX_ROLL_PAGES: u8 = 4;
/// The EVM value, in measurement builds only (`bounds-probe`, never deployed).
#[cfg(feature = "bounds-probe")]
pub const MAX_ROLL_PAGES: u8 = 32;

pub const BACKSTOP_SEED: &[u8] = b"backstop";

/// `BackstopPool.earmarkedAtoms[engine]` / `spentAtoms[engine]` of one market, PDA
/// `["backstop", market]`. The atoms sit in the backstop token account (`["backstop", "token"]`,
/// owned by the `["backstop"]` PDA), outside the collateral vault's recognized custody.
#[account(zero_copy)]
#[repr(C)]
pub struct BackstopLedger {
    pub market: Pubkey,
    pub earmarked_atoms: u64,
    pub spent_atoms: u64,
    pub bump: u8,
    pub _pad: [u8; 7],
}
pub const BACKSTOP_LEDGER_SPACE: usize = 8 + size_of::<BackstopLedger>();

/// `MarketFactory` immutables and `CollateralVault.governor`.
#[account]
#[derive(InitSpace)]
pub struct Global {
    pub governance: Pubkey,
    /// The collateral mint (EVM `token`) and its decimals.
    pub mint: Pubkey,
    pub decimals: u8,
    pub treasury: Pubkey,
    /// Who may call `create_market`: the eros-oracle `registry_signer` PDA in a deployment.
    pub registry: Pubkey,
    /// Who may halt and settle: the eros-oracle `resolution_signer` PDA in a deployment.
    pub resolution_authority: Pubkey,
    pub backstop_allocator: Pubkey,
    /// SD-19 pricing profile of every market created here (`PricingProfile as u8`).
    pub pricing_profile: u8,
    /// SD-08 cluster tag of the signing domains (set at initialisation from the deployment
    /// manifest; never a constant in code).
    pub cluster_tag: [u8; 32],
    pub version: u32,
    pub bump: u8,
    pub vault_bump: u8,
    pub vault_token_bump: u8,
}

/// `CollateralVault`'s global ledger (`VaultS`).
#[account(zero_copy)]
#[repr(C)]
pub struct CollateralVault {
    pub recognized_atoms: [u64; 4],
    pub total_fee_escrow_q: [u64; 4],
}
const _: () = assert!(size_of::<CollateralVault>() == size_of::<VaultS>());

/// One owner's `freeAtoms` and `feeEscrowQ` (`UserFundsS`), PDA `["vault_account", owner]`.
#[account(zero_copy)]
#[repr(C)]
pub struct VaultAccount {
    pub owner: Pubkey,
    pub free_atoms: [u64; 4],
    pub fee_escrow_q: [u64; 4],
    pub bump: u8,
    pub _pad: [u8; 7],
}
/// Bytes of `VaultAccount` that are the `UserFundsS`.
pub const FUNDS_BYTES: usize = size_of::<UserFundsS>();
const _: () = assert!(FUNDS_BYTES == 96 && size_of::<VaultAccount>() == FUNDS_BYTES + 8);

/// `keeperQ[keeper]` of one market, PDA `["keeper", market, keeper]`.
#[account(zero_copy)]
#[repr(C)]
pub struct KeeperLedger {
    pub market: Pubkey,
    pub keeper: Pubkey,
    pub keeper_q: [u64; 4],
    pub bump: u8,
    pub _pad: [u8; 7],
}

/// `participantId[owner]`, PDA `["trader", market, owner]`, created on the first allocation.
#[account]
#[derive(InitSpace)]
pub struct TraderIndex {
    pub market: Pubkey,
    pub owner: Pubkey,
    /// Engine trader id (row + 1).
    pub id: u32,
    pub bump: u8,
}

/// Market lifecycle in the program layer.
pub const STATUS_CREATED: u8 = 0;
pub const STATUS_LIVE: u8 = 1;

/// One market, PDA `["market", market_id]`: identity, the addresses of its large accounts and
/// the `eros-risk` `Market` state.
#[account(zero_copy)]
#[repr(C)]
pub struct MarketAccount {
    pub market_id: [u8; 32],
    /// The listing hash `create_market` checked.
    pub listing_hash: [u8; 32],
    pub book: Pubkey,
    pub traders: Pubkey,
    pub observations: Pubkey,
    pub reserve: Pubkey,
    /// Who paid for `create_market`: only they may bind the large accounts.
    pub creator: Pubkey,
    pub book_capacity: u32,
    pub status: u8,
    pub bump: u8,
    pub _pad: [u8; 2],
    /// `eros_risk::Market`.
    pub engine: [u8; ENGINE_BYTES],
}
/// Offset of `engine` inside the account data (after the discriminator); 8-aligned.
pub const ENGINE_OFFSET: usize = 8 + 32 * 7 + 8;
const _: () = assert!(ENGINE_OFFSET.is_multiple_of(8));
const _: () = assert!(size_of::<MarketAccount>() == ENGINE_OFFSET - 8 + ENGINE_BYTES);
/// A PDA is created by CPI, which can allocate at most 10 KiB.
const _: () = assert!(8 + size_of::<MarketAccount>() <= 10_240);

/// Header of a market's order book; then `BookHeader`, the levels and the order slab.
#[account(zero_copy)]
#[repr(C)]
pub struct BookAccount {
    pub market: Pubkey,
    pub capacity: u32,
    pub _pad: u32,
}

/// Header of a market's trader table; then one `TraderRow` per registered trader (SD-06).
#[account(zero_copy)]
#[repr(C)]
pub struct TraderTable {
    pub market: Pubkey,
    pub rows: u32,
    pub _pad: u32,
}

/// Header of a market's observation rings (`ObsStore`, SD-07).
#[account(zero_copy)]
#[repr(C)]
pub struct ObservationStore {
    pub market: Pubkey,
    pub _pad: u64,
}

/// Header of a market's `ReserveVault` (holders and shares).
#[account(zero_copy)]
#[repr(C)]
pub struct ReserveVault {
    pub market: Pubkey,
    pub _pad: u64,
}

pub const HEADER_BYTES: usize = 8 + 40;

/// Account sizes (discriminator included) of the program-created accounts.
pub const COLLATERAL_VAULT_SPACE: usize = 8 + size_of::<CollateralVault>();
pub const VAULT_ACCOUNT_SPACE: usize = 8 + size_of::<VaultAccount>();
pub const KEEPER_LEDGER_SPACE: usize = 8 + size_of::<KeeperLedger>();
pub const MARKET_SPACE: usize = 8 + size_of::<MarketAccount>();
const _: () = assert!(
    size_of::<BookAccount>() == 40
        && size_of::<TraderTable>() == 40
        && size_of::<ObservationStore>() == 40
        && size_of::<ReserveVault>() == 40
);

pub const BOOK_FIXED_BYTES: usize = HEADER_BYTES
    + size_of::<eros_book::BookHeader>()
    + size_of::<[[eros_book::Level; 2]; eros_book::LEVELS]>();
pub const ORDER_BYTES: usize = size_of::<eros_book::Order>();
pub const ROW_BYTES: usize = size_of::<TraderRow>();
pub const OBS_BYTES: usize = HEADER_BYTES + size_of::<ObsStore>();
pub const RESERVE_BYTES: usize = HEADER_BYTES + size_of::<ReserveVaultS>();
const _: () = assert!(
    BOOK_FIXED_BYTES.is_multiple_of(8)
        && ROW_BYTES.is_multiple_of(8)
        && ORDER_BYTES.is_multiple_of(8)
);

/// Data length of a book with `capacity` order slots.
pub const fn book_bytes(capacity: u32) -> usize {
    BOOK_FIXED_BYTES.saturating_add((capacity as usize).saturating_mul(ORDER_BYTES))
}

/// Data length of a trader table with `rows` rows.
pub const fn table_bytes(rows: u32) -> usize {
    HEADER_BYTES.saturating_add((rows as usize).saturating_mul(ROW_BYTES))
}
