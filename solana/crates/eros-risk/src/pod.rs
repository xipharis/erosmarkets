//! Zero-copy storage words. Wide integers are stored as little-endian `u64` words so every layout
//! is `Pod` with 8-byte alignment on both the host and SBF (no `u128` alignment differences).

use bytemuck::{Pod, Zeroable};
use eros_math::admission::OrderSums;
use eros_math::ledger::{Orders, Value};
use eros_math::{I256, U256};

/// An account key (Solana pubkey; EVM addresses are left-padded with zeros in tests).
pub type Addr = [u8; 32];
pub const ZERO_ADDR: Addr = [0; 32];

macro_rules! word {
    ($name:ident, $ty:ty, $n:literal, $bytes:literal) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Default, PartialEq, Eq, Pod, Zeroable)]
        pub struct $name(pub [u64; $n]);

        impl $name {
            #[inline]
            pub fn get(&self) -> $ty {
                <$ty>::from_le_bytes(bytemuck::cast::<[u64; $n], [u8; $bytes]>(self.0))
            }
            #[inline]
            pub fn set(&mut self, v: $ty) {
                self.0 = bytemuck::cast::<[u8; $bytes], [u64; $n]>(v.to_le_bytes());
            }
            #[inline]
            pub fn of(v: $ty) -> Self {
                let mut w = Self::default();
                w.set(v);
                w
            }
        }

        impl core::fmt::Debug for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Debug::fmt(&self.get(), f)
            }
        }
    };
}

word!(U256s, U256, 4, 32);
word!(I256s, I256, 4, 32);
word!(U128s, u128, 2, 16);
word!(I128s, i128, 2, 16);

/// `LedgerMath.Value`: position in lots (int128) and cash in Q (int256).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ValueS {
    pub lots: I128s,
    pub cash_q: I256s,
}

impl ValueS {
    pub fn get(&self) -> Value {
        Value {
            lots: self.lots.get(),
            cash_q: self.cash_q.get(),
        }
    }
    pub fn set(&mut self, v: Value) {
        self.lots.set(v.lots);
        self.cash_q.set(v.cash_q);
    }
}

/// `CoverageMath.Orders`: the account's order aggregates as stored by accounting.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct OrdersS {
    pub bid_lots: U128s,
    pub bid_value_q: U256s,
    pub ask_lots: U128s,
    pub ask_value_q: U256s,
    pub fee_cap_q: U256s,
}

impl OrdersS {
    pub fn get(&self) -> Orders {
        Orders {
            bid_lots: self.bid_lots.get(),
            bid_value_q: self.bid_value_q.get(),
            ask_lots: self.ask_lots.get(),
            ask_value_q: self.ask_value_q.get(),
            fee_cap_q: self.fee_cap_q.get(),
        }
    }
    pub fn set(&mut self, o: Orders) {
        self.bid_lots.set(o.bid_lots);
        self.bid_value_q.set(o.bid_value_q);
        self.ask_lots.set(o.ask_lots);
        self.ask_value_q.set(o.ask_value_q);
        self.fee_cap_q.set(o.fee_cap_q);
    }
}

/// `OrderAdmissionMath.OrderSums` (risk-side reservation aggregates with price extrema).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct SumsS {
    pub bid_lots: U128s,
    pub bid_value_q: U256s,
    pub ask_lots: U128s,
    pub ask_value_q: U256s,
    pub fee_cap_q: U256s,
    pub max_bid_tick: u16,
    pub min_ask_tick: u16,
    pub _pad: [u8; 4],
}

impl Default for SumsS {
    fn default() -> Self {
        let mut s = Self::zeroed();
        s.set(OrderSums::default());
        s
    }
}

impl SumsS {
    pub fn get(&self) -> OrderSums {
        OrderSums {
            bid_lots: self.bid_lots.get(),
            bid_value_q: self.bid_value_q.get(),
            ask_lots: self.ask_lots.get(),
            ask_value_q: self.ask_value_q.get(),
            fee_cap_q: self.fee_cap_q.get(),
            max_bid_tick: self.max_bid_tick,
            min_ask_tick: self.min_ask_tick,
        }
    }
    pub fn set(&mut self, s: OrderSums) {
        self.bid_lots.set(s.bid_lots);
        self.bid_value_q.set(s.bid_value_q);
        self.ask_lots.set(s.ask_lots);
        self.ask_value_q.set(s.ask_value_q);
        self.fee_cap_q.set(s.fee_cap_q);
        self.max_bid_tick = s.max_bid_tick;
        self.min_ask_tick = s.min_ask_tick;
    }
}

#[inline]
pub fn flag(b: bool) -> u8 {
    u8::from(b)
}

#[inline]
pub fn on(f: u8) -> bool {
    f != 0
}

/// Checked `usize` index arithmetic (the kernel's `Ck` covers the integer widths it uses).
pub trait UsizeCk: Sized {
    fn ck_add(self, rhs: usize) -> crate::error::R<usize>;
    fn ck_sub(self, rhs: usize) -> crate::error::R<usize>;
    fn ck_div(self, rhs: usize) -> crate::error::R<usize>;
    fn ck_mul(self, rhs: usize) -> crate::error::R<usize>;
    fn ck_rem(self, rhs: usize) -> crate::error::R<usize>;
}

impl UsizeCk for usize {
    fn ck_add(self, rhs: usize) -> crate::error::R<usize> {
        self.checked_add(rhs).ok_or(crate::error::RiskError::Arith)
    }
    fn ck_sub(self, rhs: usize) -> crate::error::R<usize> {
        self.checked_sub(rhs).ok_or(crate::error::RiskError::Arith)
    }
    fn ck_div(self, rhs: usize) -> crate::error::R<usize> {
        self.checked_div(rhs).ok_or(crate::error::RiskError::Arith)
    }
    fn ck_mul(self, rhs: usize) -> crate::error::R<usize> {
        self.checked_mul(rhs).ok_or(crate::error::RiskError::Arith)
    }
    fn ck_rem(self, rhs: usize) -> crate::error::R<usize> {
        self.checked_rem(rhs).ok_or(crate::error::RiskError::Arith)
    }
}
