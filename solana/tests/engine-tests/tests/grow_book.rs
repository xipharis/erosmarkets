//! SD-05: the order slab grows on demand. A market opens with 64 slots (slot 0 is the null
//! order), a trader fills them with resting orders, the next order is refused with the book's
//! own `BookFull`, then anyone pays to grow the slab. Growth only appends empty slots: every
//! byte of the header, the levels and the old slab is unchanged, so every live order keeps its
//! id and its place in the queue; the new slots are taken in order, cancelled slots are reused
//! with a new generation, and the slab never grows past the approved 16,384 orders or by more
//! than one instruction can reallocate.
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::instruction as ixn;
use eros_engine::state::*;
use solana_keypair::Keypair;
use solana_signer::Signer;
use support::*;

/// Rest one post-only bid of one lot at `tick`; returns its order id.
fn rest_bid(env: &mut Env, k: &MarketKeys, w: &Keypair, tick: u16) -> u32 {
    let i = env.ix_place(&w.pubkey(), k, place(2, true, tick, 1));
    let m = env.ok("place_order (rest)", &[i], &[w]);
    u32::from_le_bytes(returned(&m)[..4].try_into().unwrap())
}

/// The order ids queued at a bid level, head to tail, read from the account bytes.
fn queue(env: &Env, k: &MarketKeys, tick: u16) -> Vec<u32> {
    let mut d = env.data(&k.book.pubkey());
    let parts = eros_engine::views::book_parts(&mut d).unwrap();
    let mut out = Vec::new();
    let mut s = parts.levels[usize::from(tick)][eros_book::BID].head;
    while s != 0 {
        let o = parts.orders[s as usize];
        out.push((u32::from(o.gen) << 24) | s);
        s = o.next;
    }
    out
}

/// Slots one instruction can add: `MAX_PERMITTED_DATA_INCREASE` (10 KiB) of whole orders.
const PER_IX: u32 = (10 * 1024 / ORDER_BYTES) as u32;

#[test]
fn grow_book_preserves_live_orders_and_ids() {
    let mut env = Env::new();
    let (k, ws) = env.trading_market(2, MIN_BOOK_CAPACITY);
    let w = &ws[0];
    let len0 = book_bytes(MIN_BOOK_CAPACITY);
    assert_eq!(env.data(&k.book.pubkey()).len(), len0);

    // Fill every usable slot (1..=63), alternating two ticks inside the bootstrap band so both queues hold old orders.
    let mut ids = Vec::new();
    for n in 0..(MIN_BOOK_CAPACITY - 1) {
        ids.push(rest_bid(&mut env, &k, w, 480 + (n % 2) as u16));
    }
    assert!(ids.iter().all(|i| *i != 0), "every order rested: {ids:?}");
    let i = env.ix_place(&w.pubkey(), &k, place(2, true, 480, 1));
    env.fails("place_order (full)", &[i], &[w], "BookFull");
    let q480 = queue(&env, &k, 480);
    let q481 = queue(&env, &k, 481);
    assert_eq!(q480.len() + q481.len(), ids.len());
    let before = env.data(&k.book.pubkey());

    // Bounds: nothing, more than one reallocation, and another market's book are refused.
    let payer = kp();
    env.svm.airdrop(&payer.pubkey(), 10_000_000_000).unwrap();
    let i = env.ix_grow_book(&payer.pubkey(), &k, k.book.pubkey(), 0);
    env.fails("grow_book (0)", &[i], &[&payer], "BadArgument");
    let i = env.ix_grow_book(&payer.pubkey(), &k, k.book.pubkey(), PER_IX + 1);
    env.fails("grow_book (over 10 KiB)", &[i], &[&payer], "BadCapacity");
    let other = env.new_market(2, MIN_BOOK_CAPACITY);
    let i = env.ix_grow_book(&payer.pubkey(), &k, other.book.pubkey(), 8);
    env.fails("grow_book (other book)", &[i], &[&payer], "BadAccount");

    // Anyone grows it; the payer pays the extra rent.
    let lamports0 = env.svm.get_account(&payer.pubkey()).unwrap().lamports;
    let i = env.ix_grow_book(&payer.pubkey(), &k, k.book.pubkey(), PER_IX);
    env.ok("grow_book", &[i], &[&payer]);
    let cap = MIN_BOOK_CAPACITY + PER_IX;
    let after = env.data(&k.book.pubkey());
    assert_eq!(after.len(), book_bytes(cap));
    let acct = env.svm.get_account(&k.book.pubkey()).unwrap();
    assert_eq!(
        acct.lamports,
        env.svm.minimum_balance_for_rent_exemption(after.len())
    );
    let rent = env.svm.minimum_balance_for_rent_exemption(after.len())
        - env.svm.minimum_balance_for_rent_exemption(len0);
    let paid = lamports0 - env.svm.get_account(&payer.pubkey()).unwrap().lamports;
    assert_eq!(paid, rent, "the grower pays exactly the added rent");
    assert_eq!(env.zc::<BookAccount>(&k.book.pubkey()).capacity, cap);
    assert_eq!(env.zc::<MarketAccount>(&k.market).book_capacity, cap);
    // Only the recorded capacity changed: discriminator, market key, then everything after it.
    let cap_at = 8 + 32;
    assert_eq!(after[..cap_at], before[..cap_at]);
    assert_eq!(after[cap_at + 4..len0], before[cap_at + 4..len0]);
    assert!(after[len0..].iter().all(|b| *b == 0), "new slots are empty");
    assert_eq!(queue(&env, &k, 480), q480);
    assert_eq!(queue(&env, &k, 481), q481);

    // The new slots are taken in order, at the tail of their queue.
    let id = rest_bid(&mut env, &k, w, 480);
    assert_eq!(id, MIN_BOOK_CAPACITY, "slot 64, generation 0");
    assert_eq!(*queue(&env, &k, 480).last().unwrap(), id);

    // An old order still cancels by its id; its slot is reused with the next generation.
    let old = ids[0];
    let i = env.ix_trade(&w.pubkey(), &k, ixn::Cancel { order_id: old });
    env.ok("cancel", &[i], &[w]);
    let reused = rest_bid(&mut env, &k, w, 481);
    assert_eq!(
        reused & 0x00FF_FFFF,
        old & 0x00FF_FFFF,
        "the freed slot is reused"
    );
    assert_eq!(reused >> 24, (old >> 24) + 1, "with a new generation");
    // The stale id cannot reach the new order.
    let i = env.ix_trade(&w.pubkey(), &k, ixn::Cancel { order_id: old });
    assert!(env.send("cancel (stale id)", &[i], &[w]).is_err());
    assert!(queue(&env, &k, 481).contains(&reused));

    // Growth stops at the approved maximum (SD-05): grow in whole steps up to it, then refuse.
    let mut cap = cap;
    while cap < MAX_BOOK_CAPACITY {
        let add = PER_IX.min(MAX_BOOK_CAPACITY - cap);
        let i = env.ix_grow_book(&payer.pubkey(), &k, k.book.pubkey(), add);
        env.ok("grow_book", &[i], &[&payer]);
        cap += add;
    }
    assert_eq!(
        env.data(&k.book.pubkey()).len(),
        book_bytes(MAX_BOOK_CAPACITY)
    );
    let i = env.ix_grow_book(&payer.pubkey(), &k, k.book.pubkey(), 1);
    env.fails(
        "grow_book (over the maximum)",
        &[i],
        &[&payer],
        "BadCapacity",
    );
    // Every order placed before any growth is still where it was.
    let live: Vec<u32> = queue(&env, &k, 480)
        .into_iter()
        .chain(queue(&env, &k, 481))
        .collect();
    for id in &ids[1..] {
        assert!(live.contains(id), "order {id} survived every growth");
    }

    // A pre-growth order still fills by its id after the slab reaches its maximum size.
    let i = env.ix_place(&ws[1].pubkey(), &k, place(1, false, 481, 1));
    let m = env.ok("place_order (take after growth)", &[i], &[&ws[1]]);
    let filled: Vec<u32> = engine_events(&m)
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Fill { maker_order, .. } => Some(*maker_order),
            _ => None,
        })
        .collect();
    assert_eq!(
        filled,
        vec![ids[1]],
        "the oldest bid at 481 survives growth"
    );
}
