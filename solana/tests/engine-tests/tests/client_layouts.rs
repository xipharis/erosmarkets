//! The Anchor IDL exposes the engine state as bytes. This is the single bridge
//! for its immutable listing: every offset is computed by the Rust compiler.
use eros_risk::state::{ConfigState, ListingS, Market};
use serde_json::json;
use std::mem::{offset_of, size_of};

#[test]
fn generated_client_listing_layout_matches_canonical_rust() {
    macro_rules! field {
        ($field:ident, $name:literal, $kind:literal) => {
            json!({"name": $name, "offset": offset_of!(ListingS, $field), "kind": $kind})
        };
    }
    let layout = json!({
        "eventCpiTag": anchor_lang::event::EVENT_IX_TAG_LE,
        "accounts": {
            "headerBytes": eros_engine::state::HEADER_BYTES,
            "bookFixedBytes": eros_engine::state::BOOK_FIXED_BYTES,
            "orderBytes": eros_engine::state::ORDER_BYTES,
            "rowBytes": eros_engine::state::ROW_BYTES,
            "observationBytes": eros_engine::state::OBS_BYTES,
            "reserveBytes": eros_engine::state::RESERVE_BYTES,
        },
        "order": {
            "owner": offset_of!(eros_book::Order, owner),
            "tick": offset_of!(eros_book::Order, tick),
            "flags": offset_of!(eros_book::Order, flags),
            "generation": offset_of!(eros_book::Order, gen),
            "size": offset_of!(eros_book::Order, size),
            "liveFlag": eros_book::FLAG_LIVE,
            "buyFlag": eros_book::FLAG_BUY,
            "slotMask": eros_book::SLOT_MASK,
            "slotBits": eros_book::SLOT_BITS,
        },
        "engineBytes": size_of::<Market>(),
        "listingOffset": offset_of!(Market, cfg) + offset_of!(ConfigState, listing),
        "listingBytes": size_of::<ListingS>(),
        "fields": [
            field!(market_id, "marketId", "bytes32"),
            field!(token, "token", "address"),
            field!(registry, "registry", "address"),
            field!(resolution_authority, "resolutionAuthority", "address"),
            field!(monitor, "monitor", "address"),
            field!(governance, "governance", "address"),
            field!(source_hash, "sourceHash", "bytes32"),
            field!(rules_hash, "rulesHash", "bytes32"),
            field!(index_source_id, "indexSourceId", "bytes32"),
            field!(index_signer, "indexSigner", "address"),
            field!(index_rules_hash, "indexRulesHash", "bytes32"),
            field!(scheduled_t, "scheduledT", "u64"),
            field!(listed_at, "listedAt", "u64"),
            field!(capture_grace_secs, "captureGraceSecs", "u64"),
            field!(void_secs, "voidSecs", "u64"),
            field!(min_order_lots, "minOrderLots", "u64"),
            field!(max_order_lots, "maxOrderLots", "u64"),
            field!(max_liq_lots_per_slot, "maxLiqLotsPerSlot", "u64"),
            field!(fallback_price_wad, "fallbackPriceWad", "u256"),
            field!(deployment_cap_x, "deploymentCapX", "u256"),
            field!(depth_n_lots, "depthNLots", "u256"),
            field!(max_spread_wad, "maxSpreadWad", "u256"),
            field!(bootstrap_band_wad, "bootstrapBandWad", "u256"),
            field!(max_traders, "maxTraders", "u32"),
            field!(fallback_listed, "fallbackListed", "u8"),
            field!(template, "template", "u8"),
            field!(funding_enabled, "fundingEnabled", "u8"),
        ]
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/layouts.json");
    let bytes = serde_json::to_string_pretty(&layout).unwrap() + "\n";
    if std::env::var_os("EROS_CLIENT_LAYOUT_WRITE").is_some() {
        std::fs::write(&path, &bytes).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
}
