use super::{account_body, DexError, MarketView};
use bytemuck::{Pod, Zeroable};
use eros_math::num::{mul_div_up, Ck, MathError, WAD};
use eros_math::U256;

const BOOK_DISC: [u8; 8] = [72, 44, 225, 141, 178, 130, 97, 57];
const NODE_COUNT: usize = 1024;
// One 0.001-claim Eros lot in atoms of a six-decimal YES mint.
const ATOMS_PER_EROS_LOT: U256 = U256::new(1_000);

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Root {
    node: [u8; 4],
    leaf_count: [u8; 4],
}

// The pinned InnerNode and LeafNode share their tag and key offsets. The inner
// children occupy the first eight bytes of a leaf's 32-byte owner field.
#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Node {
    tag: u8,
    _owner_slot: u8,
    time_in_force: [u8; 2],
    _prefix_len: [u8; 4],
    key: [u8; 16],
    children: [[u8; 4]; 2],
    _owner_tail: [u8; 24],
    quantity: [u8; 8],
    timestamp: [u8; 8],
    _peg_limit_and_client_id: [u8; 16],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct BookSide {
    fixed: Root,
    pegged: Root,
    _reserved_roots_and_header: [u8; 288],
    side: u8,
    _padding: [u8; 3],
    bump_index: [u8; 4],
    free_list_len: [u8; 4],
    _free_head_and_reserved: [u8; 516],
    nodes: [Node; NODE_COUNT],
}
const _: () = assert!(size_of::<Node>() == 88 && size_of::<BookSide>() == 90_944);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidDepth {
    BelowSourceMinimum,
    InsufficientDepth,
    CrossedBook,
    ExcessiveSpread,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookSummary {
    pub best_bid_wad: Option<U256>,
    pub best_ask_wad: Option<U256>,
    pub impact_bid_wad: Option<U256>,
    pub impact_ask_wad: Option<U256>,
    pub price_wad: Option<U256>,
    pub bid_depth_lots: U256,
    pub ask_depth_lots: U256,
    pub reason: Option<InvalidDepth>,
}

impl From<MathError> for DexError {
    fn from(_: MathError) -> Self {
        Self::BadBook
    }
}

struct SideDepth {
    best: Option<U256>,
    impact: Option<U256>,
    lots: U256,
}

impl BookSide {
    /// Walk the fixed root in executable price order. A handle can visit each
    /// allocated slot once. Free nodes and unattached bytes supply no liquidity.
    fn measure(
        &self,
        ask: bool,
        block_time: u64,
        base_atoms: U256,
        price_unit_wad: U256,
        target: U256,
    ) -> Result<SideDepth, DexError> {
        let leaves = u32::from_le_bytes(self.fixed.leaf_count);
        let bump = u32::from_le_bytes(self.bump_index);
        let allocated = bump
            .checked_sub(u32::from_le_bytes(self.free_list_len))
            .ok_or(DexError::BadBook)?;
        let expected = leaves
            .checked_mul(2)
            .ok_or(DexError::BadBook)?
            .saturating_sub(1);
        // These native markets have no price oracles. Never publish partial depth
        // from an unsupported pegged tree. A full binary tree uses 2*leaves-1 slots.
        if self.side != u8::from(ask)
            || self.pegged.leaf_count != [0; 4]
            || usize::try_from(bump).map_or(true, |n| n > NODE_COUNT)
            || allocated != expected
        {
            return Err(DexError::BadBook);
        }
        let mut stack = Vec::new();
        if leaves != 0 {
            stack.push(u32::from_le_bytes(self.fixed.node));
        }
        let mut visited = [false; NODE_COUNT];
        let mut leaves_seen = 0u32;
        let mut previous = None;
        let mut best = None;
        let mut total = U256::ZERO;
        let mut weighted = U256::ZERO;
        let mut remaining = target;
        while let Some(handle) = stack.pop() {
            let index = usize::try_from(handle).map_err(|_| DexError::BadBook)?;
            if handle >= bump || std::mem::replace(&mut visited[index], true) {
                return Err(DexError::BadBook);
            }
            let node = &self.nodes[index];
            match node.tag {
                1 => {
                    let [left, right] = node.children.map(u32::from_le_bytes);
                    stack.extend(if ask { [right, left] } else { [left, right] });
                }
                2 => {
                    leaves_seen = leaves_seen.checked_add(1).ok_or(DexError::BadBook)?;
                    let key = u128::from_le_bytes(node.key);
                    if previous.is_some_and(|prev| if ask { key <= prev } else { key >= prev }) {
                        return Err(DexError::BadBook);
                    }
                    previous = Some(key);
                    let tif = u16::from_le_bytes(node.time_in_force);
                    if tif != 0 {
                        let expiry = u64::from_le_bytes(node.timestamp)
                            .checked_add(u64::from(tif))
                            .ok_or(DexError::BadBook)?;
                        // OpenBook LeafNode::is_expired includes the expiry second.
                        if block_time >= expiry {
                            continue;
                        }
                    }
                    let lots = u64::try_from(i64::from_le_bytes(node.quantity))
                        .map_err(|_| DexError::BadBook)?;
                    let price_lots = key >> 64;
                    if lots == 0 {
                        return Err(DexError::BadBook);
                    }
                    let price = U256::new(price_lots).ck_mul(price_unit_wad)?;
                    if price_lots > u128::from(i64::MAX.unsigned_abs())
                        || price == U256::ZERO
                        || price >= WAD
                    {
                        // SD-32: a permissionless leaf beyond the completed impact walk
                        // supplies neither price nor depth and cannot black out the index.
                        if remaining == U256::ZERO {
                            continue;
                        }
                        return Err(DexError::PriceOutOfDomain);
                    }
                    best.get_or_insert(price);
                    let atoms = U256::from(lots).ck_mul(base_atoms)?;
                    total = total.ck_add(atoms)?;
                    let take = remaining.min(atoms);
                    weighted = weighted.ck_add(price.ck_mul(take)?)?;
                    remaining = remaining.ck_sub(take)?;
                }
                _ => return Err(DexError::BadBook),
            }
        }
        if leaves_seen != leaves {
            return Err(DexError::BadBook);
        }
        let impact = if remaining != U256::ZERO {
            None
        } else if ask {
            Some(mul_div_up(weighted, U256::ONE, target)?)
        } else {
            Some(weighted.ck_div(target)?)
        };
        Ok(SideDepth {
            best,
            impact,
            lots: total.ck_div(ATOMS_PER_EROS_LOT)?,
        })
    }
}

impl MarketView {
    /// Decode the two entire account layouts without copying either slab. This
    /// structural summary can also inspect archival markets after their expiry.
    pub fn summarize(
        &self,
        bids: &[u8],
        asks: &[u8],
        block_time: u64,
        depth_n_lots: U256,
        max_spread_wad: U256,
    ) -> Result<BookSummary, DexError> {
        if depth_n_lots == U256::ZERO || max_spread_wad > WAD {
            return Err(DexError::BadRules);
        }
        if self.base_decimals != 6
            || self.quote_decimals != 6
            || self.base_lot_size <= 0
            || self.quote_lot_size <= 0
        {
            return Err(DexError::BadUnits);
        }
        let base_atoms = U256::from(self.base_lot_size.unsigned_abs());
        let quote_wad = U256::from(self.quote_lot_size.unsigned_abs()).ck_mul(WAD)?;
        if quote_wad.ck_rem(base_atoms)? != U256::ZERO {
            return Err(DexError::BadUnits);
        }
        let unit = quote_wad.ck_div(base_atoms)?;
        // The TS target has arbitrary precision. When it exceeds uint256, it
        // exceeds every possible side (at most 1024 × i64::MAX² base atoms).
        let target = depth_n_lots.saturating_mul(ATOMS_PER_EROS_LOT);
        let bid = account_body::<BookSide>(bids, BOOK_DISC)?
            .measure(false, block_time, base_atoms, unit, target)?;
        let ask = account_body::<BookSide>(asks, BOOK_DISC)?
            .measure(true, block_time, base_atoms, unit, target)?;
        use InvalidDepth::*;
        let (price_wad, reason) = match (bid.impact, ask.impact) {
            _ if target < base_atoms => (None, Some(BelowSourceMinimum)),
            (Some(b), Some(a)) if b > a || bid.best > ask.best => (None, Some(CrossedBook)),
            (Some(b), Some(a)) if a.ck_sub(b)? > max_spread_wad => (None, Some(ExcessiveSpread)),
            (Some(b), Some(a)) => (Some(a.ck_add(b)?.ck_div(U256::new(2))?), None),
            _ => (None, Some(InsufficientDepth)),
        };
        Ok(BookSummary {
            best_bid_wad: bid.best,
            best_ask_wad: ask.best,
            impact_bid_wad: bid.impact,
            impact_ask_wad: ask.impact,
            price_wad,
            bid_depth_lots: bid.lots,
            ask_depth_lots: ask.lots,
            reason,
        })
    }
}
