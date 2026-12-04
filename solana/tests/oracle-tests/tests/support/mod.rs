//! LiteSVM harness for the eros-oracle SBF build: deployment with a recorded upgrade authority,
//! deterministic keys, transaction helpers and error names from the program log.
#![allow(dead_code, clippy::arithmetic_side_effects, clippy::result_large_err)]

pub mod cre;
pub(crate) mod cu;
pub mod lookup;
pub use eros_oracle_tests::validator;
pub mod world;

use anchor_lang::{InstructionData, ToAccountMetas};
use anchor_spl::token::spl_token;
use base64::{engine::general_purpose::STANDARD, Engine};
use eros_oracle::{GlobalsArgs, OracleArgs};
use litesvm::types::{FailedTransactionMetadata, TransactionMetadata};
use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::path::PathBuf;

pub type Pk = Address;
pub type TxResult = Result<TransactionMetadata, FailedTransactionMetadata>;
pub const CU_LIMIT: u32 = 1_400_000;
pub const T0: i64 = 1_800_000_000;
/// The SD-08 cluster tag of the test deployment.
pub const CLUSTER_TAG: [u8; 32] = [42; 32];

thread_local! {
    static KEY_SEED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A deterministic keypair (restarts with every `Env`).
pub fn kp() -> Keypair {
    let n = KEY_SEED.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    let mut seed = [0u8; 32];
    seed[..8].copy_from_slice(&n.to_le_bytes());
    seed[8..16].copy_from_slice(b"eros-cp7");
    Keypair::new_from_array(seed)
}

pub fn id() -> Pk {
    eros_oracle::ID
}

pub fn pda(seeds: &[&[u8]]) -> Pk {
    Pk::find_program_address(seeds, &id()).0
}

pub fn config_pda() -> Pk {
    pda(&[eros_oracle::ORACLE_SEED])
}

pub fn globals_pda(version: u32) -> Pk {
    pda(&[eros_oracle::GLOBALS_SEED, &version.to_le_bytes()])
}

pub fn event_authority() -> Pk {
    pda(&[b"__event_authority"])
}

pub fn keccak(parts: &[&[u8]]) -> [u8; 32] {
    use sha3::{Digest, Keccak256};
    let mut h = Keccak256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub fn ix(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: id(),
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

pub fn compute_budget(units: u32) -> Instruction {
    Instruction::new_with_bytes(
        solana_sdk_ids::compute_budget::id(),
        &[&[2u8][..], &units.to_le_bytes()].concat(),
        vec![],
    )
}

/// The Anchor error name a failed transaction logged, or the runtime error.
pub fn err_name(e: &FailedTransactionMetadata) -> String {
    for l in &e.meta.logs {
        if let Some(i) = l.find("Error Code: ") {
            let rest = &l[i + 12..];
            return rest.split('.').next().unwrap_or(rest).to_string();
        }
    }
    format!("{:?}", e.err)
}

pub type InstructionAudit = fn(&mut Env, &[Instruction], &[&Keypair]);
pub type WarpHook = Box<dyn FnMut(&mut validator::Validator, bool)>;

pub struct Env {
    pub svm: LiteSVM,
    pub payer: Keypair,
    pub upgrade: Keypair,
    pub governance: Keypair,
    pub guardian: Keypair,
    pub lister: Keypair,
    pub usdc: Pk,
    pub mint_auth: Keypair,
    /// Optional instruction audit used by the native lifecycle's substitution table.
    pub before_send: Option<InstructionAudit>,
    pub validator: Option<validator::Validator>,
    /// CP11: called with `true` before and `false` after a validator clock jump longer than the driver's ordinary
    /// wait (a warp discards older RPC history), so an attached indexer can catch up first.
    pub warp_hook: Option<WarpHook>,
}

fn so_path() -> PathBuf {
    let path = if cfg!(feature = "testnet") {
        "../../target/deploy-testnet/eros_oracle.so"
    } else {
        "../../target/deploy/eros_oracle.so"
    };
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)
}

fn engine_so_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy/eros_engine.so")
}

fn venue_so_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy/eros_venue.so")
}

/// The upgradeable loader's programdata address of `program`.
pub fn programdata_of(program: &Pk) -> Pk {
    Pk::find_program_address(
        &[program.as_ref()],
        &solana_sdk_ids::bpf_loader_upgradeable::id(),
    )
    .0
}

impl Env {
    pub fn new() -> Self {
        // Reuse loaded programs while keeping each Env's accounts and history independent.
        static DEPLOYED: std::sync::OnceLock<LiteSVM> = std::sync::OnceLock::new();
        let svm = DEPLOYED
            .get_or_init(|| {
                let bytes = std::fs::read(so_path()).unwrap_or_else(|_| {
                    panic!(
                        "run `anchor build -p eros_oracle` first: missing {}",
                        so_path().display()
                    )
                });
                let mut svm = LiteSVM::new();
                svm.add_program(id(), &bytes).expect("load eros_oracle.so");
                let venue = std::fs::read(venue_so_path()).unwrap_or_else(|_| {
                    panic!(
                        "run `anchor build -p eros_venue` first: missing {}",
                        venue_so_path().display()
                    )
                });
                svm.add_program(eros_venue::ID, &venue)
                    .expect("load eros_venue.so");
                let engine = std::fs::read(engine_so_path()).unwrap_or_else(|_| {
                    panic!(
                        "run `anchor build -p eros_engine` first: missing {}",
                        engine_so_path().display()
                    )
                });
                svm.add_program(eros_engine::ID, &engine)
                    .expect("load eros_engine.so");
                svm
            })
            .clone();
        KEY_SEED.with(|c| c.set(0));
        let env = Env {
            svm,
            payer: kp(),
            upgrade: kp(),
            governance: kp(),
            guardian: kp(),
            lister: kp(),
            usdc: kp().pubkey(),
            mint_auth: kp(),
            before_send: None,
            validator: None,
            warp_hook: None,
        };
        let mut env = env;
        if std::env::var_os("EROS_NATIVE_VALIDATOR").is_some() {
            let (driver, response) =
                validator::Validator::start(env.payer.pubkey(), env.upgrade.pubkey());
            env.validator = Some(driver);
            validator::clock(&mut env.svm, &response);
        }
        let programdata = Pk::find_program_address(
            &[id().as_ref()],
            &solana_sdk_ids::bpf_loader_upgradeable::id(),
        )
        .0;
        for pd in [
            programdata,
            programdata_of(&eros_venue::ID),
            programdata_of(&eros_engine::ID),
        ] {
            let mut acc = env.svm.get_account(&pd).expect("programdata");
            assert_eq!(&acc.data[..4], &3u32.to_le_bytes());
            acc.data[12] = 1;
            acc.data[13..45].copy_from_slice(env.upgrade.pubkey().as_ref());
            env.svm.set_account(pd, acc).unwrap();
        }
        for k in [
            env.payer.pubkey(),
            env.upgrade.pubkey(),
            env.governance.pubkey(),
            env.guardian.pubkey(),
            env.lister.pubkey(),
        ] {
            env.fund(k, 1_000_000_000_000);
        }
        if env.validator.is_none() {
            env.set_time(T0);
        }
        // The bond mint is a real SPL mint (6 decimals, as USDC).
        env.usdc = env.new_mint(6);
        env
    }

    /// The venue bound to `mint` (50% of the losing bond burned from the SPL mint supply).
    pub fn init_venue(&mut self, mint: &Pk, arbiter: &Pk, minimum_bond: u64) {
        let up = self.upgrade.insecure_clone();
        let v = |s: &[u8]| Pk::find_program_address(&[s], &eros_venue::ID).0;
        let i = Instruction {
            program_id: eros_venue::ID,
            accounts: eros_venue::accounts::InitializeVenue {
                payer: self.payer.pubkey(),
                upgrade_authority: up.pubkey(),
                program: eros_venue::ID,
                program_data: programdata_of(&eros_venue::ID),
                venue: v(eros_venue::VENUE_SEED),
                escrow: v(eros_venue::ESCROW_SEED),
                bond_mint: *mint,
                token_program: spl_token::ID,
                system_program: solana_sdk_ids::system_program::id(),
            }
            .to_account_metas(None),
            data: eros_venue::instruction::InitializeVenue {
                arbiter: *arbiter,
                minimum_bond,
                burned_bond_bps: 5_000,
            }
            .data(),
        };
        self.ok("initialize_venue", &[i], &[&up]);
    }

    /// A new SPL mint whose authority is `mint_auth`.
    pub fn new_mint(&mut self, decimals: u8) -> Pk {
        use solana_program_pack::Pack;
        let mint = kp();
        let rent = self
            .svm
            .minimum_balance_for_rent_exemption(spl_token::state::Mint::LEN);
        let ixs = [
            anchor_lang::solana_program::system_instruction::create_account(
                &self.payer.pubkey(),
                &mint.pubkey(),
                rent,
                spl_token::state::Mint::LEN as u64,
                &spl_token::ID,
            ),
            spl_token::instruction::initialize_mint2(
                &spl_token::ID,
                &mint.pubkey(),
                &self.mint_auth.pubkey(),
                None,
                decimals,
            )
            .unwrap(),
        ];
        let payer = self.payer.insecure_clone();
        self.ok("spl:mint", &ixs, &[&payer, &mint]);
        mint.pubkey()
    }

    /// A token account of `mint` owned by `owner`, holding `amount`.
    pub fn token_account(&mut self, mint: &Pk, owner: &Pk, amount: u64) -> Pk {
        use solana_program_pack::Pack;
        let acct = kp();
        let rent = self
            .svm
            .minimum_balance_for_rent_exemption(spl_token::state::Account::LEN);
        let mut ixs = vec![
            anchor_lang::solana_program::system_instruction::create_account(
                &self.payer.pubkey(),
                &acct.pubkey(),
                rent,
                spl_token::state::Account::LEN as u64,
                &spl_token::ID,
            ),
            spl_token::instruction::initialize_account3(
                &spl_token::ID,
                &acct.pubkey(),
                mint,
                owner,
            )
            .unwrap(),
        ];
        if amount != 0 {
            ixs.push(
                spl_token::instruction::mint_to(
                    &spl_token::ID,
                    mint,
                    &acct.pubkey(),
                    &self.mint_auth.pubkey(),
                    &[],
                    amount,
                )
                .unwrap(),
            );
        }
        let (payer, auth) = (self.payer.insecure_clone(), self.mint_auth.insecure_clone());
        self.ok("spl:account", &ixs, &[&payer, &acct, &auth]);
        acct.pubkey()
    }

    pub fn programdata(&self) -> Pk {
        Pk::find_program_address(
            &[id().as_ref()],
            &solana_sdk_ids::bpf_loader_upgradeable::id(),
        )
        .0
    }

    pub fn set_time(&mut self, unix: i64) {
        let now = self.now();
        if let Some(driver) = self.validator.as_mut() {
            let long = unix - now > 60;
            let mut hook = if long { self.warp_hook.take() } else { None };
            if let Some(h) = hook.as_mut() {
                h(driver, true);
            }
            let response = driver.call(serde_json::json!({"op":"advance", "unixTimestamp":unix}));
            validator::clock(&mut self.svm, &response);
            if let Some(mut h) = hook {
                h(driver, false);
                self.warp_hook = Some(h);
            }
            return;
        }
        let mut c: anchor_lang::solana_program::clock::Clock = self.svm.get_sysvar();
        c.unix_timestamp = unix;
        c.slot += 1;
        self.svm.set_sysvar(&c);
    }

    /// The next slot, same time.
    pub fn next_slot(&mut self) {
        let mut c: anchor_lang::solana_program::clock::Clock = self.svm.get_sysvar();
        c.slot += 1;
        self.svm.set_sysvar(&c);
        self.svm.expire_blockhash();
    }

    pub fn now(&self) -> i64 {
        self.svm
            .get_sysvar::<anchor_lang::solana_program::clock::Clock>()
            .unix_timestamp
    }

    pub fn send(&mut self, ixs: &[Instruction], signers: &[&Keypair]) -> TxResult {
        let context = self
            .validator
            .as_mut()
            .map(|driver| driver.call(serde_json::json!({"op":"context"})));
        if let Some(context) = &context {
            validator::clock(&mut self.svm, context);
        }
        if let Some(audit) = self.before_send {
            audit(self, ixs, signers);
        }
        let mut all = vec![compute_budget(CU_LIMIT)];
        all.extend_from_slice(ixs);
        let msg = Message::new(&all, Some(&self.payer.pubkey()));
        let need = &msg.account_keys[..usize::from(msg.header.num_required_signatures)];
        let packet_bytes = 1 + need.len() * 64 + msg.serialize().len();
        assert!(
            packet_bytes <= 1232,
            "transaction is {packet_bytes} bytes, above Solana's packet limit"
        );
        let mut keys: Vec<&Keypair> = vec![&self.payer];
        for s in signers {
            if need.contains(&s.pubkey()) && !keys.iter().any(|k| k.pubkey() == s.pubkey()) {
                keys.push(s);
            }
        }
        let tx = Transaction::new(&keys, msg.clone(), self.svm.latest_blockhash());
        let mut out = self.svm.send_transaction(tx);
        // Only a transaction the mirror accepted lands on the validator; an expected failure stays local.
        if let Some(context) = context.filter(|_| out.is_ok()) {
            let blockhash = context["blockhash"].as_str().unwrap().parse().unwrap();
            let real = Transaction::new(&keys, msg.clone(), blockhash);
            let writable: Vec<Pk> = msg
                .account_keys
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    msg.is_maybe_writable_with_reserved_addresses(
                        *i,
                        None::<&std::collections::HashSet<Pk>>,
                    )
                })
                .map(|(_, k)| *k)
                .collect();
            let response = self.validator.as_mut().unwrap().call(serde_json::json!({
                "op":"send", "transaction":STANDARD.encode(bincode::serialize(&real).unwrap()),
                "accounts":writable.iter().map(ToString::to_string).collect::<Vec<_>>()
            }));
            for (key, value) in writable
                .iter()
                .zip(response["accounts"].as_array().unwrap())
            {
                validator::account(&mut self.svm, *key, value);
            }
            validator::clock(&mut self.svm, &response);
            let meta = out.as_mut().unwrap();
            meta.logs = serde_json::from_value(response["logs"].clone()).unwrap();
            meta.compute_units_consumed = response["computeUnitsConsumed"].as_u64().unwrap();
            let returned = &response["returnData"];
            if returned.is_null() {
                meta.return_data.data.clear();
            } else {
                meta.return_data.program_id =
                    returned["programId"].as_str().unwrap().parse().unwrap();
                meta.return_data.data = STANDARD
                    .decode(returned["data"][0].as_str().unwrap())
                    .unwrap();
            }
        }
        self.svm.expire_blockhash();
        if let Ok(meta) = &out {
            cu::record(meta);
        }
        out
    }

    pub fn fund(&mut self, address: Pk, lamports: u64) {
        if let Some(driver) = self.validator.as_mut() {
            let response = driver.call(serde_json::json!({"op":"fund", "address":address.to_string(), "lamports":lamports}));
            validator::account(&mut self.svm, address, &response["account"]);
            validator::clock(&mut self.svm, &response);
        } else {
            self.svm.airdrop(&address, lamports).unwrap();
        }
    }

    pub fn ok(
        &mut self,
        name: &str,
        ixs: &[Instruction],
        signers: &[&Keypair],
    ) -> TransactionMetadata {
        match self.send(ixs, signers) {
            Ok(m) => m,
            Err(e) => panic!("{name} failed: {:?}\n{:#?}", e.err, e.meta.logs),
        }
    }

    /// Fails with the named error; returns the logs.
    pub fn fails(
        &mut self,
        name: &str,
        ixs: &[Instruction],
        signers: &[&Keypair],
        want: &str,
    ) -> Vec<String> {
        match self.send(ixs, signers) {
            Ok(m) => panic!("{name}: expected {want}, succeeded\n{:#?}", m.logs),
            Err(e) => {
                assert_eq!(
                    err_name(&e),
                    want,
                    "{name}: wrong error\n{:#?}",
                    e.meta.logs
                );
                e.meta.logs
            }
        }
    }

    pub fn anchor<T: anchor_lang::AccountDeserialize>(&self, k: &Pk) -> T {
        let d = self.svm.get_account(k).unwrap().data;
        T::try_deserialize(&mut d.as_slice()).unwrap()
    }

    pub fn data(&self, k: &Pk) -> Vec<u8> {
        self.svm.get_account(k).map(|a| a.data).unwrap_or_default()
    }

    // ------------------------------------------------------------------ instructions

    pub fn ix_initialize(&self, authority: &Pk, args: OracleArgs) -> Instruction {
        ix(
            eros_oracle::accounts::InitializeOracle {
                payer: self.payer.pubkey(),
                upgrade_authority: *authority,
                program: id(),
                program_data: self.programdata(),
                config: config_pda(),
                usdc: self.usdc,
                system_program: solana_sdk_ids::system_program::id(),
            },
            eros_oracle::instruction::InitializeOracle { args },
        )
    }

    pub fn oracle_args(&self) -> OracleArgs {
        OracleArgs {
            governance: self.governance.pubkey(),
            guardian: self.guardian.pubkey(),
            lister: self.lister.pubkey(),
            factory: Pk::default(),
            cre_chain_selector: 16_423_721_717_087_811_551,
            cluster_tag: CLUSTER_TAG,
        }
    }

    pub fn initialize(&mut self) {
        let i = self.ix_initialize(&self.upgrade.pubkey(), self.oracle_args());
        let up = self.upgrade.insecure_clone();
        self.ok("initialize_oracle", &[i], &[&up]);
    }

    pub fn ix_set_globals(&self, governance: &Pk, version: u32, g: GlobalsArgs) -> Instruction {
        ix(
            eros_oracle::accounts::SetGlobals {
                governance: *governance,
                config: config_pda(),
                globals: globals_pda(version),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_oracle::instruction::SetGlobals { g },
        )
    }
}

/// The Monad testnet deployment's globals (`oracle/deployments/params.monad-testnet.json`).
pub fn testnet_globals() -> GlobalsArgs {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../oracle/deployments/params.monad-testnet.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let g = &v["globals"];
    let n = |f: &str| g[f].as_u64().unwrap();
    GlobalsArgs {
        min_horizon_secs: n("minHorizonSecs") as u32,
        max_listing_horizon: n("maxListingHorizon") as u32,
        max_void_secs: n("maxVoidSecs") as u32,
        l2_min_secs: n("l2MinSecs") as u32,
        l2_max_secs: n("l2MaxSecs") as u32,
        buffer_min_secs: n("bufferMinSecs") as u32,
        buffer_max_secs: n("bufferMaxSecs") as u32,
        l1_timeout_min_secs: n("l1TimeoutMinSecs") as u32,
        l1_timeout_max_secs: n("l1TimeoutMaxSecs") as u32,
        t_min_secs: n("tMinSecs") as u32,
        bond_bps_floor: n("bondBpsFloor") as u16,
        high_conf_floor_bps: n("highConfFloorBps") as u16,
        max_claim_bytes: n("maxClaimBytes") as u32,
        dvm_round_secs: n("dvmRoundSecs") as u32,
        dvm_max_rolls: n("dvmMaxRolls") as u8,
        review_target_secs: n("reviewTargetSecs") as u32,
        void_slack_secs: n("voidSlackSecs") as u32,
        retry_window_secs: n("retryWindowSecs") as u32,
        early_ttl_secs: n("earlyTtlSecs") as u32,
        min_request_interval_secs: n("minRequestIntervalSecs") as u32,
        heartbeat_max_age_secs: n("heartbeatMaxAgeSecs") as u32,
        delta_pmax_bps: n("deltaPmaxBps") as u16,
        n_min: n("nMin") as u32,
        review_limit_atoms: u128::from(n("reviewLimitAtoms")),
        proposer_reward_atoms: u128::from(n("proposerRewardAtoms")),
    }
}
