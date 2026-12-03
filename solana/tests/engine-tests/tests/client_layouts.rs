//! The Anchor IDL exposes the engine state as bytes. This is the single bridge
//! for its immutable listing: every offset is computed by the Rust compiler.
use eros_risk::pod::ValueS;
use eros_risk::state::{
    AccountS, AcctState, ConfigState, EpochS, ListingS, Market, PriceState, SettleRow, TariffS,
    TraderRow,
};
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
            "marketEpoch": offset_of!(eros_book::Order, market_epoch),
            "accountEpoch": offset_of!(eros_book::Order, account_epoch),
            "expirySlot": offset_of!(eros_book::Order, expiry_slot),
            // CP12 open orders: a reduce-only order is stale once the position version moves.
            "reduceVersion": offset_of!(eros_book::Order, reduce_version),
            "reduceOnlyFlag": eros_book::FLAG_REDUCE_ONLY,
            "liveFlag": eros_book::FLAG_LIVE,
            "buyFlag": eros_book::FLAG_BUY,
            "slotMask": eros_book::SLOT_MASK,
            "slotBits": eros_book::SLOT_BITS,
        },
        "engineBytes": size_of::<Market>(),
        "listingOffset": offset_of!(Market, cfg) + offset_of!(ConfigState, listing),
        "listingBytes": size_of::<ListingS>(),
        "bookMaxFillsOffset": offset_of!(eros_book::BookHeader, max_fills),
        "traderAccountEpochOffset": offset_of!(TraderRow, acct) + offset_of!(AccountS, order_epoch),
        // CP12 trader snapshot (EVM `account().positionVersion`, `traderClaimed`).
        "traderPositionVersionOffset": offset_of!(TraderRow, acct) + offset_of!(AccountS, position_version),
        "traderClaimedOffset": offset_of!(TraderRow, settle) + offset_of!(SettleRow, trader_claimed),
        "serviceFields": [
            {"name":"participants", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, participant_count)},
            {"name":"marketOrderEpoch", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, market_order_epoch)},
            {"name":"cursor", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, cursor)},
            {"name":"sweepCount", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, sweep_count)},
            {"name":"lastEconomicTime", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, last_economic_time)},
            {"name":"epochId", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, epoch) + offset_of!(EpochS, id)},
            {"name":"epochEnd", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, epoch) + offset_of!(EpochS, end)},
            {"name":"work", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, work)},
            {"name":"halted", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, halted)},
            {"name":"sourceLastSequence", "kind":"u64", "offset":offset_of!(Market, price) + offset_of!(PriceState, source_last_sequence)},
            {"name":"sourceLastObservedAt", "kind":"u64", "offset":offset_of!(Market, price) + offset_of!(PriceState, source_last_observed_at)},
            {"name":"sourceConfigured", "kind":"u8", "offset":offset_of!(Market, price) + offset_of!(PriceState, source_configured)},
            // CP12 frontend market snapshot (the EVM `listing`/`epoch`/`tariff`/`reserve`/... reads).
            {"name":"active", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, active)},
            {"name":"claimsEnabled", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, claims_enabled)},
            {"name":"fundingFeatureEnabled", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, funding_feature_enabled)},
            {"name":"oiAllLots", "kind":"u256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, oi_all_lots)},
            {"name":"reserveCapBaseQ", "kind":"u256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, reserve_cap_base_q)},
            {"name":"reserveLots", "kind":"i128", "offset":offset_of!(Market, acct) + offset_of!(AcctState, reserve) + offset_of!(ValueS, lots)},
            {"name":"reserveCashQ", "kind":"i256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, reserve) + offset_of!(ValueS, cash_q)},
            {"name":"epochStart", "kind":"u64", "offset":offset_of!(Market, acct) + offset_of!(AcctState, epoch) + offset_of!(EpochS, start)},
            {"name":"epochRate", "kind":"i256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, epoch) + offset_of!(EpochS, rate)},
            {"name":"epochStopped", "kind":"u8", "offset":offset_of!(Market, acct) + offset_of!(AcctState, epoch) + offset_of!(EpochS, stopped)},
            {"name":"tariffHazard0WadPerDay", "kind":"u256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, tariff) + offset_of!(TariffS, hazard0_wad_per_day)},
            {"name":"tariffHazard1WadPerDay", "kind":"u256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, tariff) + offset_of!(TariffS, hazard1_wad_per_day)},
            {"name":"tariffLoadWad", "kind":"u256", "offset":offset_of!(Market, acct) + offset_of!(AcctState, tariff) + offset_of!(TariffS, load_wad)}
        ],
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
    let mut layout = layout;
    layout["oracleListingText"] = oracle_listing_text();
    layout["venueAssertionId"] = venue_assertion_id();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/layouts.json");
    let bytes = serde_json::to_string_pretty(&layout).unwrap() + "\n";
    if std::env::var_os("EROS_CLIENT_LAYOUT_WRITE").is_some() {
        std::fs::write(&path, &bytes).unwrap();
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
}

/// CP12: `MarketText` holds a Borsh `ListingPack` after its header: `ListingArgs` (fixed size: no
/// vectors or options), then `ListingText` (question, rules, claim template: each a u32 length and bytes;
/// the allow-list: a u32 count of those; then the feed, starting with its URL template and parameter).
/// The frontend reads the question and rules at these offsets; `sample` is a pack prefix encoded
/// here by Borsh, the decoder's test vector.
fn oracle_listing_text() -> serde_json::Value {
    use anchor_lang::AnchorSerialize;
    use eros_oracle::listing::{FeedSpecArgs, ListingArgs, ListingText};
    let borsh = |x: &dyn Fn(&mut Vec<u8>)| {
        let mut v = Vec::new();
        x(&mut v);
        v
    };
    let args = borsh(&|v| ListingArgs::default().serialize(v).unwrap());
    let (question, rules) = (
        "Will the sample close above 0.5?",
        "YES if the sample's final value exceeds 0.5; otherwise NO.",
    );
    let (template, allow, url, param) = (
        "Claim {{QUESTION}} {{OUTCOME}}",
        ["a.example", "b.example"],
        "https://feed.example/v1?id={id}",
        "42",
    );
    let text = ListingText {
        question: question.as_bytes().to_vec(),
        rules: rules.as_bytes().to_vec(),
        claim_template: template.as_bytes().to_vec(),
        allow_list: allow.iter().map(|a| a.as_bytes().to_vec()).collect(),
        feed: FeedSpecArgs {
            url_template: url.as_bytes().to_vec(),
            url_param: param.as_bytes().to_vec(),
            ..Default::default()
        },
    };
    let mut pack = args.clone();
    pack.extend(borsh(&|v| text.serialize(v).unwrap()));
    let hex: String = pack.iter().map(|b| format!("{b:02x}")).collect();
    json!({
        "marketTextHeader": eros_oracle::state::MARKET_TEXT_HEADER,
        "listingArgsLen": args.len(),
        "sample": { "packPrefixHex": hex, "question": question, "rules": rules, "claimTemplate": template,
            "allowList": allow, "feedUrlTemplate": url, "feedUrlParam": param },
    })
}

/// CP12: the venue's assertion id, computed by eros-venue itself, for the frontend's resolution actions (the
/// proposal's venue assertion account is derived from it). Inputs: market id 0x13…13, payer key 0x07…07, nonce 2.
fn venue_assertion_id() -> serde_json::Value {
    let market_id = [0x13u8; 32];
    let payer = anchor_lang::prelude::Pubkey::new_from_array([7u8; 32]);
    let id = eros_venue::assertion_id(&market_id, &payer, 2);
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    serde_json::json!({
        "marketIdHex": hex(&market_id),
        "payer": payer.to_string(),
        "nonce": 2,
        "idHex": hex(&id),
    })
}
