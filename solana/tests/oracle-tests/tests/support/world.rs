//! Shared CP07 world: the oracle, venue and engine deployed and bound, a funded treasury, and
//! listing packs (pieces 1c onwards).
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::arithmetic_side_effects
)]

use super::*;
use anchor_lang::AnchorSerialize;
use eros_oracle::instruction as ixn;
use eros_oracle::state::*;
use eros_oracle::{
    AiConfigArgs, FeedSpecArgs, ListingArgs, ListingPack, ListingText, VenueConfigArgs,
    COMMITMENT_SEED, GROUP_SEED, MARKET_CORE_SEED, REGISTRY_SIGNER_SEED, RESOLUTION_SEED,
    RESOLUTION_SIGNER_SEED, TREASURY_SEED, TREASURY_TOKEN_SEED,
};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_signer::Signer;

pub const HOST: &[u8] = b"api.example-sports.com";
pub const TEMPLATE: &[u8] = b"Eros Markets market {{MARKET_ID}} (chain {{CHAIN_ID}}, oracle {{ORACLE}}).\nQuestion: {{QUESTION}}\nRules: {{RULES}}\nScheduled time T: {{TAU_UTC}} ({{TAU_UNIX}})\nAsserted outcome: {{OUTCOME}}\nEvidence: {{EVIDENCE}}, keccak256 {{EVIDENCE_HASH}}";
/// The bond at the OI cap, by hand: ceil(2,000,000 lots x 1,000 atoms x 1,112 bps / 10,000) =
/// 222,400,000 atoms, above the 2,000,000 minimum bond and the venue's 1,000,000.
pub const BOND: u64 = 222_400_000;

pub fn engine_pda(seeds: &[&[u8]]) -> Pk {
    Pk::find_program_address(seeds, &eros_engine::ID).0
}

pub fn venue_pda() -> Pk {
    Pk::find_program_address(&[eros_venue::VENUE_SEED], &eros_venue::ID).0
}

pub fn listing(id: [u8; 32], now: u64) -> ListingPack {
    let listing = ListingArgs {
        market_id: id,
        window_start: now,
        window_end: now + 86_400,
        tau: now + 86_400,
        group_id: [0; 32],
        group_exclusive: false,
        has_feed: true,
        ai: AiConfigArgs {
            model_id_hashes: [[1; 32], [2; 32], [3; 32]],
            prompt_hash: [4; 32],
            calibrator_hash: [5; 32],
            category_id: [6; 32],
            high_conf_bps: 9_000,
        },
        uma: VenueConfigArgs {
            bond_currency: Pk::default(), // set per test to the bond mint
            min_bond: 2_000_000,
            bond_bps: 1_112,
            liveness_l1: 120,
            liveness_auto: 120,
            liveness_reviewed: 300,
        },
        l2_deadline_secs: 600,
        // >= T - now + 3,600 = 90,000 (the engine gate) and <= 604,800.
        void_secs: 100_000,
        monitor: Pk::new_from_array([9; 32]),
        oi_cap_lots: 2_000_000,
        dry_run_hash: [10; 32],
        ambiguity_log_hash: [11; 32],
    };
    let text = ListingText {
        question: b"Will the home team score at least two runs?".to_vec(),
        rules: b"YES if the final home score is at least 2.".to_vec(),
        claim_template: TEMPLATE.to_vec(),
        allow_list: vec![HOST.to_vec()],
        feed: FeedSpecArgs {
            url_template: b"https://api.example-sports.com/v1/events/{id}".to_vec(),
            url_param: b"evt_1".to_vec(),
            final_path: b"event.status".to_vec(),
            final_value: b"FINAL".to_vec(),
            value_path: b"event.home".to_vec(),
            value_type: 1,
            op: 3,
            target: b"2".to_vec(),
            buffer_secs: 300,
            l1_timeout_secs: 600,
            ..FeedSpecArgs::default()
        },
    };
    let w = |v: u128| {
        let mut b = [0u8; 32];
        b[..16].copy_from_slice(&v.to_le_bytes());
        b
    };
    let engine = eros_engine::instructions::factory::ListingArgs {
        market_id: [0; 32],      // the registry's fields are set by create_market
        token: Pk::default(),    // the lister's: the bond mint (set per test)
        registry: Pk::default(), // the registry's: set by create_market
        resolution_authority: Pk::default(),
        monitor: Pk::default(),
        governance: Pk::default(), // the lister's: the engine's governance (set per test)
        source_hash: [0; 32],
        rules_hash: [0; 32],
        index_source_id: [2; 32],
        index_signer: Pk::new_from_array([3; 32]),
        index_rules_hash: [3; 32],
        scheduled_t: 0,
        listed_at: 0,
        capture_grace_secs: 0,
        void_secs: 0,
        min_order_lots: 1,
        max_order_lots: u64::from(u32::MAX),
        max_liq_lots_per_slot: 10_000_000,
        fallback_price_wad: [0; 32],
        deployment_cap_x: w(5),
        depth_n_lots: w(500),
        max_spread_wad: w(50_000_000_000_000_000),
        bootstrap_band_wad: w(50_000_000_000_000_000),
        max_traders: 1024,
        fallback_listed: 0,
        template: 0,
        funding_enabled: 0,
    };
    ListingPack {
        listing: Box::new(listing),
        text,
        engine: Box::new(engine),
    }
}

pub struct World {
    pub env: Env,
    pub funder: Keypair,
    pub funder_token: Pk,
    /// The listings' monitor (the engine's `requestReduceOnly` caller).
    pub monitor: Keypair,
    /// Trust set 1: its runner attestor, committee (ascending) and watchdog.
    pub attestor: Keypair,
    pub committee: Vec<Keypair>,
    pub watchdog: Keypair,
    pub arbiter: Keypair,
}

/// A live engine market's large accounts.
pub struct Live {
    pub id: [u8; 32],
    pub market: Pk,
    pub book: Pk,
    pub traders: Pk,
    pub observations: Pk,
    pub reserve: Pk,
}

impl World {
    pub fn new() -> Self {
        let mut env = Env::new();
        env.initialize();
        let gov = env.governance.insecure_clone();
        let usdc = env.usdc;
        // The engine binds the registry's and the resolution oracle's PDAs (MAPPING `create_market`).
        let up = env.upgrade.insecure_clone();
        let treasury_key = kp().pubkey();
        let args = eros_engine::GlobalArgs {
            governance: gov.pubkey(),
            treasury: treasury_key,
            registry: pda(&[REGISTRY_SIGNER_SEED]),
            resolution_authority: pda(&[RESOLUTION_SIGNER_SEED]),
            backstop_allocator: gov.pubkey(),
            pricing_profile: 1,
            cluster_tag: [42; 32],
        };
        let i = Instruction {
            program_id: eros_engine::ID,
            accounts: anchor_lang::ToAccountMetas::to_account_metas(
                &eros_engine::accounts::InitializeGlobal {
                    payer: env.payer.pubkey(),
                    upgrade_authority: up.pubkey(),
                    program: eros_engine::ID,
                    program_data: programdata_of(&eros_engine::ID),
                    global: engine_pda(&[eros_engine::state::GLOBAL_SEED]),
                    collateral_vault: engine_pda(&[eros_engine::state::VAULT_SEED]),
                    vault_token: engine_pda(&[
                        eros_engine::state::VAULT_SEED,
                        eros_engine::state::VAULT_TOKEN_SEED,
                    ]),
                    mint: usdc,
                    treasury_vault: engine_pda(&[
                        eros_engine::state::VAULT_ACCOUNT_SEED,
                        treasury_key.as_ref(),
                    ]),
                    token_program: anchor_spl::token::ID,
                    system_program: solana_sdk_ids::system_program::id(),
                },
                None,
            ),
            data: anchor_lang::InstructionData::data(&eros_engine::instruction::InitializeGlobal {
                args,
            }),
        };
        env.ok("engine initialize_global", &[i], &[&up]);

        // Registry: globals, factory, provider.
        let i = env.ix_set_globals(&gov.pubkey(), 1, testnet_globals());
        env.ok("set_globals", &[i], &[&gov]);
        let i = ix(
            eros_oracle::accounts::Governed {
                governance: gov.pubkey(),
                config: config_pda(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetFactory {
                factory: eros_engine::ID,
            },
        );
        env.ok("set_factory", &[i], &[&gov]);
        let h = keccak(&[HOST]);
        let i = ix(
            eros_oracle::accounts::SetProvider {
                governance: gov.pubkey(),
                config: config_pda(),
                provider: pda(&[PROVIDER_SEED, &h]),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetProvider {
                host_hash: h,
                host: HOST.to_vec(),
                allowed: true,
            },
        );
        env.ok("set_provider", &[i], &[&gov]);

        // The venue (minimum bond 1 USDC) and an active trust set naming it.
        let arbiter = kp();
        env.init_venue(&usdc, &arbiter.pubkey(), 1_000_000);
        let watchdog = kp();
        let wd = watchdog.pubkey();
        let attestor = kp();
        let mut committee: Vec<Keypair> = (0..3).map(|_| kp()).collect();
        committee.sort_by_key(|k| k.pubkey().to_bytes());
        let t = TrustSetInput {
            forwarder: kp().pubkey(),
            forwarder_state: kp().pubkey(),
            production: true,
            workflow_ids: [[7; 32], [0; 32]],
            workflow_owner: [9; 20],
            workflow_name: [0; 10],
            runner_attestor: attestor.pubkey(),
            committee: committee.iter().map(|k| k.pubkey()).collect(),
            threshold: 2,
            watchdog: wd,
            venue: eros_venue::ID,
        };
        let set = pda(&[TRUST_SET_SEED, &1u32.to_le_bytes()]);
        let i = ix(
            eros_oracle::accounts::CreateTrustSet {
                governance: gov.pubkey(),
                config: config_pda(),
                trust_set: set,
                watchdog: pda(&[WATCHDOG_SEED, wd.as_ref()]),
                venue_config: venue_pda(),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::CreateTrustSet { t },
        );
        env.ok("create_trust_set", &[i], &[&gov]);
        let i = ix(
            eros_oracle::accounts::ActivateTrustSet {
                governance: gov.pubkey(),
                config: config_pda(),
                trust_set: set,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::ActivateTrustSet {},
        );
        env.ok("activate_trust_set", &[i], &[&gov]);

        // The treasury.
        let i = ix(
            eros_oracle::accounts::InitializeTreasury {
                governance: gov.pubkey(),
                config: config_pda(),
                treasury: pda(&[TREASURY_SEED]),
                treasury_token: pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
                usdc,
                token_program: anchor_spl::token::ID,
                system_program: solana_sdk_ids::system_program::id(),
            },
            ixn::InitializeTreasury {},
        );
        env.ok("initialize_treasury", &[i], &[&gov]);
        let funder = kp();
        env.fund(funder.pubkey(), 10_000_000_000);
        let funder_token = env.token_account(&usdc, &funder.pubkey(), 1_000_000_000);
        let monitor = kp();
        env.fund(monitor.pubkey(), 10_000_000_000);
        // The listings' category, validated now for their gate (before any halt).
        let ai = listing([0; 32], 0).listing.ai;
        let gate = eros_oracle_core::registry::gate_hash(
            &eros_oracle_core::types::AiConfig {
                model_id_hashes: ai.model_id_hashes,
                prompt_hash: ai.prompt_hash,
                calibrator_hash: ai.calibrator_hash,
                category_id: ai.category_id,
                high_conf_bps: ai.high_conf_bps,
            },
            keccak,
        );
        let g = testnet_globals();
        let gov = env.governance.insecure_clone();
        let i = ix(
            eros_oracle::accounts::SetCategory {
                governance: gov.pubkey(),
                config: config_pda(),
                category: pda(&[CATEGORY_SEED, &ai.category_id]),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetCategory {
                category_id: ai.category_id,
                gate_hash: gate,
                u95_bps: g.delta_pmax_bps,
                sample_n: g.n_min,
                validated: true,
            },
        );
        env.ok("set_category", &[i], &[&gov]);
        for k in [&watchdog, &arbiter] {
            env.fund(k.pubkey(), 10_000_000_000);
        }
        World {
            env,
            funder,
            funder_token,
            monitor,
            attestor,
            committee,
            watchdog,
            arbiter,
        }
    }

    pub fn deposit(&mut self, ledger: u8, amount: u64) {
        let i = ix(
            eros_oracle::accounts::Deposit {
                from: self.funder.pubkey(),
                from_token: self.funder_token,
                treasury: pda(&[TREASURY_SEED]),
                treasury_token: pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
                token_program: anchor_spl::token::ID,
                event_authority: event_authority(),
                program: id(),
            },
            ixn::Deposit { ledger, amount },
        );
        let f = self.funder.insecure_clone();
        self.env.ok("deposit", &[i], &[&f]);
    }

    /// Stage `p` for its market id (opened and written by `lister`); returns its keccak256.
    pub fn stage(&mut self, lister: &Keypair, p: &ListingPack) -> [u8; 32] {
        let mut bytes = Vec::new();
        p.serialize(&mut bytes).unwrap();
        let id = p.listing.market_id;
        let text = pda(&[MARKET_TEXT_SEED, &id]);
        let i = ix(
            eros_oracle::accounts::BeginListingText {
                lister: lister.pubkey(),
                config: config_pda(),
                text,
                system_program: solana_sdk_ids::system_program::id(),
            },
            ixn::BeginListingText {
                market_id: id,
                total_len: bytes.len() as u32,
            },
        );
        self.env.ok("begin_listing_text", &[i], &[lister]);
        for (n, chunk) in bytes.chunks(768).enumerate() {
            let i = ix(
                eros_oracle::accounts::StageListingChunk {
                    lister: lister.pubkey(),
                    config: config_pda(),
                    text,
                    system_program: solana_sdk_ids::system_program::id(),
                },
                ixn::StageListingChunk {
                    market_id: id,
                    offset: (n * 768) as u32,
                    bytes: chunk.to_vec(),
                },
            );
            self.env.ok("stage_listing_chunk", &[i], &[lister]);
        }
        keccak(&[&bytes])
    }

    pub fn create(
        &self,
        lister: &Pk,
        mid: [u8; 32],
        group: [u8; 32],
        hash: [u8; 32],
    ) -> Instruction {
        let id_ = mid;
        let c: OracleConfig = self.env.anchor(&config_pda());
        let mut i = ix(
            eros_oracle::accounts::CreateMarket {
                lister: *lister,
                config: config_pda(),
                globals: globals_pda(c.globals_version),
                trust_set: pda(&[TRUST_SET_SEED, &c.active_trust_set_id.to_le_bytes()]),
                venue_config: venue_pda(),
                text: pda(&[MARKET_TEXT_SEED, &id_]),
                core: pda(&[MARKET_CORE_SEED, &id_]),
                resolution: pda(&[RESOLUTION_SEED, &id_]),
                group: if group == [0; 32] {
                    solana_sdk_ids::system_program::id()
                } else {
                    pda(&[GROUP_SEED, &group])
                },
                treasury: pda(&[TREASURY_SEED]),
                commitment: pda(&[COMMITMENT_SEED, &id_]),
                registry_signer: pda(&[REGISTRY_SIGNER_SEED]),
                engine_global: engine_pda(&[eros_engine::state::GLOBAL_SEED]),
                engine_market: engine_pda(&[eros_engine::state::MARKET_SEED, &id_]),
                engine_program: eros_engine::ID,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::CreateMarket {
                market_id: id_,
                text_hash: hash,
                book_capacity: 256,
            },
        );
        // A group account is created by its first market: writable.
        if group != [0; 32] {
            let g = pda(&[GROUP_SEED, &group]);
            for m in i.accounts.iter_mut().filter(|m| m.pubkey == g) {
                m.is_writable = true;
            }
        }
        // Rule 4: one Provider PDA per allow-list host, in order.
        i.accounts
            .push(solana_instruction::AccountMeta::new_readonly(
                pda(&[PROVIDER_SEED, &keccak(&[HOST])]),
                false,
            ));
        i
    }
}

/// `listing(id, now)` with this deployment's bond mint and engine governance.
pub fn pack_for(w: &World, id: [u8; 32], now: u64) -> ListingPack {
    let mut p = listing(id, now);
    p.listing.uma.bond_currency = w.env.usdc;
    p.engine.token = w.env.usdc;
    p.engine.governance = w.env.governance.pubkey();
    p.listing.monitor = w.monitor.pubkey();
    p
}

pub fn logged(logs: &[String], name: &str) -> Option<u8> {
    logs.iter().find_map(|l| {
        let i = l.find(&format!("{name}("))?;
        l[i + name.len() + 1..].split(')').next()?.parse().ok()
    })
}

impl World {
    /// Stage and list `p` (funding the ASSERTION ledger for its bond), then bind the engine
    /// market's large accounts (`init_market_accounts`, by the lister who created it).
    pub fn list_live(&mut self, p: &ListingPack) -> Live {
        self.list_live_with_provider(p, HOST)
    }

    pub fn list_live_with_provider(&mut self, p: &ListingPack, host: &[u8]) -> Live {
        let lister = self.env.lister.insecure_clone();
        let id = p.listing.market_id;
        let hash = self.stage(&lister, p);
        self.deposit(eros_oracle::LEDGER_ASSERTION, BOND);
        let group = p.listing.group_id;
        let mut i = self.create(&lister.pubkey(), id, group, hash);
        i.accounts.last_mut().unwrap().pubkey = pda(&[PROVIDER_SEED, &keccak(&[host])]);
        self.env.ok("create_market", &[i], &[&lister]);
        let ks: Vec<Keypair> = (0..4).map(|_| kp()).collect();
        let sizes = [
            eros_engine::state::book_bytes(256),
            eros_engine::state::table_bytes(0),
            eros_engine::state::OBS_BYTES,
            eros_engine::state::RESERVE_BYTES,
        ];
        let mut ixs = Vec::new();
        for (k, len) in ks.iter().zip(sizes) {
            let rent = self.env.svm.minimum_balance_for_rent_exemption(len);
            ixs.push(
                anchor_lang::solana_program::system_instruction::create_account(
                    &lister.pubkey(),
                    &k.pubkey(),
                    rent,
                    len as u64,
                    &eros_engine::ID,
                ),
            );
        }
        let market = engine_pda(&[eros_engine::state::MARKET_SEED, &id]);
        ixs.push(Instruction {
            program_id: eros_engine::ID,
            accounts: anchor_lang::ToAccountMetas::to_account_metas(
                &eros_engine::accounts::InitMarketAccounts {
                    creator: lister.pubkey(),
                    global: engine_pda(&[eros_engine::state::GLOBAL_SEED]),
                    collateral_vault: engine_pda(&[eros_engine::state::VAULT_SEED]),
                    market,
                    book: ks[0].pubkey(),
                    traders: ks[1].pubkey(),
                    observations: ks[2].pubkey(),
                    reserve: ks[3].pubkey(),
                    event_authority: engine_pda(&[b"__event_authority"]),
                    program: eros_engine::ID,
                },
                None,
            ),
            data: anchor_lang::InstructionData::data(
                &eros_engine::instruction::InitMarketAccounts {},
            ),
        });
        let signers: Vec<&Keypair> = std::iter::once(&lister).chain(ks.iter()).collect();
        self.env.ok("init_market_accounts", &ixs, &signers);
        Live {
            id,
            market,
            book: ks[0].pubkey(),
            traders: ks[1].pubkey(),
            observations: ks[2].pubkey(),
            reserve: ks[3].pubkey(),
        }
    }

    pub fn engine_accounts(l: &Live) -> eros_oracle::accounts::EngineMarket {
        eros_oracle::accounts::EngineMarket {
            global: engine_pda(&[eros_engine::state::GLOBAL_SEED]),
            market: l.market,
            traders: Some(l.traders),
            observations: Some(l.observations),
            reserve: Some(l.reserve),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        }
    }

    /// A step that may halt (`halt_scheduled`, `request_resolution`), reading globals `version`.
    pub fn halt_step(
        l: &Live,
        version: u32,
        data: impl anchor_lang::InstructionData,
    ) -> Instruction {
        ix(
            eros_oracle::accounts::HaltStep {
                config: config_pda(),
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                globals: globals_pda(version),
                resolution_signer: pda(&[RESOLUTION_SIGNER_SEED]),
                engine: Self::engine_accounts(l),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn progress(l: &Live, data: impl anchor_lang::InstructionData) -> Instruction {
        ix(
            eros_oracle::accounts::Progress {
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn early_check(l: &Live, monitor: &Pk) -> Instruction {
        ix(
            eros_oracle::accounts::EarlyCheck {
                monitor: *monitor,
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                engine: Self::engine_accounts(l),
                event_authority: event_authority(),
                program: id(),
            },
            eros_oracle::instruction::RequestEarlyCheck {},
        )
    }

    /// The engine's `request_reduce_only` by the listing's monitor.
    pub fn reduce_only(&mut self, l: &Live) {
        let m = self.monitor.insecure_clone();
        let i = Instruction {
            program_id: eros_engine::ID,
            accounts: anchor_lang::ToAccountMetas::to_account_metas(
                &eros_engine::accounts::Monitor {
                    caller: m.pubkey(),
                    core: eros_engine::accounts::MarketCore {
                        market: l.market,
                        traders: l.traders,
                        observations: l.observations,
                        reserve: l.reserve,
                    },
                    event_authority: engine_pda(&[b"__event_authority"]),
                    program: eros_engine::ID,
                },
                None,
            ),
            data: anchor_lang::InstructionData::data(
                &eros_engine::instruction::RequestReduceOnly { reason: [1; 32] },
            ),
        };
        self.env.ok("engine request_reduce_only", &[i], &[&m]);
    }

    /// A keeper step's return value (1 acted, 0 not).
    pub fn step(&mut self, name: &str, i: Instruction) -> u8 {
        let m = self.env.ok(name, &[i], &[]);
        m.return_data.data.first().copied().unwrap_or(0)
    }
}

/// SD-08 message, computed independently of the program (sha2): `sha256(sha256("eros:" ‖ purpose
/// ‖ program id ‖ cluster tag ‖ 1u32) ‖ borsh(payload))`.
pub fn sd08_message(
    purpose: &[u8],
    payload: &impl AnchorSerialize,
    cluster_tag: &[u8; 32],
) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let domain: [u8; 32] = Sha256::new()
        .chain_update(b"eros:")
        .chain_update(purpose)
        .chain_update(id().as_ref())
        .chain_update(cluster_tag)
        .chain_update(1u32.to_le_bytes())
        .finalize()
        .into();
    let mut body = Vec::new();
    payload.serialize(&mut body).unwrap();
    Sha256::new()
        .chain_update(domain)
        .chain_update(body)
        .finalize()
        .into()
}

/// One Ed25519 precompile instruction carrying `signers`' signatures over the 32-byte `msg`
/// (the message stored once, every entry pointing at it).
pub fn ed25519_ix(msg: &[u8; 32], signers: &[&Keypair]) -> Instruction {
    let n = signers.len();
    let head = 2 + 14 * n;
    let msg_at = head + 96 * n;
    let mut d = vec![n as u8, 0];
    for i in 0..n {
        let pk = (head + 96 * i) as u16;
        let sig = pk + 32;
        for v in [sig, u16::MAX, pk, u16::MAX, msg_at as u16, 32, u16::MAX] {
            d.extend_from_slice(&v.to_le_bytes());
        }
    }
    for k in signers {
        d.extend_from_slice(k.pubkey().as_ref());
        d.extend_from_slice(k.sign_message(msg).as_ref());
    }
    d.extend_from_slice(msg);
    Instruction {
        program_id: solana_sdk_ids::ed25519_program::id(),
        accounts: vec![],
        data: d,
    }
}

impl World {
    /// `submit_panel_result` / `submit_panel_proposal` of `p` signed by `signer` over `msg`.
    pub fn panel(
        l: &Live,
        set: u32,
        globals: u32,
        category: &[u8; 32],
        msg: &[u8; 32],
        signer: &Keypair,
        data: impl anchor_lang::InstructionData,
    ) -> [Instruction; 2] {
        let submit = ix(
            eros_oracle::accounts::Panel {
                config: config_pda(),
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                trust_set: pda(&[TRUST_SET_SEED, &set.to_le_bytes()]),
                category: pda(&[CATEGORY_SEED, category]),
                globals: globals_pda(globals),
                instructions: solana_sdk_ids::sysvar::instructions::ID,
                event_authority: event_authority(),
                program: id(),
            },
            data,
        );
        [ed25519_ix(msg, &[signer]), submit]
    }
}

pub fn venue_key(seeds: &[&[u8]]) -> Pk {
    Pk::find_program_address(seeds, &eros_venue::ID).0
}

impl World {
    /// The venue accounts for `assertion`.
    pub fn venue_accounts(assertion: [u8; 32]) -> eros_oracle::accounts::VenueAccounts {
        eros_oracle::accounts::VenueAccounts {
            config: venue_key(&[eros_venue::VENUE_SEED]),
            escrow: venue_key(&[eros_venue::ESCROW_SEED]),
            assertion: venue_key(&[eros_venue::ASSERTION_SEED, &assertion]),
            event_authority: venue_key(&[b"__event_authority"]),
            program: eros_venue::ID,
        }
    }

    /// The team's next assertion id, fixed by this market's attempt and treasury signer.
    pub fn next_assertion(&self, market: &[u8; 32]) -> [u8; 32] {
        let r: eros_oracle::Resolution = self.env.anchor(&pda(&[RESOLUTION_SEED, market]));
        keccak(&[
            market,
            pda(&[TREASURY_SEED]).as_ref(),
            &u64::from(r.attempts).to_le_bytes(),
        ])
    }

    /// `assert_proposal` of `l`'s recorded proposal (the market's group account or none).
    pub fn assert_ix(&self, l: &Live, group: Pk) -> Instruction {
        self.assert_step(
            l,
            group,
            self.env.payer.pubkey(),
            pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
            ixn::AssertProposal {},
        )
    }

    /// An `AssertStep` instruction: `keeper` pays (and on the permissionless path proposes),
    /// `bond_token` funds the bond.
    pub fn assert_step(
        &self,
        l: &Live,
        group: Pk,
        keeper: Pk,
        bond_token: Pk,
        data: impl anchor_lang::InstructionData,
    ) -> Instruction {
        let r: eros_oracle::Resolution = self.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
        let set: TrustSet = self
            .env
            .anchor(&pda(&[TRUST_SET_SEED, &r.trust_set_id.to_le_bytes()]));
        ix(
            eros_oracle::accounts::AssertStep {
                keeper,
                config: config_pda(),
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                trust_set: pda(&[TRUST_SET_SEED, &r.trust_set_id.to_le_bytes()]),
                watchdog: pda(&[WATCHDOG_SEED, set.cfg.watchdog.as_ref()]),
                globals: globals_pda(r.globals_version),
                text: pda(&[MARKET_TEXT_SEED, &l.id]),
                group,
                treasury: pda(&[TREASURY_SEED]),
                bond_token,
                commitment: pda(&[COMMITMENT_SEED, &l.id]),
                venue: Self::venue_accounts(keccak(&[
                    &l.id,
                    if bond_token == pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]) {
                        pda(&[TREASURY_SEED])
                    } else {
                        keeper
                    }
                    .as_ref(),
                    &u64::from(r.attempts).to_le_bytes(),
                ])),
                token_program: anchor_spl::token::ID,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    /// `finalize_market` / `void_market` of `l` (its live assertion, if any), paying `winner`.
    pub fn outcome_ix(
        &self,
        l: &Live,
        group: Pk,
        winner: Pk,
        data: impl anchor_lang::InstructionData,
    ) -> Instruction {
        let r: eros_oracle::Resolution = self.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
        ix(
            eros_oracle::accounts::Outcome {
                core: pda(&[MARKET_CORE_SEED, &l.id]),
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                group,
                treasury: pda(&[TREASURY_SEED]),
                commitment: pda(&[COMMITMENT_SEED, &l.id]),
                treasury_token: pda(&[TREASURY_SEED, TREASURY_TOKEN_SEED]),
                proposer_token: winner,
                owed: pda(&[eros_oracle::OWED_SEED, r.proposer.as_ref()]),
                payer: self.env.payer.pubkey(),
                system_program: solana_sdk_ids::system_program::id(),
                venue: Self::venue_accounts(r.assertion_id),
                bond_mint: self.env.usdc,
                winner_token: winner,
                token_program: anchor_spl::token::ID,
                resolution_signer: pda(&[RESOLUTION_SIGNER_SEED]),
                engine: Self::engine_accounts(l),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn sync_ix(&self, l: &Live) -> Instruction {
        let r: eros_oracle::Resolution = self.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
        ix(
            eros_oracle::accounts::Sync {
                resolution: pda(&[RESOLUTION_SEED, &l.id]),
                venue: Self::venue_accounts(r.assertion_id),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SyncAssertion {},
        )
    }
}

impl World {
    /// A no-feed market, listed, halted at T (L2Pending) and given an L2_AUTO proposal of
    /// `outcome`.
    pub fn proposed(&mut self, id: u8, outcome: u8) -> Live {
        let l = self.halted_l2(id, [0; 32]);
        self.propose_l2_auto(&l, outcome);
        l
    }

    /// A no-feed market of `group` (exclusive when non-zero), listed and halted at T (L2Pending).
    pub fn halted_l2(&mut self, id: u8, group: [u8; 32]) -> Live {
        let (l, tau) = self.listed_no_feed(id, group);
        self.env.set_time(tau as i64);
        self.halt(&l);
        l
    }

    /// A no-feed market of `group` (exclusive when non-zero), listed now; returns its T.
    pub fn listed_no_feed(&mut self, id: u8, group: [u8; 32]) -> (Live, u64) {
        let now = self.env.now() as u64;
        let mut p = pack_for(self, [id; 32], now);
        p.listing.has_feed = false;
        p.text.feed = Default::default();
        p.listing.group_id = group;
        p.listing.group_exclusive = group != [0; 32];
        (self.list_live(&p), p.listing.tau)
    }

    /// `halt_scheduled`, which must act.
    pub fn halt(&mut self, l: &Live) {
        self.env.next_slot();
        assert_eq!(
            self.step("halt", Self::halt_step(l, 1, ixn::HaltScheduled {})),
            1
        );
    }

    /// An explicit L2_AUTO proposal of `outcome` for an L2Pending market; panel-result routing
    /// is exercised separately in panel_journey.
    pub fn propose_l2_auto(&mut self, l: &Live, outcome: u8) {
        let core: eros_oracle::MarketCore = self.env.anchor(&pda(&[MARKET_CORE_SEED, &l.id]));
        let r: eros_oracle::Resolution = self.env.anchor(&pda(&[RESOLUTION_SEED, &l.id]));
        let uri = b"ipfs://bafy-evidence".to_vec();
        let pr = eros_oracle::PanelResult {
            market_id: l.id,
            phase: 2,
            attempt: 0,
            labels: [outcome; 3],
            calibrated_bps: [9_500; 3],
            evidence_hash: [8; 32],
            evidence_uri_hash: keccak(&[&uri]),
            gate_hash: core.gate_hash,
            flags: 0,
            trust_set_id: 1,
            deadline: self.env.now() as u64 + 600,
        };
        let msg = sd08_message(eros_oracle::PANEL_PURPOSE, &pr, &CLUSTER_TAG);
        let a = self.attestor.insecure_clone();
        let ixs = Self::panel(
            l,
            1,
            r.globals_version,
            &[6; 32],
            &msg,
            &a,
            ixn::SubmitPanelProposal {
                p: pr,
                evidence_uri: uri,
            },
        );
        self.env.next_slot();
        self.env.ok("submit_panel_result", &ixs, &[]);
    }

    pub fn set_limits(&mut self, max_per_market: u64) {
        let gov = self.env.governance.insecure_clone();
        let i = ix(
            eros_oracle::accounts::SetLimits {
                governance: gov.pubkey(),
                config: config_pda(),
                treasury: pda(&[TREASURY_SEED]),
                event_authority: event_authority(),
                program: id(),
            },
            ixn::SetLimits {
                max_per_market,
                max_open_disputes: 20,
            },
        );
        self.env.ok("set_limits", &[i], &[&gov]);
    }
}

/// `i` with `key` marked writable (a group account the instruction may create or update).
pub fn writable(mut i: Instruction, key: &Pk) -> Instruction {
    for m in i.accounts.iter_mut().filter(|m| m.pubkey == *key) {
        m.is_writable = true;
    }
    i
}
