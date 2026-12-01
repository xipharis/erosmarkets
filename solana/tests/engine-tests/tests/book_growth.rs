//! SD-05: a market's order slab starts small and grows on demand with the permissionless
//! `grow_book`, paid by the caller, at most 116 slots (10 KiB) per instruction, up to the
//! approved maximum of 16,384 slots. A full book returns `BookFull` and keeps its state; growing
//! it leaves every live order, its slot, generation and id, the levels and the free list exactly
//! as they were, so old orders still cancel and fill by their ids after the growth.
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::state::*;
use solana_signer::Signer;
use support::*;

const SLOT_MASK: u32 = (1 << 24) - 1;

/// Two orders per call site: an ask at `501 + n` (n < 40) or a bid at `499 - (n - 40)`, inside
/// the bootstrap band around 0.5.
fn order(n: u32) -> eros_engine::PlaceArgs {
    if n < 40 {
        place(2, false, 501 + n as u16, 10)
    } else {
        place(2, true, 499 - (n - 40) as u16, 10)
    }
}

#[test]
fn grow_book_preserves_live_orders_and_ids() {
    let mut env = Env::new();
    env.init_global();
    let (k, ws) = env.live_market(1, MIN_BOOK_CAPACITY, 8, 1_000);
    let makers = &ws[..7];
    let taker = &ws[7];
    let book_key = k.book.pubkey();

    // Fill the 64-slot book: slot 0 is the null order, so 63 orders fit.
    let mut ids = Vec::new();
    for n in 0..63u32 {
        let w = &makers[(n % 7) as usize];
        let id = env.rest_order(w, &k, order(n));
        assert_eq!(id & SLOT_MASK, n + 1, "slots are handed out in order");
        ids.push((n, id));
    }
    let full = env.data(&book_key);
    let i = env.ix_place(&makers[0].pubkey(), &k, order(63));
    env.fails("place_order", &[i], &[&makers[0]], "BookFull");
    assert_eq!(env.data(&book_key), full, "a full book keeps its state");

    // A cancelled slot is reused with the next generation (never reissued with the same id).
    let (n0, id0) = ids.remove(0);
    let w0 = &makers[(n0 % 7) as usize];
    let i = env.ix_trade(
        &w0.pubkey(),
        &k,
        eros_engine::instruction::Cancel { order_id: id0 },
    );
    env.ok("cancel", &[i], &[w0]);
    let reused = env.rest_order(w0, &k, order(n0));
    assert_eq!(reused & SLOT_MASK, id0 & SLOT_MASK);
    assert_ne!(reused, id0, "the reused slot carries a new generation");
    ids.insert(0, (n0, reused));
    let i = env.ix_place(&makers[1].pubkey(), &k, order(63));
    env.fails("place_order", &[i], &[&makers[1]], "BookFull");

    // Bad growth requests change nothing.
    let grower = kp();
    env.svm
        .airdrop(&grower.pubkey(), 1_000_000_000_000)
        .unwrap();
    let before = env.data(&book_key);
    for (slots, want) in [(0, "BadCapacity"), (MAX_GROW_SLOTS + 1, "BadCapacity")] {
        let i = env.ix_grow_book(&grower.pubkey(), &k, slots);
        env.fails("grow_book", &[i], &[&grower], want);
    }
    let other = env.new_market(2, 64);
    let mut i = env.ix_grow_book(&grower.pubkey(), &k, 8);
    i.accounts[2].pubkey = other.book.pubkey();
    env.fails("grow_book", &[i], &[&grower], "BadAccount");
    let mut i = env.ix_grow_book(&grower.pubkey(), &k, 8);
    i.accounts[0].is_signer = false;
    env.fails("grow_book", &[i], &[], "AccountNotSigner");
    assert_eq!(env.data(&book_key), before);

    // Grow by the per-instruction maximum: the grower pays exactly the new rent.
    let old_len = book_bytes(64);
    let new_len = book_bytes(64 + MAX_GROW_SLOTS);
    assert_eq!(new_len - old_len, MAX_GROW_SLOTS as usize * ORDER_BYTES);
    assert!(new_len - old_len <= 10 * 1024);
    let rent = |env: &Env, len: usize| env.svm.minimum_balance_for_rent_exemption(len);
    let lamports = |env: &Env, key: &Pk| env.svm.get_account(key).unwrap().lamports;
    let (g0, b0) = (lamports(&env, &grower.pubkey()), lamports(&env, &book_key));
    assert_eq!(b0, rent(&env, old_len));
    let i = env.ix_grow_book(&grower.pubkey(), &k, MAX_GROW_SLOTS);
    let payer = env.payer.insecure_clone();
    env.send_from(&payer, &[i], &[&grower]).expect("grow_book");
    let paid = rent(&env, new_len) - rent(&env, old_len);
    assert_eq!(lamports(&env, &grower.pubkey()), g0 - paid);
    assert_eq!(lamports(&env, &book_key), b0 + paid);
    let after = env.data(&book_key);
    assert_eq!(after.len(), new_len);
    // Only the header's capacity changed; every level, order and the free list are the same
    // bytes, and the new slots are zero.
    assert_eq!(after[HEADER_BYTES..old_len], before[HEADER_BYTES..old_len]);
    assert!(after[old_len..].iter().all(|b| *b == 0));
    let cap = 64 + MAX_GROW_SLOTS;
    assert_eq!(env.zc::<BookAccount>(&book_key).capacity, cap);
    assert_eq!(env.zc::<MarketAccount>(&k.market).book_capacity, cap);

    // New orders take the new slots.
    let id = env.rest_order(&makers[1], &k, order(63));
    assert_eq!(id & SLOT_MASK, 64, "the first new slot");
    ids.push((63, id));

    // Old orders still work by their ids: one cancels, and a taker fills the best ask, the
    // oldest order at tick 501 (FIFO and the level links survived).
    let (n5, id5) = ids.remove(5);
    let w5 = &makers[(n5 % 7) as usize];
    let i = env.ix_trade(
        &w5.pubkey(),
        &k,
        eros_engine::instruction::Cancel { order_id: id5 },
    );
    env.ok("cancel", &[i], &[w5]);
    let i = env.ix_place(&taker.pubkey(), &k, place(1, true, 501, 10));
    let m = env.ok("place_order (take)", &[i], &[taker]);
    let filled: Vec<u32> = engine_events(&m)
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Fill { maker_order, .. } => Some(*maker_order),
            _ => None,
        })
        .collect();
    assert_eq!(
        filled,
        vec![ids[0].1],
        "the pre-growth order at 501 fills by its id"
    );

    // Grow to the approved maximum, paying as we go; one slot more is refused.
    let mut cap = cap;
    while cap < MAX_BOOK_CAPACITY {
        let add = MAX_GROW_SLOTS.min(MAX_BOOK_CAPACITY - cap);
        let i = env.ix_grow_book(&grower.pubkey(), &k, add);
        env.ok("grow_book", &[i], &[&grower]);
        cap += add;
        env.next_slot();
    }
    assert_eq!(env.data(&book_key).len(), book_bytes(MAX_BOOK_CAPACITY));
    assert_eq!(
        lamports(&env, &book_key),
        rent(&env, book_bytes(MAX_BOOK_CAPACITY))
    );
    let i = env.ix_grow_book(&grower.pubkey(), &k, 1);
    env.fails("grow_book", &[i], &[&grower], "BadCapacity");
    // The grown book still trades: the freed slots are reused last-freed first (the fill's,
    // then the cancel's), then the next fresh slot is handed out.
    let id = env.rest_order(&makers[2], &k, order(0));
    assert_eq!(
        id & SLOT_MASK,
        ids[0].1 & SLOT_MASK,
        "the filled order's slot"
    );
    let id = env.rest_order(&makers[2], &k, order(5));
    assert_eq!(
        id & SLOT_MASK,
        id5 & SLOT_MASK,
        "the cancelled order's slot"
    );
    let id = env.rest_order(&makers[2], &k, order(64));
    assert_eq!(id & SLOT_MASK, 65);
}
