//! Checked OpenBook v2 account readers (SD-12, SD-37). All wire integers are little-endian.
use anchor_lang::prelude::{pubkey, Pubkey};
use bytemuck::{Pod, Zeroable};
mod book;
pub use book::{BookSummary, InvalidDepth};
#[cfg(not(target_os = "solana"))]
mod publisher;
#[cfg(not(target_os = "solana"))]
pub use publisher::{DexAccount, NativeBinding, Publication, Snapshot};
// Pinned upstream declare_id; the shared OpenBook test checks this constant against openbook-pin.json.
pub const ID: Pubkey = pubkey!("opnb2LAfJYbRMAHHvqjCwQxanZn7ReEHp1k81EohpZb");

/// OpenBook listing parameters for Eros's six-decimal native outcome markets.
pub const BASE_LOT_SIZE: i64 = 1_000;
pub const QUOTE_LOT_SIZE: i64 = 1;

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum DexError {
    BadAccount,
    BadBook,
    BadUnits,
    BadRules,
    PriceOutOfDomain,
    WrongIdentity,
    BadSourceTime,
    BackwardsSourceTime,
}

// First eight bytes of sha256("account:Market") and sha256("account:BookSide").
const MARKET_DISC: [u8; 8] = [219, 190, 213, 55, 0, 227, 198, 154];

fn account_body<T: Pod>(data: &[u8], discriminator: [u8; 8]) -> Result<&T, DexError> {
    let (prefix, body) = data.split_at_checked(8).ok_or(DexError::BadAccount)?;
    if prefix != discriminator {
        return Err(DexError::BadAccount);
    }
    bytemuck::try_from_bytes(body).map_err(|_| DexError::BadAccount)
}

// Pinned OpenBook Market. Byte-array fields retain its SBF layout at any host alignment.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct RawMarket {
    _bump: u8,
    base_decimals: u8,
    quote_decimals: u8,
    _padding_and_authority: [u8; 37],
    time_expiry: [u8; 8],
    _collect_fee_admin: [u8; 32],
    open_orders_admin: [u8; 32],
    consume_events_admin: [u8; 32],
    close_market_admin: [u8; 32],
    _name: [u8; 16],
    bids: [u8; 32],
    asks: [u8; 32],
    _event_heap: [u8; 32],
    oracle_a: [u8; 32],
    oracle_b: [u8; 32],
    _oracle_config: [u8; 88],
    quote_lot_size: [u8; 8],
    base_lot_size: [u8; 8],
    _sequence_and_registration: [u8; 16],
    maker_fee: [u8; 8],
    taker_fee: [u8; 8],
    _fees_and_volumes: [u8; 80],
    base_mint: [u8; 32],
    quote_mint: [u8; 32],
    _vaults_totals_and_reserved: [u8; 208],
}
const _: () = assert!(size_of::<RawMarket>() == 840);

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct MarketView {
    pub base_mint: Pubkey,
    pub quote_mint: Pubkey,
    pub bids: Pubkey,
    pub asks: Pubkey,
    pub base_decimals: u8,
    pub quote_decimals: u8,
    pub base_lot_size: i64,
    pub quote_lot_size: i64,
    pub maker_fee: i64,
    pub taker_fee: i64,
    pub open_orders_admin: Option<Pubkey>,
    pub consume_events_admin: Option<Pubkey>,
    pub close_market_admin: Option<Pubkey>,
    pub oracle_a: Option<Pubkey>,
    pub oracle_b: Option<Pubkey>,
    pub time_expiry: i64,
}

impl MarketView {
    /// The caller pins the account owner and address. Read only the needed header fields.
    pub fn read(data: &[u8]) -> Result<Self, DexError> {
        let m: &RawMarket = account_body(data, MARKET_DISC)?;
        let optional = |key| (key != [0; 32]).then(|| Pubkey::new_from_array(key));
        Ok(Self {
            base_mint: Pubkey::new_from_array(m.base_mint),
            quote_mint: Pubkey::new_from_array(m.quote_mint),
            bids: Pubkey::new_from_array(m.bids),
            asks: Pubkey::new_from_array(m.asks),
            base_decimals: m.base_decimals,
            quote_decimals: m.quote_decimals,
            base_lot_size: i64::from_le_bytes(m.base_lot_size),
            quote_lot_size: i64::from_le_bytes(m.quote_lot_size),
            maker_fee: i64::from_le_bytes(m.maker_fee),
            taker_fee: i64::from_le_bytes(m.taker_fee),
            open_orders_admin: optional(m.open_orders_admin),
            consume_events_admin: optional(m.consume_events_admin),
            close_market_admin: optional(m.close_market_admin),
            oracle_a: optional(m.oracle_a),
            oracle_b: optional(m.oracle_b),
            time_expiry: i64::from_le_bytes(m.time_expiry),
        })
    }

    /// OpenBook Market::is_expired uses a strict inequality; zero means no expiry.
    pub fn expired_at(&self, block_time: u64) -> bool {
        self.time_expiry != 0 && i128::from(self.time_expiry) < i128::from(block_time)
    }
}
