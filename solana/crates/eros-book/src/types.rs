//! Storage layout (zero-copy `Pod`), the hook seam (`IBookRiskHooks.sol`) and events.

use bytemuck::{Pod, Zeroable};
use eros_math::types::{AdmissionMode, RejectCode, Side, StepStatus};
use eros_math::U256;

pub const MIN_TICK: u16 = 1;
pub const MAX_TICK: u16 = 999;
/// Best-price lookups return this for an empty side; never a valid tick.
pub const NONE: u16 = 0;
pub const WORDS: usize = 16; // 16 x 64 bits cover ticks 1..=999 (bit = tick - 1)
pub const LEVELS: usize = 1000; // indexed by tick; index 0 unused
pub const ASK: usize = 0;
pub const BID: usize = 1;
pub const FLAG_BUY: u8 = 1;
pub const FLAG_REDUCE_ONLY: u8 = 2;
pub const FLAG_LIVE: u8 = 4;
pub const SLOT_BITS: u32 = 24;
pub const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
/// A slot whose generation reaches this is retired, so an id is never reissued.
pub const MAX_GEN: u8 = u8::MAX;
/// EVM `Level.size` is `uint96`; the same bound is enforced here.
pub const MAX_LEVEL_SIZE: u128 = (1 << 96) - 1;

/// One price level. `size` is a little-endian u128 split in two u64 words (no u128 alignment
/// hazards on SBF).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct Level {
    /// Oldest order slot; 0 = empty.
    pub head: u32,
    /// Newest order slot.
    pub tail: u32,
    pub size: [u64; 2],
}

impl Level {
    pub fn size(&self) -> u128 {
        u128::from(self.size[0]) | (u128::from(self.size[1]) << 64)
    }
    #[allow(clippy::cast_possible_truncation)] // splitting a u128 into its two words
    pub fn set_size(&mut self, v: u128) {
        self.size = [v as u64, (v >> 64) as u64];
    }
}

/// 88 bytes. While dead, `owner`/`tick`/`gen` are kept (a tombstone) and `next` links the free list.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct Order {
    pub owner: u32,
    pub next: u32,
    pub prev: u32,
    pub tick: u16,
    pub flags: u8,
    pub gen: u8,
    /// Remaining lots; 0 = dead.
    pub size: u64,
    /// Position version a reduce-only order was admitted against.
    pub reduce_version: u64,
    pub market_epoch: u64,
    pub account_epoch: u64,
    /// 0 = none; executable while `slot <= expiry_slot` (SD-01).
    pub expiry_slot: u64,
    /// Fee reservation attributable to the remaining lots (U256, little-endian words).
    pub fee_cap_q: [u64; 4],
}

impl Order {
    pub fn fee_cap(&self) -> U256 {
        U256::from_le_bytes(bytemuck::cast(self.fee_cap_q))
    }
    pub fn set_fee_cap(&mut self, v: U256) {
        self.fee_cap_q = bytemuck::cast(v.to_le_bytes());
    }
    pub fn is_buy(&self) -> bool {
        self.flags & FLAG_BUY != 0
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct BookHeader {
    pub initialized: u8,
    /// Bound on makers a taker may examine.
    pub max_fills: u8,
    pub _pad: [u8; 2],
    /// Top of the free-slot stack; 0 = none.
    pub free_head: u32,
    /// Slots in use, including the null slot 0.
    pub len: u32,
    pub _pad2: u32,
    /// `[ASK|BID][word]`: tick k -> word (k-1)/64, bit (k-1)%64.
    pub bits: [[u64; WORDS]; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum OrderKind {
    /// Match, rest the remainder.
    Limit = 0,
    /// Match, drop the remainder.
    Ioc = 1,
    /// Never match; rest or fail.
    PostOnly = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CancelReason {
    User = 0,
    /// Resting order hit by its own owner.
    SelfTrade = 1,
    /// Risk pruned the maker: stale epoch or failed readmission.
    FailedCheck = 2,
    /// Reduce-only maker exhausted its reducible size.
    Clipped = 3,
    /// Reached after its expiry slot.
    Expired = 4,
}

/// `Book.Place`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub kind: OrderKind,
    pub is_buy: bool,
    pub reduce_only: bool,
    pub tick: u16,
    pub size: u64,
    pub max_fills: u8,
    pub expiry_slot: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpochTag {
    pub market_order_epoch: u64,
    pub account_order_epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderView {
    pub slot: u32,
    pub generation: u8,
    pub owner: u32,
    pub side: Side,
    pub tick: u16,
    pub remaining_lots: u64,
    pub expiry_slot: u64,
    pub admitted_at: EpochTag,
    pub reduce_only: bool,
    pub reduce_version: u64,
    pub remaining_fee_cap_q: U256,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrderRequest {
    pub trader: u32,
    pub side: Side,
    pub kind: OrderKind,
    pub limit_tick: u16,
    pub requested_lots: u64,
    pub expiry_slot: u64,
    pub reduce_only: bool,
    /// Maximum examined makers.
    pub max_steps: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakerPermit {
    pub local_permit_id: u64,
    pub trader: u32,
    pub side: Side,
    pub limit_tick: u16,
    pub remaining_lots: u64,
    pub remaining_fee_cap_q: U256,
    pub reduce_version: u64,
    pub reduce_only: bool,
    pub mode: AdmissionMode,
}

impl TakerPermit {
    /// The empty permit risk hands back with a rejection.
    pub fn empty(
        trader: u32,
        side: Side,
        limit_tick: u16,
        reduce_only: bool,
        mode: AdmissionMode,
    ) -> Self {
        Self {
            local_permit_id: 0,
            trader,
            side,
            limit_tick,
            remaining_lots: 0,
            remaining_fee_cap_q: U256::ZERO,
            reduce_version: 0,
            reduce_only,
            mode,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepResult {
    pub status: StepStatus,
    pub reason: RejectCode,
    pub filled_lots: u64,
    pub notional_q: U256,
    pub maker_fee_q: U256,
    pub taker_fee_q: U256,
    pub maker_remaining_lots: u64,
    pub maker_post_fill_version: u64,
    pub remove_maker_remainder: bool,
}

impl StepResult {
    pub fn status_only(status: StepStatus) -> Self {
        Self {
            status,
            reason: RejectCode::None,
            filled_lots: 0,
            notional_q: U256::ZERO,
            maker_fee_q: U256::ZERO,
            taker_fee_q: U256::ZERO,
            maker_remaining_lots: 0,
            maker_post_fill_version: 0,
            remove_maker_remainder: false,
        }
    }
}

/// Book events (`Book.sol` events, same names and fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookEvent {
    MaxFillsSet {
        max_fills: u8,
    },
    OrderPlaced {
        id: u32,
        trader: u32,
        tick: u16,
        size: u64,
        flags: u8,
        expiry_slot: u64,
    },
    OrderCancelled {
        id: u32,
        size: u64,
        reason: CancelReason,
    },
    OrderRejected {
        trader: u32,
        reason: RejectCode,
    },
    AllOrdersCancelled {
        trader: u32,
        market_epoch: u64,
        account_epoch: u64,
    },
    Fill {
        maker_order: u32,
        maker: u32,
        taker: u32,
        tick: u16,
        size: u64,
        maker_fee_q: U256,
        taker_fee_q: U256,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookError<E> {
    MarketExists,
    NoMarket,
    NotLive,
    NotOwner,
    BookFull,
    BadTick,
    BadSize,
    BadMaxFills,
    PostOnlyCrosses,
    BadExpiry,
    BatchActionLimit,
    BatchStepLimit,
    /// Arithmetic the EVM would revert on (e.g. a hook overfilling a maker, level size > 2^96).
    Overflow,
    /// A risk hook failed.
    Risk(E),
}

/// The CP-BOOK seam (`IBookRiskHooks.sol`). `permit` is mutated in place, as Solidity's memory
/// struct is. The engine implements this; tests use a scripted double.
pub trait BookRiskHooks {
    /// Risk's per-action snapshot (opaque to the book).
    type Snap;
    type Error;
    fn begin_action(&mut self) -> Result<Self::Snap, Self::Error>;
    fn prepare_taker(
        &mut self,
        req: &OrderRequest,
        snap: &Self::Snap,
        mode: AdmissionMode,
    ) -> Result<(TakerPermit, RejectCode), Self::Error>;
    fn try_matched_fill(
        &mut self,
        snap: &Self::Snap,
        permit: &mut TakerPermit,
        maker: &OrderView,
        proposed_lots: u64,
    ) -> Result<StepResult, Self::Error>;
    /// Returns the record the resting order keeps: (epoch tag, reduce version, fee cap).
    fn convert_permit_to_rest(
        &mut self,
        snap: &Self::Snap,
        permit: &mut TakerPermit,
        lots: u64,
        expiry_slot: u64,
    ) -> Result<(EpochTag, u64, U256), Self::Error>;
    #[allow(clippy::too_many_arguments)] // mirrors `_riskOnUnrest`
    fn on_unrest(
        &mut self,
        snap: &Self::Snap,
        owner: u32,
        admitted_at: EpochTag,
        side: Side,
        tick: u16,
        removed_lots: u64,
        released_fee_cap_q: U256,
    ) -> Result<(), Self::Error>;
    fn cancel_all(&mut self, trader: u32) -> Result<EpochTag, Self::Error>;
    fn finish_taker(&mut self, snap: &Self::Snap, permit: &TakerPermit) -> Result<(), Self::Error>;
    /// Book events, in emission order.
    fn emit(&mut self, event: BookEvent);
}

// Account layout sizes (docs_port/CAPACITY.md §1): checked at compile time.
const _: () = assert!(core::mem::size_of::<Order>() == 88);
const _: () = assert!(core::mem::size_of::<Level>() == 24);
const _: () = assert!(core::mem::size_of::<BookHeader>() == 272);
const _: () = assert!(core::mem::size_of::<[[Level; 2]; LEVELS]>() == 48_000);
