//! SD-08: an index observation is signed over `sha256(domain || encoding)` with
//! `domain = sha256("eros:" || "observation" || program_id || cluster_tag || version)`, the
//! cluster tag read from `Global`, so a signature made on one cluster (or for another market,
//! whose id is in the encoding) is refused here even when every field is otherwise valid.
mod support;

use solana_signer::Signer;
use support::*;

/// A deployment whose `Global` carries `cluster`, with one activated market.
fn deployment(cluster: [u8; 32]) -> (Env, MarketKeys) {
    let mut env = Env::new();
    env.cluster_tag = cluster;
    env.init_global();
    let k = env.new_market(1, 64);
    let (lp, lp_t) = env.wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    (env, k)
}

/// The submission of `o` with a signature over `digest` (ed25519 instruction first).
#[allow(clippy::result_large_err)] // LiteSVM's failure metadata
fn submit_signed(
    env: &mut Env,
    k: &MarketKeys,
    o: eros_engine::ObservationArgs,
    digest: [u8; 32],
) -> TxResult {
    let signer = env.index_signer.insecure_clone();
    let sig: [u8; 64] = signer.sign_message(&digest).as_ref().try_into().unwrap();
    let mut ixs = env.ix_observe(k, o, &signer);
    ixs[0] = solana_ed25519_program::new_ed25519_instruction_with_signature(
        &digest,
        &sig,
        &signer.pubkey().to_bytes(),
    );
    env.send("submit_observation", &ixs, &[])
}

#[test]
fn observation_signed_for_other_market_or_cluster_is_rejected() {
    let (mut b, kb) = deployment(CLUSTER_B);
    let t = b.now() as u64;
    let o = b.observation(&kb, 1, t, Q / 2);
    // Signed under cluster A, submitted to the deployment on cluster B.
    let e = submit_signed(&mut b, &kb, o.clone(), observation_digest(&CLUSTER_A, &o))
        .expect_err("cluster A signature");
    assert_eq!(err_name(&e), "BadSignature");
    // A valid signature over different observation bytes cannot authorize this payload.
    let mut changed = o.clone();
    changed.sequence = 2;
    let e = submit_signed(&mut b, &kb, changed, observation_digest(&CLUSTER_B, &o))
        .expect_err("signature over another sequence");
    assert_eq!(err_name(&e), "BadSignature");
    // Another market's observation signed under B: its market id is not this market's.
    let mut other = o.clone();
    other.market_id = [9; 32];
    let e = submit_signed(
        &mut b,
        &kb,
        other.clone(),
        observation_digest(&CLUSTER_B, &other),
    )
    .expect_err("other market");
    assert_eq!(err_name(&e), "WrongMarket");
    assert_eq!(b.engine(&kb.market).price.source_last_sequence, 0);
    // Under B it is accepted on B; the same bytes signed under A are accepted on A.
    submit_signed(&mut b, &kb, o.clone(), observation_digest(&CLUSTER_B, &o)).expect("cluster B");
    assert_eq!(b.engine(&kb.market).price.source_last_sequence, 1);
    let (mut a, ka) = deployment(CLUSTER_A);
    let o = a.observation(&ka, 1, a.now() as u64, Q / 2);
    submit_signed(&mut a, &ka, o.clone(), observation_digest(&CLUSTER_A, &o)).expect("cluster A");
    assert_eq!(a.engine(&ka.market).price.source_last_sequence, 1);
    // `Global` records the tag it was initialised with.
    let g: eros_engine::state::Global = a.anchor(&global_pda());
    assert_eq!(g.cluster_tag, CLUSTER_A);
}
