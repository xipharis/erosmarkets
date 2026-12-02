//! CP07 piece 1b: the registry's governance and staging, on the SBF build.
//! Only the upgrade authority binds the roles, once. Globals are append-only: an invalid version
//! is refused with the EVM `BadGlobals` code and leaves nothing behind, and every earlier version
//! stays readable. Providers are keyed by keccak256(host) and the program checks the binding.
//! Categories stamp `validatedAt` when validated and clear it otherwise. The lister alone stages a
//! market's listing text, in transaction-sized chunks past the 10 KiB a PDA starts with, byte for
//! byte, inside the length its first chunk declared; a new lister takes over at once.
#![allow(clippy::cast_possible_truncation, clippy::arithmetic_side_effects)]
mod support;

use eros_oracle::instruction as ixn;
use eros_oracle::state::*;
use solana_signer::Signer;
use support::*;

fn governed(
    governance: &Pk,
    data: impl anchor_lang::InstructionData,
) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::Governed {
            governance: *governance,
            config: config_pda(),
            event_authority: event_authority(),
            program: id(),
        },
        data,
    )
}

fn begin(lister: &Pk, market: [u8; 32], total: u32) -> solana_instruction::Instruction {
    ix(
        eros_oracle::accounts::BeginListingText {
            lister: *lister,
            config: config_pda(),
            text: pda(&[MARKET_TEXT_SEED, &market]),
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
            text: pda(&[MARKET_TEXT_SEED, &market]),
            system_program: solana_sdk_ids::system_program::id(),
        },
        ixn::StageListingChunk {
            market_id: market,
            offset,
            bytes: bytes.to_vec(),
        },
    )
}

#[test]
fn governance_globals_providers_categories_and_staged_listing_text() {
    let mut env = Env::new();
    // Only the program's upgrade authority initialises, once.
    let stranger = kp();
    env.svm.airdrop(&stranger.pubkey(), 1_000_000_000).unwrap();
    let i = env.ix_initialize(&stranger.pubkey(), env.oracle_args());
    env.fails("initialize (stranger)", &[i], &[&stranger], "Unauthorized");
    env.initialize();
    let i = env.ix_initialize(&env.upgrade.pubkey(), env.oracle_args());
    let up = env.upgrade.insecure_clone();
    assert!(env.send(&[i], &[&up]).is_err(), "initialised once");
    let c: OracleConfig = env.anchor(&config_pda());
    assert_eq!(
        (c.governance, c.lister, c.globals_version),
        (env.governance.pubkey(), env.lister.pubkey(), 0)
    );

    // Globals: governance only; the testnet globals are version 1.
    let gov = env.governance.insecure_clone();
    let g1 = testnet_globals();
    let i = env.ix_set_globals(&stranger.pubkey(), 1, g1);
    env.fails("set_globals (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = env.ix_set_globals(&gov.pubkey(), 1, g1);
    env.ok("set_globals v1", &[i], &[&gov]);
    // A version breaking rule 6 (liveness floor below 60) is refused with code 6; nothing changes.
    let mut bad = g1;
    bad.t_min_secs = 59;
    let i = env.ix_set_globals(&gov.pubkey(), 2, bad);
    let logs = env.fails("set_globals (bad)", &[i], &[&gov], "BadGlobals");
    assert!(
        logs.iter().any(|l| l.contains("BadGlobals(6)")),
        "{logs:#?}"
    );
    assert!(env.svm.get_account(&globals_pda(2)).is_none());
    assert_eq!(env.anchor::<OracleConfig>(&config_pda()).globals_version, 1);
    // Version 2 appends; version 1 is still there, unchanged.
    let mut g2 = g1;
    g2.max_claim_bytes = 8_192;
    let i = env.ix_set_globals(&gov.pubkey(), 2, g2);
    env.ok("set_globals v2", &[i], &[&gov]);
    let v1: GlobalsAccount = env.anchor(&globals_pda(1));
    let v2: GlobalsAccount = env.anchor(&globals_pda(2));
    assert_eq!((v1.version, v1.globals), (1, g1));
    assert_eq!((v2.version, v2.globals), (2, g2));
    assert_eq!(env.anchor::<OracleConfig>(&config_pda()).globals_version, 2);

    // Providers: the PDA is keccak256(host); a hash that is not the host's is refused.
    let host = b"statsapi.mlb.com".to_vec();
    let h = keccak(&[&host]);
    let set_provider = |env: &Env, hash: [u8; 32], allowed: bool| {
        ix(
            eros_oracle::accounts::SetProvider {
                governance: env.governance.pubkey(),
                config: config_pda(),
                provider: pda(&[PROVIDER_SEED, &hash]),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetProvider {
                host_hash: hash,
                host: host.clone(),
                allowed,
            },
        )
    };
    let wrong = keccak(&[b"other.example.com"]);
    let i = set_provider(&env, wrong, true);
    env.fails("set_provider (wrong hash)", &[i], &[&gov], "HashMismatch");
    let i = set_provider(&env, h, true);
    env.ok("set_provider", &[i], &[&gov]);
    assert!(env.anchor::<Provider>(&pda(&[PROVIDER_SEED, &h])).allowed);
    let i = set_provider(&env, h, false);
    env.ok("set_provider (off)", &[i], &[&gov]);
    assert!(!env.anchor::<Provider>(&pda(&[PROVIDER_SEED, &h])).allowed);

    // Auth refs and categories.
    let auth = keccak(&[b"SPORTSDATA_V1"]);
    let i = ix(
        eros_oracle::accounts::SetAuthRef {
            governance: gov.pubkey(),
            config: config_pda(),
            auth: pda(&[AUTH_REF_SEED, &auth]),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::SetAuthRef {
            auth_ref: auth,
            known: true,
        },
    );
    env.ok("set_auth_ref", &[i], &[&gov]);
    assert!(env.anchor::<AuthRef>(&pda(&[AUTH_REF_SEED, &auth])).known);
    let cat = [6u8; 32];
    let set_cat = |validated: bool| {
        ix(
            eros_oracle::accounts::SetCategory {
                governance: gov.pubkey(),
                config: config_pda(),
                category: pda(&[CATEGORY_SEED, &cat]),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetCategory {
                category_id: cat,
                gate_hash: [9; 32],
                u95_bps: 250,
                sample_n: 150,
                validated,
            },
        )
    };
    env.ok("set_category", &[set_cat(true)], &[&gov]);
    let c: Category = env.anchor(&pda(&[CATEGORY_SEED, &cat]));
    assert_eq!((c.validated, c.validated_at), (true, env.now() as u64));
    env.set_time(env.now() + 600);
    env.ok("set_category (revalidated)", &[set_cat(true)], &[&gov]);
    let c: Category = env.anchor(&pda(&[CATEGORY_SEED, &cat]));
    assert_eq!(
        c.validated_at,
        env.now() as u64,
        "a changed validated category restarts its clock"
    );
    env.ok("set_category (unvalidated)", &[set_cat(false)], &[&gov]);
    let c: Category = env.anchor(&pda(&[CATEGORY_SEED, &cat]));
    assert_eq!((c.validated, c.validated_at), (false, 0));

    // Listing text: the lister stages 15,000 bytes in 768-byte chunks (the PDA grows past 10 KiB).
    let market = [1u8; 32];
    let text: Vec<u8> = (0..15_000u32).map(|i| (i % 251) as u8).collect();
    let total = text.len() as u32;
    let lister = env.lister.insecure_clone();
    let i = begin(&stranger.pubkey(), market, total);
    env.fails("begin (stranger)", &[i], &[&stranger], "Unauthorized");
    let i = begin(&lister.pubkey(), market, 65 * 1024 + 1);
    env.fails("begin (over 64 KiB)", &[i], &[&lister], "BadArgument");
    let i = begin(&lister.pubkey(), market, total);
    env.ok("begin_listing_text", &[i], &[&lister]);
    let i = stage(&stranger.pubkey(), market, 0, &text[..10]);
    env.fails("stage (stranger)", &[i], &[&stranger], "Unauthorized");
    for (n, chunk) in text.chunks(768).enumerate() {
        let i = stage(&lister.pubkey(), market, (n * 768) as u32, chunk);
        env.ok("stage_listing_chunk", &[i], &[&lister]);
    }
    let i = stage(&lister.pubkey(), market, total - 5, &[1; 10]);
    env.fails(
        "stage (past the declared end)",
        &[i],
        &[&lister],
        "BadArgument",
    );
    let i = begin(&lister.pubkey(), market, total);
    assert!(
        env.send(&[i], &[&lister]).is_err(),
        "a market's text opens once"
    );
    let d = env.data(&pda(&[MARKET_TEXT_SEED, &market]));
    assert_eq!(&d[MARKET_TEXT_HEADER..], &text[..], "staged byte for byte");
    let t: MarketText = env.anchor(&pda(&[MARKET_TEXT_SEED, &market]));
    assert_eq!(
        (t.market_id, t.total_len, t.consumed),
        (market, total, false)
    );

    // A new lister takes over at once; the old one can no longer stage.
    let new = kp();
    env.svm.airdrop(&new.pubkey(), 10_000_000_000).unwrap();
    let i = governed(
        &gov.pubkey(),
        ixn::SetLister {
            lister: new.pubkey(),
        },
    );
    env.ok("set_lister", &[i], &[&gov]);
    let i = begin(&lister.pubkey(), [2; 32], 10);
    env.fails("begin (old lister)", &[i], &[&lister], "Unauthorized");
    let i = begin(&new.pubkey(), [2; 32], 10);
    env.ok("begin (new lister)", &[i], &[&new]);
    let i = stage(&new.pubkey(), [2; 32], 0, &[1; 10]);
    env.ok("stage (new lister)", &[i], &[&new]);
    let i = governed(
        &stranger.pubkey(),
        ixn::SetFactory {
            factory: Pk::new_unique(),
        },
    );
    env.fails("set_factory (stranger)", &[i], &[&stranger], "Unauthorized");
}
