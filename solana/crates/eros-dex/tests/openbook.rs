use anchor_lang::{prelude::Pubkey, AnchorDeserialize, AnchorSerialize};
use base64::{engine::general_purpose::STANDARD, Engine};
use eros_dex::{
    DexAccount, DexError, InvalidDepth, MarketView, NativeBinding, Publication, Snapshot,
};
use eros_math::U256;
use serde_json::Value;
use std::str::FromStr;

fn fixture() -> (Value, Vec<Vec<u8>>) {
    let file: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/openbook-devnet-book.json"
    ))
    .unwrap();
    let data = file["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|account| {
            STANDARD
                .decode(account["data"][0].as_str().unwrap())
                .unwrap()
        })
        .collect();
    (file, data)
}

#[test]
fn finalized_devnet_book_matches_the_upstream_sdk() {
    let pin: Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/openbook-pin.json")).unwrap();
    assert_eq!(
        eros_dex::ID.to_string(),
        pin["program_id"].as_str().unwrap()
    );
    let (file, data) = fixture();
    let expected = &file["expected"];
    let amount = |key: &str| U256::from_str(expected[key].as_str().unwrap()).unwrap();
    let market = MarketView::read(&data[0]).unwrap();
    for (side, account) in [market.bids, market.asks]
        .iter()
        .zip(&file["accounts"].as_array().unwrap()[1..])
    {
        assert_eq!(
            *side,
            Pubkey::from_str(account["address"].as_str().unwrap()).unwrap()
        );
        assert_eq!(account["owner"], eros_dex::ID.to_string());
    }
    assert_eq!(market.base_lot_size.to_string(), expected["base_lot_size"]);
    assert_eq!(
        market.quote_lot_size.to_string(),
        expected["quote_lot_size"]
    );
    assert_eq!(market.time_expiry.to_string(), expected["time_expiry"]);
    let t = file["block_time"].as_u64().unwrap();
    let summary = market
        .summarize(
            &data[1],
            &data[2],
            t,
            amount("depth_n_lots"),
            amount("max_spread_wad"),
        )
        .unwrap();
    assert_eq!(summary.best_bid_wad, Some(amount("best_bid_wad")));
    assert_eq!(summary.best_ask_wad, Some(amount("best_ask_wad")));
    assert_eq!(summary.impact_bid_wad, Some(amount("impact_bid_wad")));
    assert_eq!(summary.impact_ask_wad, Some(amount("impact_ask_wad")));
    assert_eq!(summary.price_wad, Some(amount("price_wad")));
    assert_eq!(summary.bid_depth_lots, amount("bid_depth_lots"));
    assert_eq!(summary.ask_depth_lots, amount("ask_depth_lots"));
    let outside = &file["out_of_domain_case"];
    let mut endpoint = data[2].clone();
    let offset = usize::try_from(outside["ask_node_offset"].as_u64().unwrap()).unwrap() + 16;
    endpoint[offset..offset + 8]
        .copy_from_slice(&outside["price_lots"].as_u64().unwrap().to_le_bytes());
    let beyond = market
        .summarize(
            &data[1],
            &endpoint,
            t,
            amount("depth_n_lots"),
            amount("max_spread_wad"),
        )
        .unwrap();
    assert_eq!(beyond.price_wad, summary.price_wad);
    assert_eq!(
        beyond.ask_depth_lots,
        U256::from_str(outside["ask_depth_lots"].as_str().unwrap()).unwrap()
    );
    assert_eq!(
        market.summarize(
            &data[1],
            &endpoint,
            t,
            U256::from_str(outside["within_depth_n_lots"].as_str().unwrap()).unwrap(),
            amount("max_spread_wad")
        ),
        Err(DexError::PriceOutOfDomain)
    );
    // The source minimum is 10 Eros lots. One lot and the largest legal depth
    // both yield invalid checkpoints with the full side depth still available.
    for (depth, reason) in [
        (U256::ONE, InvalidDepth::BelowSourceMinimum),
        (U256::MAX, InvalidDepth::InsufficientDepth),
    ] {
        let unavailable = market
            .summarize(&data[1], &data[2], t, depth, amount("max_spread_wad"))
            .unwrap();
        assert_eq!(unavailable.price_wad, None);
        assert_eq!(unavailable.reason, Some(reason));
        assert_eq!(
            (unavailable.bid_depth_lots, unavailable.ask_depth_lots),
            (summary.bid_depth_lots, summary.ask_depth_lots)
        );
    }
    // The captured market had already expired. Even with a fresh block time,
    // matching identities and available depth, no packet can be published.
    let account = |index: usize| {
        let row = &file["accounts"][index];
        DexAccount {
            key: row["address"].as_str().unwrap().parse().unwrap(),
            owner: row["owner"].as_str().unwrap().parse().unwrap(),
            data: &data[index],
        }
    };
    let snapshot = Snapshot {
        market: account(0),
        bids: account(1),
        asks: account(2),
        block_time: t,
    };
    // Fixed-width listing with only the fields consumed by publication populated.
    let mut listing =
        eros_engine::ListingArgs::deserialize_reader(&mut std::io::repeat(0)).unwrap();
    let vector = &file["rules_vector"];
    let hex32 = |key: &str| {
        U256::from_str_radix(vector[key].as_str().unwrap(), 16)
            .unwrap()
            .to_be_bytes()
    };
    let binding = NativeBinding {
        cluster_tag: hex32("cluster_tag"),
        yes_market: snapshot.market.key,
        yes_mint: market.base_mint,
        no_mint: Pubkey::new_from_array(hex32("no_mint")),
        vault: Pubkey::new_from_array(hex32("vault")),
    };
    listing.market_id = hex32("market_id");
    listing.index_source_id = hex32("source_id");
    listing.rules_hash = hex32("event_rules_hash");
    listing.token = market.quote_mint;
    listing.scheduled_t = u64::try_from(market.time_expiry).unwrap();
    listing.depth_n_lots = amount("depth_n_lots").to_le_bytes();
    listing.max_spread_wad = amount("max_spread_wad").to_le_bytes();
    assert_eq!(binding.rules_hash(&market, &listing), hex32("sha256"));
    // Even if the perp schedule extends past the sampled slot, OpenBook expiry still withholds.
    listing.scheduled_t = t.checked_add(1).unwrap();
    listing.index_rules_hash = binding.rules_hash(&market, &listing);
    let publication = Publication {
        sequence: 1,
        published_at_ms: u128::from(t) * 1000,
        last_observed_at: None,
        minimum_headroom_ms: 1,
    };
    assert_eq!(
        snapshot.prepare_observation(&binding, &listing, publication),
        Ok(None)
    );
    let valid = &file["valid_packet"];
    let mut open_market = data[0].clone();
    open_market[48..56].fill(0);
    let open = Snapshot {
        market: DexAccount {
            data: &open_market,
            ..snapshot.market
        },
        ..snapshot
    };
    let packet = open
        .prepare_observation(
            &binding,
            &listing,
            Publication {
                sequence: valid["sequence"].as_u64().unwrap(),
                ..publication
            },
        )
        .unwrap()
        .unwrap();
    let mut bytes = Vec::new();
    packet.serialize(&mut bytes).unwrap();
    assert_eq!(bytes.len(), 280);
    assert_eq!(
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(),
        valid["hex"].as_str().unwrap()
    );
}

#[test]
fn only_reachable_unexpired_fixed_orders_supply_depth() {
    let (file, data) = fixture();
    let t = file["block_time"].as_u64().unwrap();
    let market = MarketView::read(&data[0]).unwrap();
    let depth = U256::new(75_003);
    let spread = U256::new(50_000_000_000_000_000);
    let summarize = |bids: &[u8], time| market.summarize(bids, &data[2], time, depth, spread);
    let original = summarize(&data[1], t).unwrap();
    assert_eq!(MarketView::read(&data[0][..847]), Err(DexError::BadAccount));
    assert_eq!(summarize(&data[2], t), Err(DexError::BadBook));
    assert_eq!(summarize(&data[1][..90951], t), Err(DexError::BadAccount));
    let mut wrong_type = data[1].clone();
    wrong_type[..8].copy_from_slice(&data[0][..8]);
    assert_eq!(summarize(&wrong_type, t), Err(DexError::BadAccount));
    let mut pegged = data[1].clone();
    pegged[20..24].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(summarize(&pegged, t), Err(DexError::BadBook));
    assert_eq!(
        market.summarize(&data[1], &data[2], t, U256::ZERO, spread),
        Err(DexError::BadRules)
    );
    let fractional_lot_market = MarketView {
        base_lot_size: 125,
        quote_lot_size: 1,
        ..market
    };
    let partial = fractional_lot_market
        .summarize(&data[1], &data[2], t, U256::ONE, spread)
        .unwrap();
    // 118,500 bid lots / 8 and 86,700 ask lots / 8; floor only after aggregation.
    assert_eq!(
        (partial.bid_depth_lots, partial.ask_depth_lots),
        (U256::new(14_812), U256::new(10_837))
    );
    let inexact_unit = MarketView {
        base_lot_size: 3,
        quote_lot_size: 1,
        ..market
    };
    assert_eq!(
        inexact_unit.summarize(&data[1], &data[2], t, depth, spread),
        Err(DexError::BadUnits)
    );

    // Node offsets below come from the pinned IDL's 88-byte InnerNode and LeafNode.
    let mut bids = data[1].clone();
    let nodes = &mut bids[840..];
    let best = nodes
        .chunks_exact(88)
        .find(|n| n[0] == 2 && n[16..24] == 80u64.to_le_bytes())
        .unwrap();
    let top: [u8; 88] = best.try_into().unwrap();
    let mut endpoint = data[1].clone();
    let bad_price = endpoint[840..]
        .chunks_exact_mut(88)
        .find(|n| **n == top)
        .unwrap();
    bad_price[16..24].copy_from_slice(&100u64.to_le_bytes());
    assert_eq!(summarize(&endpoint, t), Err(DexError::PriceOutOfDomain));
    nodes
        .chunks_exact_mut(88)
        .last()
        .unwrap()
        .copy_from_slice(&top);
    assert_eq!(
        summarize(&bids, t).unwrap(),
        original,
        "unallocated copy of a leaf must be ignored"
    );

    let mut expired = data[1].clone();
    let top = expired[840..]
        .chunks_exact_mut(88)
        .find(|n| n[0] == 2 && n[16..24] == 80u64.to_le_bytes())
        .unwrap();
    top[2..4].copy_from_slice(&2u16.to_le_bytes());
    top[64..72].copy_from_slice(&t.checked_sub(2).unwrap().to_le_bytes());
    assert_eq!(
        summarize(&expired, t.checked_sub(1).unwrap()).unwrap(),
        original
    );
    let after = summarize(&expired, t).unwrap();
    assert_eq!(after.best_bid_wad, Some(U256::new(790_000_000_000_000_000)));
    assert_eq!(after.bid_depth_lots, U256::new(1_133_000));

    // The two children of the root must be distinct allocated nodes. Invalid
    // handles, cycles, duplicate visits and a false leaf count all withhold.
    let root_handle = u32::from_le_bytes(bids[8..12].try_into().unwrap());
    let root = 840usize
        .checked_add(
            usize::try_from(root_handle)
                .unwrap()
                .checked_mul(88)
                .unwrap(),
        )
        .unwrap();
    let sibling = u32::from_le_bytes(bids[root + 28..root + 32].try_into().unwrap());
    for child in [u32::MAX, root_handle, sibling] {
        let mut broken = bids.clone();
        broken[root + 24..root + 28].copy_from_slice(&child.to_le_bytes());
        assert_eq!(summarize(&broken, t), Err(DexError::BadBook));
    }
    bids[12..16].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(summarize(&bids, t), Err(DexError::BadBook));
}
