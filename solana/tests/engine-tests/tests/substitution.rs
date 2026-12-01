//! CP05 account-substitution table, generated from the IDL. A tour drives every instruction in a
//! state where it is valid; the first time each instruction is sent, the harness first replays it
//! with each account substituted: a random account, the other market's account in the same role,
//! another writable account of the same instruction (duplicate), a cleared signer or writable
//! flag, a token account of a foreign mint. Every substitution must be refused with an outcome
//! other than the unmodified call's. An instruction the IDL lists but the tour never reaches
//! fails the test, so new instructions are covered automatically.
mod support;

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
}
