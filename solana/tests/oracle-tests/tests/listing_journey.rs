//! CP07 piece 1c: `create_market` on the SBF builds of eros-oracle, eros-venue and eros-engine.
//! The lister stages a listing pack (SD-15) and lists it: rules 1-6 refuse with their EVM codes,
//! the bond at the OI cap must be covered by the ASSERTION ledger (one atom short is refused, as
//! EVM `BelowCommitments`), and a listing creates the engine market through CPI as the
//! registry's PDA, the market core, the open commitment and the resolution record in state None,
//! and consumes the text. A pack that is not the staged bytes, a stranger, a second listing of the
//! same id and a group whose markets disagree on exclusivity are refused; a refused listing
//! leaves nothing behind.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::state::*;
use eros_oracle::{
    Commitment, MarketCore, Resolution, Treasury, COMMITMENT_SEED, GROUP_SEED, LEDGER_ASSERTION,
    MARKET_CORE_SEED, RESOLUTION_SEED, TREASURY_SEED,
};
use solana_signer::Signer;
use support::world::*;
use support::*;

#[test]
fn a_market_is_listed_from_its_staged_pack_with_its_bond_committed() {
    let mut w = World::new();
    let lister = w.env.lister.insecure_clone();
    let now = w.env.now() as u64;
    let id = [1u8; 32];
    let pack = pack_for(&w, id, now);
    let hash = w.stage(&lister, &pack);

    // A pack hash that is not the staged bytes', and a stranger, are refused.
    let i = w.create(&lister.pubkey(), id, [0; 32], [0xab; 32]);
    w.env.fails(
        "create (wrong pack hash)",
        &[i],
        &[&lister],
        "TextIncomplete",
    );
    let stranger = kp();
    w.env
        .svm
        .airdrop(&stranger.pubkey(), 10_000_000_000)
        .unwrap();
    let i = w.create(&stranger.pubkey(), id, [0; 32], hash);
    w.env
        .fails("create (stranger)", &[i], &[&stranger], "Unauthorized");

    // Step 7: one atom short of the bond at the OI cap.
    w.deposit(LEDGER_ASSERTION, BOND - 1);
    let i = w.create(&lister.pubkey(), id, [0; 32], hash);
    let logs = w.env.fails(
        "create (ledger short)",
        &[i],
        &[&lister],
        "BelowCommitments",
    );
    assert!(
        logs.iter()
            .any(|l| l.contains(&format!("BelowCommitments({BOND}, {})", BOND - 1))),
        "{logs:#?}"
    );
    assert!(
        w.env
            .svm
            .get_account(&pda(&[MARKET_CORE_SEED, &id]))
            .is_none(),
        "a refused listing leaves nothing"
    );

    // Covered: listed.
    w.deposit(LEDGER_ASSERTION, 1);
    let i = w.create(&lister.pubkey(), id, [0; 32], hash);
    let msg = solana_message::Message::new(std::slice::from_ref(&i), Some(&w.env.payer.pubkey()));
    let bytes = 1 + 64 * usize::from(msg.header.num_required_signatures) + msg.serialize().len();
    let m = w.env.ok("create_market", &[i], &[&lister]);
    println!(
        "create_market: {} CU, {bytes} bytes without lookup tables",
        m.compute_units_consumed
    );
    assert!(m.compute_units_consumed < u64::from(CU_LIMIT));
    assert!(bytes <= 1232, "{bytes} bytes");

    let c: MarketCore = w.env.anchor(&pda(&[MARKET_CORE_SEED, &id]));
    let engine_market = engine_pda(&[eros_engine::state::MARKET_SEED, &id]);
    assert_eq!(
        (c.market_id, c.engine, c.listed_at, c.tau, c.has_feed),
        (id, engine_market, now, now + 86_400, true)
    );
    assert_eq!(
        c.rules_hash,
        keccak(&[&pack.text.rules]),
        "keccak256(rules)"
    );
    assert_eq!(c.text_hash, hash);
    let g = testnet_globals();
    assert_eq!(
        (c.retry_window_secs, c.early_ttl_secs),
        (g.retry_window_secs, g.early_ttl_secs),
        "copied from the globals used for validation"
    );
    let r: Resolution = w.env.anchor(&pda(&[RESOLUTION_SEED, &id]));
    assert_eq!((r.market_id, r.state), (id, 0), "None");
    assert_eq!(r.l1_observable_from, now + 86_400 + 300, "T + bufferSecs");
    let cm: Commitment = w.env.anchor(&pda(&[COMMITMENT_SEED, &id]));
    assert_eq!((cm.state, cm.amount), (eros_oracle::COMMITMENT_OPEN, BOND));
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!((t.ledgers[0], t.total_committed), (BOND, BOND));
    let text: MarketText = w.env.anchor(&pda(&[MARKET_TEXT_SEED, &id]));
    assert!(text.consumed, "the staged text is used once");

    // The engine market exists, created by CPI with the registry's fields over the lister's.
    let d = w.env.data(&engine_market);
    let mk: &eros_engine::state::MarketAccount =
        bytemuck::from_bytes(&d[8..8 + std::mem::size_of::<eros_engine::state::MarketAccount>()]);
    assert_eq!((mk.market_id, mk.creator), (id, lister.pubkey()));
    assert_ne!(mk.listing_hash, [0; 32]);

    // The same id again: the core exists, nothing changes.
    let i = w.create(&lister.pubkey(), id, [0; 32], hash);
    assert!(w.env.send(&[i], &[&lister]).is_err(), "listed once");

    // Rule 2: a T inside the minimum horizon is BadTimes(1); nothing is committed.
    let id2 = [2u8; 32];
    let mut p2 = pack_for(&w, id2, now);
    p2.listing.tau = now + 60;
    p2.listing.window_end = now + 60;
    let h2 = w.stage(&lister, &p2);
    w.deposit(LEDGER_ASSERTION, BOND);
    let i = w.create(&lister.pubkey(), id2, [0; 32], h2);
    let logs = w
        .env
        .fails("create (T too soon)", &[i], &[&lister], "BadTimes");
    assert_eq!(logged(&logs, "BadTimes"), Some(1));
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!(t.total_committed, BOND, "a refused listing commits nothing");

    // Groups: the first market sets exclusivity; one that disagrees is refused.
    let grp = [77u8; 32];
    let id3 = [3u8; 32];
    let mut p3 = pack_for(&w, id3, now);
    p3.listing.group_id = grp;
    p3.listing.group_exclusive = true;
    let h3 = w.stage(&lister, &p3);
    let i = w.create(&lister.pubkey(), id3, grp, h3);
    w.env.ok("create_market (group)", &[i], &[&lister]);
    let gs: eros_oracle::Group = w.env.anchor(&pda(&[GROUP_SEED, &grp]));
    assert_eq!((gs.group_id, gs.exclusive), (grp, true));
    let id4 = [4u8; 32];
    let mut p4 = pack_for(&w, id4, now);
    p4.listing.group_id = grp;
    p4.listing.group_exclusive = false;
    let h4 = w.stage(&lister, &p4);
    w.deposit(LEDGER_ASSERTION, BOND);
    let i = w.create(&lister.pubkey(), id4, grp, h4);
    w.env
        .fails("create (group mismatch)", &[i], &[&lister], "GroupMismatch");
    let t: Treasury = w.env.anchor(&pda(&[TREASURY_SEED]));
    assert_eq!(t.total_committed, 2 * BOND, "markets 1 and 3");
}
