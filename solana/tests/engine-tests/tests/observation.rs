//! SD-08: an index observation is signed over the engine's digest, which binds the market (its
//! program-derived address, hence also the program and cluster deployment). A signature made
//! for one market is refused by another even when every field is otherwise valid there.
mod support;

use solana_signer::Signer;
use support::*;

#[test]
fn observation_signed_for_other_market_or_cluster_is_rejected() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 64);
    let other = env.new_market(2, 64);
    let (lp, lp_t) = env.wallet(20_000);
    let i = env.ix_deposit(&lp.pubkey(), &lp_t, 20_000 * USDC);
    env.ok("deposit", &[i], &[&lp]);
    let gov = env.governance.insecure_clone();
    for m in [&k, &other] {
        let i = env.ix_allocate_reserve(&lp.pubkey(), m, 10_000 * USDC);
        env.ok("allocate_reserve", &[i], &[&lp]);
        let i = env.ix_activate_market(&gov.pubkey(), m);
        env.ok("activate_market", &[i], &[&gov]);
    }
    let t = env.now() as u64;
    let signer = env.index_signer.insecure_clone();
    // An observation that is valid for `k` (its own market id), signed over `other`'s digest.
    let o = env.observation(&k, 1, t, Q / 2);
    let wrong = observation_digest(&other.market, &o);
    let sig: [u8; 64] = signer.sign_message(&wrong).as_ref().try_into().unwrap();
    let mut ixs = env.ix_observe(&k, o.clone(), &signer);
    ixs[0] = solana_ed25519_program::new_ed25519_instruction_with_signature(
        &wrong,
        &sig,
        &signer.pubkey().to_bytes(),
    );
    env.fails("submit_observation", &ixs, &[], "BadSignatureInstruction");
    // The correctly signed one is accepted, once.
    let ixs = env.ix_observe(&k, o.clone(), &signer);
    env.ok("submit_observation", &ixs, &[]);
    assert_eq!(env.engine(&k.market).price.source_last_sequence, 1);
    assert_eq!(env.engine(&other.market).price.source_last_sequence, 0);
}
