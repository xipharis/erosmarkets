//! CP07 audit fix 6: a staged listing text that `create_market` has not consumed can be closed by
//! the current lister or by governance, so a lister change never strands a `market_id`.
//! Journey: the first lister opens and partly stages a market's text; governance replaces the
//! lister; the new lister can neither stage into the old text nor reopen it; strangers, the
//! replaced lister and a wrong rent receiver are refused; the new lister closes it, the rent goes
//! back to whoever paid it, and the same `market_id` is staged afresh byte for byte. Governance can
//! close too, and a consumed text can never be closed (it is the record `create_market` used).
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::state::*;
use solana_signer::Signer;
use support::*;

fn text_pda(market: [u8; 32]) -> Pk {
    pda(&[MARKET_TEXT_SEED, &market])
}

fn begin(lister: &Pk, market: [u8; 32], total: u32) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::BeginListingText {
            lister: *lister,
            config: config_pda(),
            text: text_pda(market),
            system_program: solana_sdk_ids::system_program::id(),
        },
        ixn::BeginListingText {
            market_id: market,
            total_len: total,
        },
    )
}

fn stage(
    lister: &Pk,
    market: [u8; 32],
    offset: u32,
    bytes: &[u8],
) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::StageListingChunk {
            lister: *lister,
            config: config_pda(),
            text: text_pda(market),
            system_program: solana_sdk_ids::system_program::id(),
        },
        ixn::StageListingChunk {
            market_id: market,
            offset,
            bytes: bytes.to_vec(),
        },
    )
}

fn close(authority: &Pk, market: [u8; 32], rent_receiver: &Pk) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::CloseListingText {
            authority: *authority,
            config: config_pda(),
            text: text_pda(market),
            rent_receiver: *rent_receiver,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::CloseListingText { market_id: market },
    )
}

fn set_lister(gov: &Pk, lister: &Pk) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::Governed {
            governance: *gov,
            config: config_pda(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SetLister { lister: *lister },
    )
}

fn lamports(env: &Env, k: &Pk) -> u64 {
    env.svm.get_account(k).map(|a| a.lamports).unwrap_or(0)
}

#[test]
fn a_replaced_listers_unconsumed_text_is_closed_and_restaged() {
    let mut env = Env::new();
    env.initialize();
    let gov = env.governance.insecure_clone();
    let old = env.lister.insecure_clone();
    let stranger = kp();
    env.svm.airdrop(&stranger.pubkey(), 10_000_000_000).unwrap();

    // The first lister opens market M's text and stages 12,000 of its 12,500 bytes (past 10 KiB,
    // so the account has grown and holds more rent than it was created with).
    let m = [7u8; 32];
    let first: Vec<u8> = (0..12_500u32).map(|i| (i % 241) as u8).collect();
    let i = begin(&old.pubkey(), m, first.len() as u32);
    env.ok("begin (first lister)", &[i], &[&old]);
    for (n, chunk) in first[..12_000].chunks(900).enumerate() {
        let i = stage(&old.pubkey(), m, (n * 900) as u32, chunk);
        env.ok("stage (first lister)", &[i], &[&old]);
    }

    // Governance replaces the lister before any create_market.
    let new = kp();
    env.svm.airdrop(&new.pubkey(), 10_000_000_000).unwrap();
    let i = set_lister(&gov.pubkey(), &new.pubkey());
    env.ok("set_lister", &[i], &[&gov]);

    // The audit's stranding: the new lister can neither finish the old text nor reopen M.
    let i = stage(&new.pubkey(), m, 12_000, &first[12_000..]);
    env.fails(
        "stage (new lister, old text)",
        &[i],
        &[&new],
        "Unauthorized",
    );
    let i = begin(&new.pubkey(), m, 100);
    assert!(env.send(&[i], &[&new]).is_err(), "M's text is still open");

    // Who may close: not a stranger, not the replaced lister, not to a receiver other than the
    // payer of the rent.
    let i = close(&stranger.pubkey(), m, &old.pubkey());
    env.fails("close (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = close(&old.pubkey(), m, &old.pubkey());
    env.fails("close (replaced lister)", &[i], &[&old], "Unauthorized");
    let i = close(&new.pubkey(), m, &new.pubkey());
    env.fails("close (rent to the closer)", &[i], &[&new], "Unauthorized");
    assert!(
        env.svm.get_account(&text_pda(m)).is_some(),
        "refusals leave the text"
    );

    // The new lister closes it: every lamport it held goes back to the first lister, who paid.
    let held = lamports(&env, &text_pda(m));
    assert!(held > 0);
    let before = lamports(&env, &old.pubkey());
    let i = close(&new.pubkey(), m, &old.pubkey());
    env.ok("close (new lister)", &[i], &[&new]);
    assert_eq!(
        lamports(&env, &old.pubkey()),
        before + held,
        "rent back to its payer"
    );
    assert_eq!(lamports(&env, &text_pda(m)), 0, "the text account is gone");

    // The same market_id is now staged afresh by the new lister, byte for byte.
    let second: Vec<u8> = (0..3_000u32).map(|i| (i % 199) as u8 ^ 0x5a).collect();
    let i = begin(&new.pubkey(), m, second.len() as u32);
    env.ok("begin (new lister, reopened)", &[i], &[&new]);
    for (n, chunk) in second.chunks(900).enumerate() {
        let i = stage(&new.pubkey(), m, (n * 900) as u32, chunk);
        env.ok("stage (new lister, reopened)", &[i], &[&new]);
    }
    let t: MarketText = env.anchor(&text_pda(m));
    assert_eq!(
        (t.market_id, t.lister, t.total_len, t.consumed),
        (m, new.pubkey(), second.len() as u32, false)
    );
    let d = env.data(&text_pda(m));
    assert_eq!(
        &d[MARKET_TEXT_HEADER..],
        &second[..],
        "restaged byte for byte"
    );

    // Governance can close a text as well (the lister's key may be the thing that was lost).
    let g = [8u8; 32];
    let i = begin(&new.pubkey(), g, 50);
    env.ok("begin (second market)", &[i], &[&new]);
    let before = lamports(&env, &new.pubkey());
    let held = lamports(&env, &text_pda(g));
    let i = close(&gov.pubkey(), g, &new.pubkey());
    env.ok("close (governance)", &[i], &[&gov]);
    assert_eq!(lamports(&env, &new.pubkey()), before + held);
    assert_eq!(lamports(&env, &text_pda(g)), 0);

    // A consumed text is the record a market was listed from; nobody closes it. create_market does
    // not exist yet (CP07 piece 2), so the harness sets the `consumed` flag in place.
    let mut acc = env.svm.get_account(&text_pda(m)).unwrap();
    let at = MARKET_TEXT_HEADER - 1;
    assert_eq!(acc.data[at], 0, "consumed is the header's last byte");
    acc.data[at] = 1;
    env.svm.set_account(text_pda(m), acc).unwrap();
    let t: MarketText = env.anchor(&text_pda(m));
    assert!(t.consumed);
    let i = close(&new.pubkey(), m, &new.pubkey());
    env.fails("close (consumed, lister)", &[i], &[&new], "TextConsumed");
    let i = close(&gov.pubkey(), m, &new.pubkey());
    env.fails(
        "close (consumed, governance)",
        &[i],
        &[&gov],
        "TextConsumed",
    );
    assert!(env.svm.get_account(&text_pda(m)).is_some());
}
