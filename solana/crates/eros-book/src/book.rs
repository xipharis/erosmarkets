//! `Book.sol` behaviour over borrowed storage (a heap buffer in tests, a zero-copy account on-chain).

use crate::types::*;
use eros_math::types::{AdmissionMode, Side, StepStatus};
use eros_math::U256;

type R<T, E> = Result<T, BookError<E>>;

/// The book's storage: header (incl. bitmaps), levels and the order slab. `orders.len()` is the
/// slab capacity; slot 0 is the null order.
pub struct Book<'a> {
    pub hdr: &'a mut BookHeader,
    pub levels: &'a mut [[Level; 2]; LEVELS],
    pub orders: &'a mut [Order],
}

fn side_idx(buy: bool) -> usize {
    if buy {
        BID
    } else {
        ASK
    }
}

fn id_of(s: u32, gen: u8) -> u32 {
    (u32::from(gen) << SLOT_BITS) | s
}

fn slot(s: u32) -> usize {
    s as usize
}

impl<'a> Book<'a> {
    pub fn new(
        hdr: &'a mut BookHeader,
        levels: &'a mut [[Level; 2]; LEVELS],
        orders: &'a mut [Order],
    ) -> Self {
        Self {
            hdr,
            levels,
            orders,
        }
    }

    // ------------------------------------------------------------------ setup

    /// `_initBook`: opens the book. `max_fills` bounds the makers one taker may examine.
    pub fn init<H: BookRiskHooks>(&mut self, max_fills: u8, h: &mut H) -> R<(), H::Error> {
        if self.hdr.initialized != 0 {
            return Err(BookError::MarketExists);
        }
        if self.orders.is_empty() {
            return Err(BookError::BookFull);
        }
        self.hdr.initialized = 1;
        self.hdr.len = 1; // slot 0 is the null order
        self.set_max_fills(max_fills, h)
    }

    /// `_setMaxFills`: the owning module authorises the caller.
    pub fn set_max_fills<H: BookRiskHooks>(&mut self, max_fills: u8, h: &mut H) -> R<(), H::Error> {
        self.open()?;
        if max_fills == 0 {
            return Err(BookError::BadMaxFills);
        }
        self.hdr.max_fills = max_fills;
        h.emit(BookEvent::MaxFillsSet { max_fills });
        Ok(())
    }

    fn open<E>(&self) -> R<(), E> {
        if self.hdr.initialized == 0 {
            return Err(BookError::NoMarket);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ external

    /// `placeOrder`: returns the resting order's id, or 0 if nothing rests.
    pub fn place_order<H: BookRiskHooks>(
        &mut self,
        trader: u32,
        p: &Place,
        now_slot: u64,
        h: &mut H,
    ) -> R<u32, H::Error> {
        self.open()?;
        self.place(trader, p, false, now_slot, h)
    }

    /// `batch`: every cancel first, then the places in order. `ids` receives one id per place.
    pub fn batch<H: BookRiskHooks>(
        &mut self,
        trader: u32,
        cancels: &[u32],
        places: &[Place],
        now_slot: u64,
        ids: &mut [u32],
        h: &mut H,
    ) -> R<(), H::Error> {
        self.open()?;
        if cancels.len().saturating_add(places.len()) > usize::from(self.max_batch_actions()) {
            return Err(BookError::BatchActionLimit);
        }
        let mut requested: u32 = 0;
        for p in places {
            if p.kind != OrderKind::PostOnly {
                requested = requested.saturating_add(u32::from(p.max_fills));
            }
            if requested > u32::from(self.hdr.max_fills) {
                return Err(BookError::BatchStepLimit);
            }
        }
        if !cancels.is_empty() {
            let snap = h.begin_action().map_err(BookError::Risk)?;
            for &id in cancels {
                self.cancel_own(&snap, trader, id, h)?;
            }
        }
        for (i, p) in places.iter().enumerate() {
            let id = self.place(trader, p, true, now_slot, h)?;
            if let Some(out) = ids.get_mut(i) {
                *out = id;
            }
        }
        Ok(())
    }

    /// `cancel`: errors `NotLive` if the order is no longer live.
    pub fn cancel<H: BookRiskHooks>(&mut self, trader: u32, id: u32, h: &mut H) -> R<(), H::Error> {
        self.open()?;
        let snap = h.begin_action().map_err(BookError::Risk)?;
        if !self.cancel_own(&snap, trader, id, h)? {
            return Err(BookError::NotLive);
        }
        Ok(())
    }

    /// `cancelAll`: O(1) via a new account order epoch; old orders are pruned when reached.
    pub fn cancel_all<H: BookRiskHooks>(&mut self, trader: u32, h: &mut H) -> R<(), H::Error> {
        self.open()?;
        h.begin_action().map_err(BookError::Risk)?;
        let t = h.cancel_all(trader).map_err(BookError::Risk)?;
        h.emit(BookEvent::AllOrdersCancelled {
            trader,
            market_epoch: t.market_order_epoch,
            account_epoch: t.account_order_epoch,
        });
        Ok(())
    }

    /// `_placeForced`: liquidation's reduce-only IOC under FORCED_REDUCTION. Returns (filled, examined).
    pub fn place_forced<H: BookRiskHooks>(
        &mut self,
        req: &OrderRequest,
        now_slot: u64,
        h: &mut H,
    ) -> R<(u64, u32), H::Error> {
        self.open()?;
        self.check_order(
            req.limit_tick,
            req.requested_lots,
            u32::from(req.max_steps),
            req.expiry_slot,
            now_slot,
        )?;
        let (_, filled, examined) =
            self.execute(req, AdmissionMode::ForcedReduction, now_slot, h)?;
        Ok((filled, examined))
    }

    // ------------------------------------------------------------------ views

    pub fn best_bid(&self) -> u16 {
        for w in (0..WORDS).rev() {
            let x = self.hdr.bits[BID][w];
            if x != 0 {
                return tick_at(w, 63u32.saturating_sub(x.leading_zeros()));
            }
        }
        NONE
    }

    pub fn best_ask(&self) -> u16 {
        for w in 0..WORDS {
            let x = self.hdr.bits[ASK][w];
            if x != 0 {
                return tick_at(w, x.trailing_zeros());
            }
        }
        NONE
    }

    /// `touch`: best prices with the size resting there (0 when a side is empty).
    pub fn touch(&self) -> (u16, u128, u16, u128) {
        let (bid, ask) = (self.best_bid(), self.best_ask());
        let bs = if bid == NONE {
            0
        } else {
            self.levels[usize::from(bid)][BID].size()
        };
        let as_ = if ask == NONE {
            0
        } else {
            self.levels[usize::from(ask)][ASK].size()
        };
        (bid, bs, ask, as_)
    }

    pub fn get_level<E>(&self, is_buy: bool, tick: u16) -> R<Level, E> {
        if !(MIN_TICK..=MAX_TICK).contains(&tick) {
            return Err(BookError::BadTick);
        }
        Ok(self.levels[usize::from(tick)][side_idx(is_buy)])
    }

    /// The order behind `id`, or `None` if it is not live.
    pub fn get_order(&self, id: u32) -> Option<Order> {
        let (s, live) = self.live_slot(id);
        live.then(|| self.orders[slot(s)])
    }

    pub fn max_fills(&self) -> u8 {
        self.hdr.max_fills
    }

    pub fn max_batch_actions(&self) -> u8 {
        self.hdr.max_fills.min(32)
    }

    // ------------------------------------------------------------------ place / execute

    fn place<H: BookRiskHooks>(
        &mut self,
        trader: u32,
        p: &Place,
        in_batch: bool,
        now_slot: u64,
        h: &mut H,
    ) -> R<u32, H::Error> {
        self.check_order(
            p.tick,
            p.size,
            u32::from(p.max_fills),
            p.expiry_slot,
            now_slot,
        )?;
        if p.kind == OrderKind::PostOnly && self.crosses(p.is_buy, p.tick) {
            if in_batch {
                return Ok(0);
            }
            return Err(BookError::PostOnlyCrosses);
        }
        let req = OrderRequest {
            trader,
            side: if p.is_buy { Side::Buy } else { Side::Sell },
            kind: p.kind,
            limit_tick: p.tick,
            requested_lots: p.size,
            expiry_slot: p.expiry_slot,
            reduce_only: p.reduce_only,
            max_steps: u16::from(p.max_fills),
        };
        Ok(self.execute(&req, AdmissionMode::Normal, now_slot, h)?.0)
    }

    fn check_order<E>(
        &self,
        tick: u16,
        size: u64,
        max_steps: u32,
        expiry_slot: u64,
        now_slot: u64,
    ) -> R<(), E> {
        if !(MIN_TICK..=MAX_TICK).contains(&tick) {
            return Err(BookError::BadTick);
        }
        if size == 0 {
            return Err(BookError::BadSize);
        }
        if max_steps > u32::from(self.hdr.max_fills) {
            return Err(BookError::BadMaxFills);
        }
        if expiry_slot != 0 && expiry_slot < now_slot {
            return Err(BookError::BadExpiry);
        }
        Ok(())
    }

    /// One action and one taker permit, a bounded match, then a LIMIT / POST_ONLY remainder rests
    /// by converting the permit, and the permit is released. Returns (resting id, filled, steps).
    fn execute<H: BookRiskHooks>(
        &mut self,
        req: &OrderRequest,
        mode: AdmissionMode,
        now_slot: u64,
        h: &mut H,
    ) -> R<(u32, u64, u32), H::Error> {
        let snap = h.begin_action().map_err(BookError::Risk)?;
        let (mut permit, reason) = h.prepare_taker(req, &snap, mode).map_err(BookError::Risk)?;
        let admitted = permit.remaining_lots;
        if admitted == 0 {
            h.emit(BookEvent::OrderRejected {
                trader: req.trader,
                reason,
            });
            return Ok((0, 0, 0));
        }
        let mut steps = 0;
        if req.kind != OrderKind::PostOnly {
            steps = self.match_(
                &snap,
                &mut permit,
                req.limit_tick,
                u32::from(req.max_steps),
                now_slot,
                h,
            )?;
        }
        let filled = admitted
            .checked_sub(permit.remaining_lots)
            .ok_or(BookError::Overflow)?;
        let mut id = 0;
        // If max fills ran out while the book still crosses the limit, the remainder is dropped:
        // resting it would leave best bid >= best ask (INV-8).
        if req.kind != OrderKind::Ioc
            && permit.remaining_lots != 0
            && !self.crosses(req.side == Side::Buy, req.limit_tick)
        {
            id = self.rest(&snap, &mut permit, req.expiry_slot, h)?;
        }
        h.finish_taker(&snap, &permit).map_err(BookError::Risk)?;
        Ok((id, filled, steps))
    }

    fn crosses(&self, is_buy: bool, tick: u16) -> bool {
        if is_buy {
            let ask = self.best_ask();
            ask != NONE && ask <= tick
        } else {
            let bid = self.best_bid();
            bid != NONE && bid >= tick
        }
    }

    // ------------------------------------------------------------------ match

    /// Walks the opposite side best price first, oldest first, examining at most `max_steps`
    /// makers; every examined maker uses a step whatever happens to it.
    fn match_<H: BookRiskHooks>(
        &mut self,
        snap: &H::Snap,
        permit: &mut TakerPermit,
        limit: u16,
        max_steps: u32,
        now_slot: u64,
        h: &mut H,
    ) -> R<u32, H::Error> {
        let taker_buys = permit.side == Side::Buy;
        let mut steps: u32 = 0;
        while permit.remaining_lots != 0 && steps < max_steps {
            let k = if taker_buys {
                self.best_ask()
            } else {
                self.best_bid()
            };
            if k == NONE || (if taker_buys { k > limit } else { k < limit }) {
                break;
            }
            let side = if taker_buys { ASK } else { BID };
            loop {
                let s = self.levels[usize::from(k)][side].head;
                if s == 0 || permit.remaining_lots == 0 || steps >= max_steps {
                    break;
                }
                steps = steps.checked_add(1).ok_or(BookError::Overflow)?;
                if self.step(snap, permit, s, now_slot, h)? {
                    return Ok(steps);
                }
            }
        }
        Ok(steps)
    }

    /// Examines the maker in slot `s`. Returns true when risk stops the taker.
    fn step<H: BookRiskHooks>(
        &mut self,
        snap: &H::Snap,
        permit: &mut TakerPermit,
        s: u32,
        now_slot: u64,
        h: &mut H,
    ) -> R<bool, H::Error> {
        let o = self.orders[slot(s)];
        if o.expiry_slot != 0 && now_slot > o.expiry_slot {
            self.cancel_slot(snap, s, CancelReason::Expired, h)?;
            return Ok(false);
        }
        if o.owner == permit.trader {
            self.cancel_slot(snap, s, CancelReason::SelfTrade, h)?;
            return Ok(false);
        }
        let size = o.size;
        let view = view_of(s, &o);
        let r = h
            .try_matched_fill(snap, permit, &view, size.min(permit.remaining_lots))
            .map_err(BookError::Risk)?;
        match r.status {
            StepStatus::StopTaker => return Ok(true),
            StepStatus::PruneMaker => {
                self.cancel_slot(snap, s, CancelReason::FailedCheck, h)?;
                return Ok(false);
            }
            StepStatus::Filled => {}
        }
        // Risk already released the filled lots: shrink the order without an unrest for them.
        let whole = r.filled_lots == size;
        if whole {
            self.unlink(s)?;
        } else {
            let left = size.checked_sub(r.filled_lots).ok_or(BookError::Overflow)?; // a hook overfill
            let fee = o
                .fee_cap()
                .checked_mul(U256::from(left))
                .and_then(|v| v.checked_div(U256::from(size)))
                .ok_or(BookError::Overflow)?;
            let mo = &mut self.orders[slot(s)];
            mo.size = left;
            mo.set_fee_cap(fee); // the pro-rata attribution risk consumed (M-11)
            if mo.flags & FLAG_REDUCE_ONLY != 0 && !r.remove_maker_remainder {
                mo.reduce_version = r.maker_post_fill_version;
            }
            let lv = &mut self.levels[usize::from(o.tick)][side_idx(o.is_buy())];
            let new = lv
                .size()
                .checked_sub(u128::from(r.filled_lots))
                .ok_or(BookError::Overflow)?;
            lv.set_size(new);
        }
        h.emit(BookEvent::Fill {
            maker_order: id_of(s, o.gen),
            maker: o.owner,
            taker: permit.trader,
            tick: o.tick,
            size: r.filled_lots,
            maker_fee_q: r.maker_fee_q,
            taker_fee_q: r.taker_fee_q,
        });
        // A reduce-only maker reached zero: only its unfilled rest is released.
        if !whole && r.remove_maker_remainder {
            self.cancel_slot(snap, s, CancelReason::Clipped, h)?;
        }
        Ok(false)
    }

    // ------------------------------------------------------------------ rest / cancel

    /// Rests the permit's remainder; risk converts the permit so the lots are never reserved twice.
    fn rest<H: BookRiskHooks>(
        &mut self,
        snap: &H::Snap,
        permit: &mut TakerPermit,
        expiry_slot: u64,
        h: &mut H,
    ) -> R<u32, H::Error> {
        let mut o = Order {
            owner: permit.trader,
            size: permit.remaining_lots,
            tick: permit.limit_tick,
            expiry_slot,
            flags: (if permit.side == Side::Buy {
                FLAG_BUY
            } else {
                0
            }) | (if permit.reduce_only {
                FLAG_REDUCE_ONLY
            } else {
                0
            }),
            ..Order::default()
        };
        let lots = o.size;
        let (tag, reduce_version, fee_cap) = h
            .convert_permit_to_rest(snap, permit, lots, expiry_slot)
            .map_err(BookError::Risk)?;
        o.reduce_version = reduce_version;
        o.set_fee_cap(fee_cap);
        o.market_epoch = tag.market_order_epoch;
        o.account_epoch = tag.account_order_epoch;
        self.insert(o, h)
    }

    /// Appends `o` at the tail of its level, reusing a free slot when one exists.
    fn insert<H: BookRiskHooks>(&mut self, mut o: Order, h: &mut H) -> R<u32, H::Error> {
        let mut s = self.hdr.free_head;
        if s != 0 {
            let dead = self.orders[slot(s)];
            self.hdr.free_head = dead.next;
            o.gen = dead.gen.checked_add(1).ok_or(BookError::Overflow)?;
        } else {
            let n = self.hdr.len;
            if n > SLOT_MASK || slot(n) >= self.orders.len() {
                return Err(BookError::BookFull);
            }
            s = n;
            self.hdr.len = n.checked_add(1).ok_or(BookError::Overflow)?;
        }
        let side = side_idx(o.is_buy());
        let tick = usize::from(o.tick);
        let tail = self.levels[tick][side].tail;
        let flags = o.flags;
        o.next = 0;
        o.prev = tail;
        o.flags = flags | FLAG_LIVE;
        self.orders[slot(s)] = o;
        if tail == 0 {
            self.levels[tick][side].head = s;
            self.set_bit(side, o.tick);
        } else {
            self.orders[slot(tail)].next = s;
        }
        let lv = &mut self.levels[tick][side];
        lv.tail = s;
        let size = lv
            .size()
            .checked_add(u128::from(o.size))
            .filter(|v| *v <= MAX_LEVEL_SIZE)
            .ok_or(BookError::Overflow)?;
        lv.set_size(size);
        let id = id_of(s, o.gen);
        h.emit(BookEvent::OrderPlaced {
            id,
            trader: o.owner,
            tick: o.tick,
            size: o.size,
            flags,
            expiry_slot: o.expiry_slot,
        });
        Ok(id)
    }

    /// Returns false if `id` is not live; errors if it is live but not the trader's.
    fn cancel_own<H: BookRiskHooks>(
        &mut self,
        snap: &H::Snap,
        trader: u32,
        id: u32,
        h: &mut H,
    ) -> R<bool, H::Error> {
        let (s, live) = self.live_slot(id);
        if !live {
            return Ok(false);
        }
        if self.orders[slot(s)].owner != trader {
            return Err(BookError::NotOwner);
        }
        self.cancel_slot(snap, s, CancelReason::User, h)?;
        Ok(true)
    }

    /// Unlinks a resting order and releases its unfilled lots at their tick and epoch.
    fn cancel_slot<H: BookRiskHooks>(
        &mut self,
        snap: &H::Snap,
        s: u32,
        reason: CancelReason,
        h: &mut H,
    ) -> R<(), H::Error> {
        let o = self.orders[slot(s)];
        let v = view_of(s, &o);
        h.emit(BookEvent::OrderCancelled {
            id: id_of(s, o.gen),
            size: v.remaining_lots,
            reason,
        });
        self.unlink(s)?;
        h.on_unrest(
            snap,
            v.owner,
            v.admitted_at,
            v.side,
            v.tick,
            v.remaining_lots,
            v.remaining_fee_cap_q,
        )
        .map_err(BookError::Risk)
    }

    /// O(1) unlink; clears the tick bit if the level empties; the slot becomes a non-zero
    /// tombstone on the free list, or is retired at `MAX_GEN`.
    fn unlink<E>(&mut self, s: u32) -> R<(), E> {
        let o = self.orders[slot(s)];
        let side = side_idx(o.is_buy());
        let tick = usize::from(o.tick);
        if o.prev == 0 {
            self.levels[tick][side].head = o.next;
        } else {
            self.orders[slot(o.prev)].next = o.next;
        }
        if o.next == 0 {
            self.levels[tick][side].tail = o.prev;
        } else {
            self.orders[slot(o.next)].prev = o.prev;
        }
        let lv = &mut self.levels[tick][side];
        let size = lv
            .size()
            .checked_sub(u128::from(o.size))
            .ok_or(BookError::Overflow)?;
        lv.set_size(size);
        if lv.head == 0 {
            self.clear_bit(side, o.tick);
        }
        let free_head = self.hdr.free_head;
        let mo = &mut self.orders[slot(s)];
        mo.size = 0;
        mo.flags = 0;
        mo.prev = 0;
        if mo.gen == MAX_GEN {
            mo.next = 0;
        } else {
            mo.next = free_head;
            self.hdr.free_head = s;
        }
        Ok(())
    }

    fn live_slot(&self, id: u32) -> (u32, bool) {
        let s = id & SLOT_MASK;
        if s == 0 || s >= self.hdr.len {
            return (s, false);
        }
        let o = &self.orders[slot(s)];
        let gen = u8::try_from(id >> SLOT_BITS).unwrap_or(0);
        (s, o.flags & FLAG_LIVE != 0 && o.gen == gen)
    }

    // ------------------------------------------------------------------ bitmap

    fn set_bit(&mut self, side: usize, tick: u16) {
        let i = usize::from(tick.saturating_sub(1));
        self.hdr.bits[side][i / 64] |= 1u64 << (i % 64);
    }

    fn clear_bit(&mut self, side: usize, tick: u16) {
        let i = usize::from(tick.saturating_sub(1));
        self.hdr.bits[side][i / 64] &= !(1u64 << (i % 64));
    }
}

#[allow(clippy::cast_possible_truncation)] // w < 16 and bit < 64, so the tick is <= 1024
fn tick_at(w: usize, bit: u32) -> u16 {
    (w as u16)
        .saturating_mul(64)
        .saturating_add(bit as u16)
        .saturating_add(1)
}

/// The lossless view risk judges a resting order by.
fn view_of(s: u32, o: &Order) -> OrderView {
    OrderView {
        slot: s,
        generation: o.gen,
        owner: o.owner,
        side: if o.is_buy() { Side::Buy } else { Side::Sell },
        tick: o.tick,
        remaining_lots: o.size,
        expiry_slot: o.expiry_slot,
        admitted_at: EpochTag {
            market_order_epoch: o.market_epoch,
            account_order_epoch: o.account_epoch,
        },
        reduce_only: o.flags & FLAG_REDUCE_ONLY != 0,
        reduce_version: o.reduce_version,
        remaining_fee_cap_q: o.fee_cap(),
    }
}
