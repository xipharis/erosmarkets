//! Scripted risk double: a line-for-line port of the hooks in `contracts/test/BookHarness.sol`.
//! It does not implement risk economics; it only scripts admissions, fills and reservations the
//! way the Solidity harness does, so the book can be compared on identical inputs.
#![allow(
    dead_code,
    clippy::arithmetic_side_effects,
    clippy::needless_range_loop
)]

use eros_book::*;
use eros_math::types::{AdmissionMode, RejectCode, Side, StepStatus};
use eros_math::U256;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MockError {
    TakerRejected,
    /// A checked subtraction the Solidity harness would revert on.
    Underflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Stage {
    #[default]
    Open,
    ReduceOnly,
    Halted,
}

#[derive(Clone, Default)]
pub struct MockRisk {
    pub position: HashMap<u32, i128>,
    pub reserved: HashMap<(u32, bool), u128>,
    pub account_epoch: HashMap<u32, u64>,
    pub fail_maker: HashMap<u32, bool>,
    pub stop_taker: bool,
    pub reject_taker: bool,
    pub stage: Stage,
    pub min_size: u64,
    pub rest_market_epoch: u64,
    pub rest_reduce_version: u64,
    pub rest_fee_cap: U256,
    pub events: Vec<BookEvent>,
}

impl MockRisk {
    fn tag(&self, trader: u32) -> EpochTag {
        EpochTag {
            market_order_epoch: self.rest_market_epoch,
            account_order_epoch: *self.account_epoch.get(&trader).unwrap_or(&0),
        }
    }
    fn current(&self, trader: u32, t: &EpochTag) -> bool {
        t.account_order_epoch == *self.account_epoch.get(&trader).unwrap_or(&0)
    }
    fn reducible(&self, trader: u32, is_buy: bool) -> u128 {
        let p = *self.position.get(&trader).unwrap_or(&0);
        if is_buy {
            if p < 0 {
                p.unsigned_abs()
            } else {
                0
            }
        } else if p > 0 {
            p.unsigned_abs()
        } else {
            0
        }
    }
    fn apply(&mut self, trader: u32, is_buy: bool, lots: u64) {
        let p = self.position.entry(trader).or_insert(0);
        *p += if is_buy {
            i128::from(lots)
        } else {
            -i128::from(lots)
        };
    }
    fn sub_reserved(&mut self, trader: u32, buy: bool, lots: u64) -> Result<(), MockError> {
        let r = self.reserved.entry((trader, buy)).or_insert(0);
        *r = r
            .checked_sub(u128::from(lots))
            .ok_or(MockError::Underflow)?;
        Ok(())
    }
}

impl BookRiskHooks for MockRisk {
    type Snap = ();
    type Error = MockError;

    fn begin_action(&mut self) -> Result<(), MockError> {
        Ok(())
    }

    fn prepare_taker(
        &mut self,
        req: &OrderRequest,
        _: &(),
        mode: AdmissionMode,
    ) -> Result<(TakerPermit, RejectCode), MockError> {
        let mut p = TakerPermit::empty(req.trader, req.side, req.limit_tick, req.reduce_only, mode);
        if self.stage == Stage::Halted {
            return Ok((p, RejectCode::Halted));
        }
        if self.stage == Stage::ReduceOnly && !req.reduce_only {
            return Ok((p, RejectCode::BadStage));
        }
        if req.requested_lots < self.min_size {
            return Ok((p, RejectCode::BelowMinSize));
        }
        let mut lots = u128::from(req.requested_lots);
        if req.reduce_only {
            let r = self.reducible(req.trader, req.side == Side::Buy);
            if r == 0 {
                return Ok((p, RejectCode::NoReduciblePosition));
            }
            lots = lots.min(r);
        }
        p.remaining_lots = u64::try_from(lots).map_err(|_| MockError::Underflow)?;
        Ok((p, RejectCode::None))
    }

    fn try_matched_fill(
        &mut self,
        _: &(),
        permit: &mut TakerPermit,
        maker: &OrderView,
        proposed: u64,
    ) -> Result<StepResult, MockError> {
        if self.stop_taker {
            return Ok(StepResult::status_only(StepStatus::StopTaker));
        }
        let maker_buys = maker.side == Side::Buy;
        let mut lots = proposed;
        if maker.reduce_only {
            let m = self.reducible(maker.owner, maker_buys);
            if m < u128::from(lots) {
                lots = u64::try_from(m).map_err(|_| MockError::Underflow)?;
            }
        }
        if *self.fail_maker.get(&maker.owner).unwrap_or(&false)
            || lots == 0
            || !self.current(maker.owner, &maker.admitted_at)
        {
            return Ok(StepResult::status_only(StepStatus::PruneMaker));
        }
        self.apply(maker.owner, maker_buys, lots);
        self.apply(permit.trader, !maker_buys, lots);
        self.sub_reserved(maker.owner, maker_buys, lots)?;
        permit.remaining_lots = permit
            .remaining_lots
            .checked_sub(lots)
            .ok_or(MockError::Underflow)?;
        let mut r = StepResult::status_only(StepStatus::Filled);
        r.filled_lots = lots;
        r.maker_remaining_lots = maker.remaining_lots - lots;
        r.maker_post_fill_version = maker.reduce_version;
        r.remove_maker_remainder = lots < proposed;
        Ok(r)
    }

    fn convert_permit_to_rest(
        &mut self,
        _: &(),
        permit: &mut TakerPermit,
        lots: u64,
        _expiry: u64,
    ) -> Result<(EpochTag, u64, U256), MockError> {
        permit.remaining_lots = permit
            .remaining_lots
            .checked_sub(lots)
            .ok_or(MockError::Underflow)?;
        *self
            .reserved
            .entry((permit.trader, permit.side == Side::Buy))
            .or_insert(0) += u128::from(lots);
        Ok((
            self.tag(permit.trader),
            self.rest_reduce_version,
            self.rest_fee_cap,
        ))
    }

    fn on_unrest(
        &mut self,
        _: &(),
        owner: u32,
        tag: EpochTag,
        side: Side,
        _tick: u16,
        lots: u64,
        _fee: U256,
    ) -> Result<(), MockError> {
        if self.current(owner, &tag) {
            self.sub_reserved(owner, side == Side::Buy, lots)?; // an old epoch is a no-op
        }
        Ok(())
    }

    fn cancel_all(&mut self, trader: u32) -> Result<EpochTag, MockError> {
        *self.account_epoch.entry(trader).or_insert(0) += 1;
        self.reserved.insert((trader, true), 0);
        self.reserved.insert((trader, false), 0);
        Ok(self.tag(trader))
    }

    fn finish_taker(&mut self, _: &(), _: &TakerPermit) -> Result<(), MockError> {
        if self.reject_taker {
            return Err(MockError::TakerRejected);
        }
        Ok(())
    }

    fn emit(&mut self, e: BookEvent) {
        self.events.push(e);
    }
}

/// Owned book storage for tests; `book()` lends the borrowed view the engine uses on-chain.
#[derive(Clone)]
pub struct BookBuf {
    pub hdr: BookHeader,
    pub levels: Box<[[Level; 2]; LEVELS]>,
    pub orders: Vec<Order>,
}

impl BookBuf {
    pub fn new(capacity: usize) -> Self {
        Self {
            hdr: BookHeader::default(),
            levels: Box::new([[Level::default(); 2]; LEVELS]),
            orders: vec![Order::default(); capacity],
        }
    }
    pub fn book(&mut self) -> Book<'_> {
        Book::new(&mut self.hdr, &mut self.levels, &mut self.orders)
    }
}

/// Structural invariants (`BookHarness.checkInvariants`): bitmap bit <=> non-empty level, head/tail
/// consistency, sizes sum to the level size, linked orders live and on the right tick/side,
/// doubly-linked list consistency, free list disjoint from live orders.
pub fn check_invariants(b: &BookBuf) {
    let len = b.hdr.len as usize;
    let mut linked = vec![false; len];
    for side in [ASK, BID] {
        for tick in 1..=999usize {
            let lv = b.levels[tick][side];
            let i = tick - 1;
            let bit = b.hdr.bits[side][i / 64] & (1 << (i % 64)) != 0;
            assert_eq!(
                bit,
                lv.head != 0,
                "bit != non-empty at side {side} tick {tick}"
            );
            assert_eq!(lv.head == 0, lv.tail == 0, "head/tail mismatch");
            let (mut sum, mut prev, mut s) = (0u128, 0u32, lv.head);
            while s != 0 {
                let o = b.orders[s as usize];
                assert!((s as usize) < len, "link out of range");
                assert!(!linked[s as usize], "order linked twice / cycle");
                linked[s as usize] = true;
                assert!(
                    o.flags & FLAG_LIVE != 0 && o.size != 0,
                    "dead or empty order linked"
                );
                assert_eq!(
                    (o.tick as usize, o.is_buy()),
                    (tick, side == BID),
                    "order on wrong level"
                );
                assert_eq!(o.prev, prev, "prev link broken");
                sum += u128::from(o.size);
                prev = s;
                s = o.next;
            }
            assert_eq!(lv.tail, prev, "tail is not the last order");
            assert_eq!(lv.size(), sum, "level size != sum of orders");
        }
    }
    for s in 1..len {
        let o = b.orders[s];
        assert_eq!(
            o.flags & FLAG_LIVE != 0,
            linked[s],
            "live flag disagrees with linkage at slot {s}"
        );
    }
    let mut f = b.hdr.free_head;
    let mut seen = 0;
    while f != 0 {
        assert!(!linked[f as usize], "free slot {f} is live");
        f = b.orders[f as usize].next;
        seen += 1;
        assert!(seen <= len, "free list cycle");
    }
}

pub fn line(e: &BookEvent) -> String {
    match *e {
        BookEvent::MaxFillsSet { max_fills } => format!("L|MaxFills|{max_fills}"),
        BookEvent::OrderPlaced {
            id,
            trader,
            tick,
            size,
            flags,
            expiry_slot,
        } => format!("L|Placed|{id}|{trader}|{tick}|{size}|{flags}|{expiry_slot}"),
        BookEvent::OrderCancelled { id, size, reason } => {
            format!("L|Cancelled|{id}|{size}|{}", reason as u8)
        }
        BookEvent::OrderRejected { trader, reason } => {
            format!("L|Rejected|{trader}|{}", reason as u8)
        }
        BookEvent::AllOrdersCancelled {
            trader,
            market_epoch,
            account_epoch,
        } => format!("L|AllCancelled|{trader}|{market_epoch}|{account_epoch}"),
        BookEvent::Fill {
            maker_order,
            maker,
            taker,
            tick,
            size,
            maker_fee_q,
            taker_fee_q,
        } => {
            format!(
                "L|Fill|{maker_order}|{maker}|{taker}|{tick}|{size}|{maker_fee_q}|{taker_fee_q}"
            )
        }
    }
}

pub fn err_name(e: &BookError<MockError>) -> &'static str {
    match e {
        BookError::NotLive => "NotLive",
        BookError::NotOwner => "NotOwner",
        BookError::BookFull => "BookFull",
        BookError::BadTick => "BadTick",
        BookError::BadSize => "BadSize",
        BookError::BadMaxFills => "BadMaxFills",
        BookError::PostOnlyCrosses => "PostOnlyCrosses",
        BookError::BadExpiry => "BadExpiry",
        BookError::BatchActionLimit => "BatchActionLimit",
        BookError::BatchStepLimit => "BatchStepLimit",
        BookError::Risk(MockError::TakerRejected) => "TakerRejected",
        _ => "Other",
    }
}
