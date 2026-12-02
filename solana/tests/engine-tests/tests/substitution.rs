//! CP05 account-substitution table, generated from the IDL. A tour drives every instruction in a
//! state where it is valid; the first time each instruction is sent, the harness first replays it
//! with each account substituted: a random account, the other market's account in the same role,
//! another writable account of the same instruction (duplicate), a cleared signer or writable
//! flag, a token account of a foreign mint. Every substitution must be refused with an outcome
//! other than the unmodified call's. An instruction the IDL lists but the tour never reaches
//! fails the test, so new instructions are covered automatically.
mod support;

use solana_signer::Signer;
use support::leverage::{feed_sealed, quote};
use support::*;

#[test]
fn every_instruction_refuses_every_substituted_account() {
    let mut env = Env::new();
    env.attack = Some(Attack::default());
    support::tour::tour(&mut env);
    let atk = env.attack.take().unwrap();
    let all: std::collections::BTreeSet<String> = idl()["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap().to_string())
        .collect();
    let missing: Vec<_> = all.difference(&atk.seen).collect();
    println!(
        "substitutions tried: {} over {} instructions",
        atk.tried,
        atk.seen.len()
    );
    assert!(
        missing.is_empty(),
        "instructions the tour never attacked: {missing:?}"
    );
    assert!(
        atk.accepted.is_empty(),
        "substitutions not refused:\n{}",
        atk.accepted.join("\n")
    );

    // The general tour cannot activate pricing without sealed two-sided book history.
    // Reach that state first, then attack the successful call (and a successful touch).
    let mut env = Env::new();
    let (k, ws) = env.trading_market(1, 128);
    let other = env.new_market(2, 128);
    quote(&mut env, &k, &ws[0], &mut Vec::new(), 500, 500);
    let now = env.now();
    feed_sealed(&mut env, &k, now + 10, now + 80, Q / 2);
    let mut atk = Attack::default();
    atk.other.extend([
        (k.market, other.market),
        (k.traders.pubkey(), other.traders.pubkey()),
        (k.observations.pubkey(), other.observations.pubkey()),
        (k.reserve.pubkey(), other.reserve.pubkey()),
    ]);
    env.attack = Some(atk);
    let i = env.ix_keep(&k, eros_engine::instruction::ActivatePricing {});
    env.ok("activate_pricing", &[i], &[]);
    let i = env.ix_keep(&k, eros_engine::instruction::Touch { trader: 1 });
    env.ok("touch", &[i], &[]);
    // Conversion is disabled in v1 on both chains: no successful state exists. Account
    // validation must still precede that deliberate economic refusal.
    let i = env.ix_keep(&k, eros_engine::instruction::SelectConversionMode {});
    assert_eq!(
        env.probe("select_conversion_mode", &[i], &[]),
        "ConversionDisabled"
    );
    let atk = env.attack.unwrap();
    assert_eq!(atk.seen.len(), 3);
    assert!(
        atk.accepted.is_empty(),
        "substitutions not refused: {:?}",
        atk.accepted
    );
}
