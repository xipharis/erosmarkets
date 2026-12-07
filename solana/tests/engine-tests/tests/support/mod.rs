//! LiteSVM harness for the eros-engine SBF build: program deployment with a recorded upgrade
//! authority, an SPL mint, PDA derivations, transaction helpers that keep the CU of every
//! successful instruction, error names from the program log, and decoding of the `emit_cpi!`
//! events from the inner instructions.
#![allow(
    dead_code,
    clippy::arithmetic_side_effects,
    // LiteSVM's failure metadata is the error type of every transaction helper.
    clippy::result_large_err,
    clippy::needless_borrow
)]

pub mod leverage;
pub mod profile;
pub mod tour;
/// CP11: the real-validator transport (CP08's driver), shared with oracle-tests.
pub use eros_oracle_tests::validator;

use anchor_lang::{
    AnchorDeserialize, AnchorSerialize, Discriminator, InstructionData, ToAccountMetas,
};
use anchor_spl::token::spl_token;
use eros_engine::generated::EngineEvent;
use eros_engine::{GlobalArgs, ListingArgs};
use litesvm::types::{FailedTransactionMetadata, TransactionMetadata};
use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_program_pack::Pack;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub type Pk = Address;

thread_local! {
    static KEY_SEED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A deterministic keypair (the sequence restarts with every `Env`), so PDA bump searches and
/// therefore compute units are the same on every run.
pub fn kp() -> Keypair {
    let n = KEY_SEED.with(|c| {
        let n = c.get() + 1;
        c.set(n);
        n
    });
    let mut seed = [0u8; 32];
    seed[..8].copy_from_slice(&n.to_le_bytes());
    seed[8..16].copy_from_slice(b"eros-cp5");
    Keypair::new_from_array(seed)
}
pub type TxResult = Result<TransactionMetadata, FailedTransactionMetadata>;

pub const T0: i64 = 1_800_000_000;
pub const DECIMALS: u8 = 6;
pub const USDC: u64 = 1_000_000;
pub const Q: u128 = 1_000_000_000_000_000_000;
/// Compute units granted to every test transaction (the per-transaction maximum).
pub const CU_LIMIT: u32 = 1_400_000;
/// Two test deployments' SD-08 cluster tags (test inputs; a deployment's comes from its manifest).
pub const CLUSTER_A: [u8; 32] = [0xA1; 32];
pub const CLUSTER_B: [u8; 32] = [0xB2; 32];

pub fn id() -> Pk {
    eros_engine::ID
}

pub fn pda(seeds: &[&[u8]]) -> Pk {
    Pk::find_program_address(seeds, &id()).0
}

pub fn global_pda() -> Pk {
    pda(&[b"global"])
}
pub fn vault_pda() -> Pk {
    pda(&[b"collateral_vault"])
}
pub fn vault_token_pda() -> Pk {
    pda(&[b"collateral_vault", b"token"])
}
pub fn market_pda(market_id: &[u8; 32]) -> Pk {
    pda(&[b"market", market_id])
}
pub fn vault_account_pda(owner: &Pk) -> Pk {
    pda(&[b"vault_account", owner.as_ref()])
}
pub fn trader_pda(market: &Pk, owner: &Pk) -> Pk {
    pda(&[b"trader", market.as_ref(), owner.as_ref()])
}
pub fn keeper_pda(market: &Pk, keeper: &Pk) -> Pk {
    pda(&[b"keeper", market.as_ref(), keeper.as_ref()])
}
pub fn event_authority() -> Pk {
    pda(&[b"__event_authority"])
}

/// The large accounts of one market (keypair addresses).
pub struct MarketKeys {
    pub id: [u8; 32],
    pub market: Pk,
    pub book: Keypair,
    pub traders: Keypair,
    pub observations: Keypair,
    pub reserve: Keypair,
}

pub struct Env {
    pub svm: LiteSVM,
    pub payer: Keypair,
    pub upgrade: Keypair,
    pub governance: Keypair,
    pub registry: Keypair,
    pub resolution: Keypair,
    pub treasury: Keypair,
    pub monitor: Keypair,
    pub index_signer: Keypair,
    pub mint_auth: Keypair,
    pub mint: Pk,
    /// Highest CU seen per instruction name.
    pub cu: BTreeMap<String, u64>,
    /// EngineEvent variant discriminants observed in successful workflow transactions.
    pub events: BTreeSet<u8>,
    /// SD-08 cluster tag this deployment's `Global` is initialised with.
    pub cluster_tag: [u8; 32],
    /// Account-substitution mode (see `substitution.rs`).
    pub attack: Option<Attack>,
    /// CP11: with `EROS_NATIVE_VALIDATOR`, every transaction also lands on a private Agave validator and the
    /// LiteSVM mirror is refreshed from its accounts (as oracle-tests' validator mode).
    pub validator: Option<validator::Validator>,
}

/// Account-substitution attacks: the first time each program instruction is sent, every
/// account of it is substituted before the real call. A substitution passes only if its
/// transaction fails with an outcome different from the unmodified call's.
#[derive(Default)]
pub struct Attack {
    /// Corresponding accounts of another market (role for role).
    pub other: BTreeMap<Pk, Pk>,
    /// A token account of a foreign mint.
    pub foreign_token: Pk,
    /// IDL instruction names attacked so far.
    pub seen: std::collections::BTreeSet<String>,
    /// Substitutions tried.
    pub tried: usize,
    /// Substitutions that were not refused (findings).
    pub accepted: Vec<String>,
}

fn so_path() -> PathBuf {
    std::env::var_os("EROS_MEMO_SBF")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/deploy/eros_engine.so")
        })
}

/// The committed IDL (solana/idl/eros_engine.json; R7 checks it equals `anchor build`'s).
pub fn idl() -> serde_json::Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../idl/eros_engine.json");
    let s = std::fs::read_to_string(&p).unwrap_or_else(|_| panic!("missing {}", p.display()));
    serde_json::from_str(&s).unwrap()
}

impl Env {
    pub fn new() -> Self {
        // Reuse loaded programs while keeping each Env's accounts and history independent.
        static DEPLOYED: std::sync::OnceLock<LiteSVM> = std::sync::OnceLock::new();
        let svm = DEPLOYED
            .get_or_init(|| {
                let bytes = std::fs::read(so_path()).unwrap_or_else(|_| {
                    panic!(
                        "run `anchor build -p eros_engine` first: missing {}",
                        so_path().display()
                    )
                });
                let mut svm = LiteSVM::new();
                if std::env::var_os("EROS_MEMO_SBF").is_some() {
                    // Recomputing every memo hit is instrumentation cost. Release workflows and
                    // their snapshot still enforce the real 1.4M limit without this override.
                    let marker = b"pricing memo is stale";
                    assert!(bytes.windows(marker.len()).any(|w| w == marker));
                    let mut budget =
                        solana_compute_budget::compute_budget::ComputeBudget::new_with_defaults(
                            LiteSVM::mainnet_feature_set()
                                .is_active(&agave_feature_set::raise_cpi_nesting_limit_to_8::ID),
                        );
                    budget.compute_unit_limit = 4 * u64::from(CU_LIMIT);
                    svm = svm.with_compute_budget(budget);
                }
                svm.add_program(id(), &bytes).expect("load eros_engine.so");
                svm
            })
            .clone();
        KEY_SEED.with(|c| c.set(0));
        let mut env = Env {
            svm,
            payer: kp(),
            upgrade: kp(),
            governance: kp(),
            registry: kp(),
            resolution: kp(),
            treasury: kp(),
            monitor: kp(),
            index_signer: kp(),
            mint_auth: kp(),
            mint: Pk::default(),
            cu: BTreeMap::new(),
            events: BTreeSet::new(),
            cluster_tag: CLUSTER_A,
            attack: None,
            validator: None,
        };
        env.set_upgrade_authority(&env.upgrade.pubkey());
        if std::env::var_os("EROS_NATIVE_VALIDATOR").is_some() {
            let (driver, response) =
                validator::Validator::start(env.payer.pubkey(), env.upgrade.pubkey());
            env.validator = Some(driver);
            validator::clock(&mut env.svm, &response);
        }
        for k in [
            env.payer.pubkey(),
            env.upgrade.pubkey(),
            env.governance.pubkey(),
            env.registry.pubkey(),
            env.resolution.pubkey(),
        ] {
            env.fund(k, 1_000_000_000_000);
        }
        if env.validator.is_none() {
            env.set_time(T0);
        }
        env.mint = env.new_mint(DECIMALS);
        env
    }

    /// LiteSVM deploys with no upgrade authority; record one in the ProgramData account.
    pub fn set_upgrade_authority(&mut self, authority: &Pk) {
        let programdata = Pk::find_program_address(
            &[id().as_ref()],
            &solana_sdk_ids::bpf_loader_upgradeable::id(),
        )
        .0;
        let mut acc = self.svm.get_account(&programdata).expect("programdata");
        // UpgradeableLoaderState::ProgramData { slot: u64, upgrade_authority_address: Option<Pubkey> }
        // as bincode: u32 tag 3, u64 slot, u8 option tag, 32-byte key.
        assert_eq!(&acc.data[..4], &3u32.to_le_bytes());
        acc.data[12] = 1;
        acc.data[13..45].copy_from_slice(authority.as_ref());
        self.svm.set_account(programdata, acc).unwrap();
    }

    pub fn programdata(&self) -> Pk {
        Pk::find_program_address(
            &[id().as_ref()],
            &solana_sdk_ids::bpf_loader_upgradeable::id(),
        )
        .0
    }

    pub fn set_time(&mut self, unix: i64) {
        if let Some(driver) = self.validator.as_mut() {
            let response = driver.call(serde_json::json!({"op":"advance", "unixTimestamp":unix}));
            validator::clock(&mut self.svm, &response);
            return;
        }
        let mut c: anchor_lang::solana_program::clock::Clock = self.svm.get_sysvar();
        c.unix_timestamp = unix;
        c.slot += 1;
        self.svm.set_sysvar(&c);
    }

    /// SOL for `address`: a LiteSVM airdrop, or a real airdrop mirrored back on a validator.
    pub fn fund(&mut self, address: Pk, lamports: u64) {
        if let Some(driver) = self.validator.as_mut() {
            let response = driver.call(serde_json::json!({"op":"fund", "address":address.to_string(), "lamports":lamports}));
            validator::account(&mut self.svm, address, &response["account"]);
            validator::clock(&mut self.svm, &response);
        } else {
            self.svm.airdrop(&address, lamports).unwrap();
        }
    }

    pub fn now(&self) -> i64 {
        self.svm
            .get_sysvar::<anchor_lang::solana_program::clock::Clock>()
            .unix_timestamp
    }

    /// Next slot, same time (expires nothing; makes repeated transactions distinct).
    pub fn next_slot(&mut self) {
        if let Some(driver) = self.validator.as_mut() {
            // A fresh confirmed blockhash: the validator has moved past the previous transaction's slot.
            let response = driver.call(serde_json::json!({"op":"context"}));
            validator::clock(&mut self.svm, &response);
            return;
        }
        let mut c: anchor_lang::solana_program::clock::Clock = self.svm.get_sysvar();
        c.slot += 1;
        self.svm.set_sysvar(&c);
        self.svm.expire_blockhash();
    }

    // ------------------------------------------------------------------ transactions

    /// Send `ixs` (after a compute-budget instruction); the transaction's CU is recorded under
    /// `name` when it succeeds. Only the keypairs the message needs sign it.
    pub fn send(&mut self, name: &str, ixs: &[Instruction], signers: &[&Keypair]) -> TxResult {
        let out = self.raw_send(ixs, signers);
        if let Ok(m) = &out {
            let e = self.cu.entry(name.to_string()).or_insert(0);
            *e = (*e).max(m.compute_units_consumed);
        }
        out
    }

    fn raw_send(&mut self, ixs: &[Instruction], signers: &[&Keypair]) -> TxResult {
        let payer = self.payer.insecure_clone();
        self.send_from(&payer, ixs, signers)
    }

    /// A transaction paid (and signed) by `fee_payer` instead of the harness payer.
    pub fn send_from(
        &mut self,
        fee_payer: &Keypair,
        ixs: &[Instruction],
        signers: &[&Keypair],
    ) -> TxResult {
        let mut all = vec![compute_budget(CU_LIMIT)];
        all.extend_from_slice(ixs);
        let msg = Message::new(&all, Some(&fee_payer.pubkey()));
        let need = &msg.account_keys[..usize::from(msg.header.num_required_signatures)];
        let mut keys: Vec<&Keypair> = vec![fee_payer];
        for s in signers {
            if need.contains(&s.pubkey()) && !keys.iter().any(|k| k.pubkey() == s.pubkey()) {
                keys.push(s);
            }
        }
        let context = self
            .validator
            .as_mut()
            .map(|driver| driver.call(serde_json::json!({"op":"context"})));
        if let Some(context) = &context {
            validator::clock(&mut self.svm, context);
        }
        let tx = Transaction::new(&keys, msg.clone(), self.svm.latest_blockhash());
        let mut out = self.svm.send_transaction(tx);
        // A transaction the mirror (whose accounts are the validator's) refuses would fail on the validator too: it
        // is not sent, and its refusal is the result. A failed transaction leaves nothing on chain to index.
        if let Some(context) = context.filter(|_| out.is_ok()) {
            // The same message, signed for the validator's blockhash; its writable accounts are copied back.
            use base64::{engine::general_purpose::STANDARD, Engine as _};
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
            if let Ok(meta) = out.as_mut() {
                meta.logs = serde_json::from_value(response["logs"].clone()).unwrap();
                meta.compute_units_consumed = response["computeUnitsConsumed"].as_u64().unwrap();
            }
        }
        if let Ok(meta) = &out {
            self.events.extend(engine_events(meta).iter().map(|e| {
                let mut bytes = Vec::new();
                e.serialize(&mut bytes).unwrap();
                bytes[0]
            }));
        }
        self.svm.expire_blockhash();
        out
    }

    /// Attack the last program instruction of `ixs` (once per instruction name), given the
    /// outcome its unmodified transaction would have. Failed transactions change nothing, so
    /// every substitution runs against the same state.
    fn substitute(&mut self, ixs: &[Instruction], signers: &[&Keypair], base: &str) {
        let Some(at) = ixs.iter().rposition(|i| i.program_id == id()) else {
            return;
        };
        let disc = ixs[at].data[..8].to_vec();
        let idl = idl();
        let Some(def) = idl["instructions"].as_array().unwrap().iter().find(|i| {
            i["discriminator"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| b.as_u64().unwrap() as u8)
                .collect::<Vec<_>>()
                == disc
        }) else {
            return;
        };
        let name = def["name"].as_str().unwrap().to_string();
        let mut atk = match self.attack.take() {
            Some(a) if !a.seen.contains(&name) => a,
            other => {
                self.attack = other;
                return;
            }
        };
        atk.seen.insert(name.clone());
        let n = ixs[at].accounts.len();
        let payer = self.payer.pubkey();
        // Account names in instruction order (composite groups flattened), from the IDL.
        fn flatten(v: &serde_json::Value, out: &mut Vec<String>) {
            for a in v.as_array().unwrap() {
                match a.get("accounts") {
                    Some(inner) => flatten(inner, out),
                    None => out.push(a["name"].as_str().unwrap().to_string()),
                }
            }
        }
        let mut names = Vec::new();
        flatten(&def["accounts"], &mut names);
        let impostor = kp();
        self.svm.airdrop(&impostor.pubkey(), 1_000_000_000).unwrap();
        let mut extra: Vec<(String, Instruction)> = Vec::new();
        for (pos, name) in names.iter().enumerate().take(n) {
            let m = &ixs[at].accounts[pos];
            if name == "owner" && !m.is_signer && m.pubkey != payer {
                let mut i = ixs[at].clone();
                i.accounts[pos].pubkey = payer;
                extra.push((format!("{name}[{pos}] caller's own account as owner"), i));
            }
            if name == "creator" && m.is_signer {
                let mut i = ixs[at].clone();
                i.accounts[pos].pubkey = impostor.pubkey();
                extra.push((format!("{name}[{pos}] another signer as creator"), i));
            }
        }
        // A flag another instruction (or the fee payer) sets on the same key cannot be removed.
        let elsewhere = |k: &Pk, f: fn(&AccountMeta) -> bool| {
            ixs.iter()
                .enumerate()
                .any(|(j, i)| j != at && i.accounts.iter().any(|a| a.pubkey == *k && f(a)))
        };
        let mut variants: Vec<(String, Instruction)> = Vec::new();
        for pos in 0..n {
            let m = ixs[at].accounts[pos].clone();
            let signed_anyway = m.pubkey == payer || elsewhere(&m.pubkey, |a| a.is_signer);
            let writable_anyway = m.pubkey == payer || elsewhere(&m.pubkey, |a| a.is_writable);
            let mut push = |what: String, f: &dyn Fn(&mut AccountMeta)| {
                let mut i = ixs[at].clone();
                f(&mut i.accounts[pos]);
                variants.push((format!("{name}[{pos}] {what}"), i));
            };
            if !m.is_signer {
                let r = Pk::new_unique();
                push("random account".into(), &move |a| a.pubkey = r);
            } else if !signed_anyway {
                push("unsigned".into(), &|a| a.is_signer = false);
            }
            if m.is_signer {
                // A signer can only be dropped; its key cannot be replaced without its keypair.
                continue;
            }
            if let Some(o) = atk.other.get(&m.pubkey).copied() {
                push("other market's account".into(), &move |a| a.pubkey = o);
            }
            if m.is_writable {
                if !writable_anyway {
                    push("read-only".into(), &|a| a.is_writable = false);
                }
                for other in ixs[at]
                    .accounts
                    .iter()
                    .filter(|o| o.pubkey != m.pubkey && o.is_writable)
                    .take(3)
                {
                    let k = other.pubkey;
                    push(format!("duplicate of {k}"), &move |a| a.pubkey = k);
                }
            }
            let is_token = self
                .svm
                .get_account(&m.pubkey)
                .map(|a| a.owner == spl_token::ID)
                .unwrap_or(false);
            if is_token
                && self.svm.get_account(&m.pubkey).unwrap().data.len()
                    == spl_token::state::Account::LEN
            {
                let f = atk.foreign_token;
                push("foreign-mint token account".into(), &move |a| a.pubkey = f);
            }
        }
        let mut with_impostor: Vec<&Keypair> = signers.to_vec();
        with_impostor.push(&impostor);
        variants.extend(extra);
        for (what, v) in variants {
            let mut tx = ixs.to_vec();
            tx[at] = v;
            atk.tried += 1;
            let got = match self.raw_send(&tx, &with_impostor) {
                Ok(_) => "success".to_string(),
                Err(e) => err_name(&e),
            };
            if got == base {
                eprintln!("ACCEPTED {what}: {got}");
                atk.accepted.push(format!("{what}: {got}"));
            }
        }
        self.attack = Some(atk);
    }

    /// The outcome of a transaction without sending it: attacks run first, then the real call.
    fn attack_then_send(
        &mut self,
        name: &str,
        ixs: &[Instruction],
        signers: &[&Keypair],
        base: &str,
    ) -> TxResult {
        if self.attack.is_some() {
            self.substitute(ixs, signers, base);
        }
        self.send(name, ixs, signers)
    }

    /// Simulate `ixs` (nothing is committed) and return the transaction metadata: compute units,
    /// return data, inner instructions (events) and logs.
    pub fn sim(&mut self, ixs: &[Instruction], signers: &[&Keypair]) -> TxResult {
        let mut all = vec![compute_budget(CU_LIMIT)];
        all.extend_from_slice(ixs);
        let msg = Message::new(&all, Some(&self.payer.pubkey()));
        let need = &msg.account_keys[..usize::from(msg.header.num_required_signatures)];
        let mut keys: Vec<&Keypair> = vec![&self.payer];
        for s in signers {
            if need.contains(&s.pubkey()) && !keys.iter().any(|k| k.pubkey() == s.pubkey()) {
                keys.push(s);
            }
        }
        let tx = Transaction::new(&keys, msg, self.svm.latest_blockhash());
        self.svm.simulate_transaction(tx).map(|s| s.meta)
    }

    /// The outcome of `ixs` without committing it ("success" or the error name).
    pub fn simulate(&mut self, ixs: &[Instruction], signers: &[&Keypair]) -> String {
        let mut all = vec![compute_budget(CU_LIMIT)];
        all.extend_from_slice(ixs);
        let msg = Message::new(&all, Some(&self.payer.pubkey()));
        let need = &msg.account_keys[..usize::from(msg.header.num_required_signatures)];
        let mut keys: Vec<&Keypair> = vec![&self.payer];
        for s in signers {
            if need.contains(&s.pubkey()) && !keys.iter().any(|k| k.pubkey() == s.pubkey()) {
                keys.push(s);
            }
        }
        let tx = Transaction::new(&keys, msg, self.svm.latest_blockhash());
        match self.svm.simulate_transaction(tx) {
            Ok(_) => "success".into(),
            Err(e) => err_name(&e),
        }
    }

    /// Attack an instruction whatever its outcome in the current state (simulated first), then
    /// send it for real; returns the unmodified outcome.
    pub fn probe_or_ok(&mut self, name: &str, ixs: &[Instruction], signers: &[&Keypair]) -> String {
        let base = self.simulate(ixs, signers);
        self.substitute(ixs, signers, &base);
        let _ = self.send(name, ixs, signers);
        base
    }

    /// Attack an instruction whose valid call fails in the current state (for instructions no
    /// journey reaches successfully); returns the base error.
    pub fn probe(&mut self, name: &str, ixs: &[Instruction], signers: &[&Keypair]) -> String {
        let base = match self.raw_send(ixs, signers) {
            Ok(_) => panic!("{name}: probe expected a failing base"),
            Err(e) => err_name(&e),
        };
        self.substitute(ixs, signers, &base);
        base
    }

    pub fn ok(
        &mut self,
        name: &str,
        ixs: &[Instruction],
        signers: &[&Keypair],
    ) -> TransactionMetadata {
        match self.attack_then_send(name, ixs, signers, "success") {
            Ok(m) => m,
            Err(e) => panic!("{name} failed: {:?}\n{:#?}", e.err, e.meta.logs),
        }
    }

    /// The transaction must fail with the named error.
    pub fn fails(&mut self, name: &str, ixs: &[Instruction], signers: &[&Keypair], want: &str) {
        match self.send(name, ixs, signers) {
            Ok(m) => panic!("{name}: expected {want}, succeeded\n{:#?}", m.logs),
            Err(e) => {
                let got = err_name(&e);
                assert_eq!(got, want, "{name}: wrong error\n{:#?}", e.meta.logs);
            }
        }
    }

    // ------------------------------------------------------------------ tokens

    pub fn new_mint(&mut self, decimals: u8) -> Pk {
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
        if amount != 0 {
            self.ok("spl:account", &ixs, &[&payer, &acct, &auth]);
        } else {
            self.ok("spl:account", &ixs, &[&payer, &acct]);
        }
        acct.pubkey()
    }

    pub fn token_balance(&self, acct: &Pk) -> u64 {
        let a = self.svm.get_account(acct).expect("token account");
        spl_token::state::Account::unpack(&a.data).unwrap().amount
    }

    // ------------------------------------------------------------------ accounts

    pub fn data(&self, k: &Pk) -> Vec<u8> {
        self.svm.get_account(k).map(|a| a.data).unwrap_or_default()
    }

    pub fn anchor<T: anchor_lang::AccountDeserialize>(&self, k: &Pk) -> T {
        T::try_deserialize(&mut &self.data(k)[..]).expect("account")
    }

    /// A zero-copy account's struct (after the discriminator).
    pub fn zc<T: bytemuck::Pod + Discriminator>(&self, k: &Pk) -> T {
        let d = self.data(k);
        assert_eq!(&d[..8], T::DISCRIMINATOR, "discriminator");
        *bytemuck::from_bytes(&d[8..8 + std::mem::size_of::<T>()])
    }

    /// The engine's `Market` state of a market.
    pub fn engine(&self, market: &Pk) -> eros_risk::Market {
        let d = self.data(market);
        let off = eros_engine::state::ENGINE_OFFSET;
        bytemuck::pod_read_unaligned(&d[off..off + eros_engine::state::ENGINE_BYTES])
    }

    // ------------------------------------------------------------------ program instructions

    pub fn global_args(&self) -> GlobalArgs {
        GlobalArgs {
            governance: self.governance.pubkey(),
            treasury: self.treasury.pubkey(),
            registry: self.registry.pubkey(),
            resolution_authority: self.resolution.pubkey(),
            backstop_allocator: self.governance.pubkey(),
            pricing_profile: 1,
            cluster_tag: self.cluster_tag,
        }
    }

    pub fn ix_initialize_global(&self, authority: &Pk, mint: &Pk, args: GlobalArgs) -> Instruction {
        ix(
            eros_engine::accounts::InitializeGlobal {
                payer: self.payer.pubkey(),
                upgrade_authority: *authority,
                program: id(),
                program_data: self.programdata(),
                global: global_pda(),
                collateral_vault: vault_pda(),
                vault_token: vault_token_pda(),
                mint: *mint,
                treasury_vault: vault_account_pda(&args.treasury),
                token_program: spl_token::ID,
                system_program: solana_sdk_ids::system_program::id(),
            },
            eros_engine::instruction::InitializeGlobal { args },
        )
    }

    pub fn init_global(&mut self) {
        let i = self.ix_initialize_global(&self.upgrade.pubkey(), &self.mint, self.global_args());
        let up = self.upgrade.insecure_clone();
        self.ok("initialize_global", &[i], &[&up]);
    }

    /// A listing valid for this deployment, listed now and resolving in ten days.
    pub fn listing(&self, market_id: [u8; 32]) -> ListingArgs {
        let now = u64::try_from(self.now()).unwrap();
        let w = |v: u128| {
            let mut b = [0u8; 32];
            b[..16].copy_from_slice(&v.to_le_bytes());
            b
        };
        ListingArgs {
            market_id,
            token: self.mint,
            registry: self.registry.pubkey(),
            resolution_authority: self.resolution.pubkey(),
            monitor: self.monitor.pubkey(),
            governance: self.governance.pubkey(),
            source_hash: [4; 32],
            rules_hash: [5; 32],
            index_source_id: [2; 32],
            index_signer: self.index_signer.pubkey(),
            index_rules_hash: [3; 32],
            scheduled_t: now + 10 * 86_400,
            listed_at: now,
            capture_grace_secs: 3600,
            void_secs: 30 * 86_400,
            min_order_lots: 1,
            max_order_lots: u64::from(u32::MAX),
            max_liq_lots_per_slot: 10_000_000,
            fallback_price_wad: w(Q / 2),
            deployment_cap_x: w(5),
            depth_n_lots: w(500),
            max_spread_wad: w(Q / 20),
            bootstrap_band_wad: w(Q / 20),
            max_traders: 1024,
            fallback_listed: 1,
            template: 0,
            funding_enabled: 0,
        }
    }

    pub fn ix_create_market(
        &self,
        registry: &Pk,
        market: &Pk,
        listing: ListingArgs,
        hash: [u8; 32],
        cap: u32,
    ) -> Instruction {
        ix(
            eros_engine::accounts::CreateMarket {
                payer: self.payer.pubkey(),
                registry: *registry,
                global: global_pda(),
                market: *market,
                system_program: solana_sdk_ids::system_program::id(),
            },
            eros_engine::instruction::CreateMarket {
                listing,
                listing_hash: hash,
                book_capacity: cap,
            },
        )
    }

    /// `SystemProgram.createAccount` for a program-owned keypair account of `len` bytes.
    pub fn ix_create_big(&self, k: &Keypair, len: usize) -> Instruction {
        let rent = self.svm.minimum_balance_for_rent_exemption(len);
        anchor_lang::solana_program::system_instruction::create_account(
            &self.payer.pubkey(),
            &k.pubkey(),
            rent,
            len as u64,
            &id(),
        )
    }

    pub fn ix_init_market_accounts(&self, k: &MarketKeys) -> Instruction {
        ix(
            eros_engine::accounts::InitMarketAccounts {
                creator: self.payer.pubkey(),
                global: global_pda(),
                collateral_vault: vault_pda(),
                market: k.market,
                book: k.book.pubkey(),
                traders: k.traders.pubkey(),
                observations: k.observations.pubkey(),
                reserve: k.reserve.pubkey(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::InitMarketAccounts {},
        )
    }

    pub fn new_market_keys(id_byte: u8) -> MarketKeys {
        let id = [id_byte; 32];
        MarketKeys {
            id,
            market: market_pda(&id),
            book: kp(),
            traders: kp(),
            observations: kp(),
            reserve: kp(),
        }
    }

    /// The four `createAccount`s of a market's large accounts.
    pub fn ix_create_market_accounts(&self, k: &MarketKeys, cap: u32) -> Vec<Instruction> {
        use eros_engine::state::*;
        vec![
            self.ix_create_big(&k.book, book_bytes(cap)),
            self.ix_create_big(&k.traders, table_bytes(0)),
            self.ix_create_big(&k.observations, OBS_BYTES),
            self.ix_create_big(&k.reserve, RESERVE_BYTES),
        ]
    }

    /// create_market + the large accounts + init_market_accounts.
    pub fn new_market(&mut self, id_byte: u8, cap: u32) -> MarketKeys {
        self.new_market_with(id_byte, cap, |_| {})
    }

    /// `new_market` with an edited listing.
    pub fn new_market_with(
        &mut self,
        id_byte: u8,
        cap: u32,
        edit: impl FnOnce(&mut ListingArgs),
    ) -> MarketKeys {
        let k = Self::new_market_keys(id_byte);
        let mut l = self.listing(k.id);
        edit(&mut l);
        let h = listing_hash(&l);
        let reg = self.registry.insecure_clone();
        let i = self.ix_create_market(&reg.pubkey(), &k.market, l, h, cap);
        self.ok("create_market", &[i], &[&reg]);
        let mut ixs = self.ix_create_market_accounts(&k, cap);
        ixs.push(self.ix_init_market_accounts(&k));
        let signers = [
            k.book.insecure_clone(),
            k.traders.insecure_clone(),
            k.observations.insecure_clone(),
            k.reserve.insecure_clone(),
        ];
        let refs: Vec<&Keypair> = signers.iter().collect();
        self.ok("init_market_accounts", &ixs, &refs);
        k
    }
}

// ---------------------------------------------------------------------- vault and market ixs

impl Env {
    pub fn custody_accounts(&self) -> eros_engine::accounts::Custody {
        eros_engine::accounts::Custody {
            global: global_pda(),
            collateral_vault: vault_pda(),
            vault_token: vault_token_pda(),
            mint: self.mint,
            token_program: spl_token::ID,
        }
    }

    pub fn core(k: &MarketKeys) -> eros_engine::accounts::MarketCore {
        eros_engine::accounts::MarketCore {
            market: k.market,
            traders: k.traders.pubkey(),
            observations: k.observations.pubkey(),
            reserve: k.reserve.pubkey(),
        }
    }

    pub fn ix_deposit(&self, owner: &Pk, from: &Pk, atoms: u64) -> Instruction {
        ix(
            eros_engine::accounts::Deposit {
                owner: *owner,
                custody: self.custody_accounts(),
                owner_token: *from,
                vault_account: vault_account_pda(owner),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::Deposit { atoms },
        )
    }

    pub fn ix_withdraw(&self, owner: &Pk, to: &Pk, atoms: u64) -> Instruction {
        ix(
            eros_engine::accounts::Withdraw {
                owner: *owner,
                custody: self.custody_accounts(),
                owner_token: *to,
                vault_account: vault_account_pda(owner),
            },
            eros_engine::instruction::Withdraw { atoms },
        )
    }

    pub fn ix_allocate(&self, owner: &Pk, k: &MarketKeys, atoms: u64) -> Instruction {
        ix(
            eros_engine::accounts::Allocate {
                owner: *owner,
                core: Self::core(k),
                global: global_pda(),
                vault_account: vault_account_pda(owner),
                trader_index: trader_pda(&k.market, owner),
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::Allocate { atoms },
        )
    }

    pub fn ix_allocate_reserve(&self, owner: &Pk, k: &MarketKeys, atoms: u64) -> Instruction {
        ix(
            eros_engine::accounts::AllocateReserve {
                owner: *owner,
                core: Self::core(k),
                vault_account: vault_account_pda(owner),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::AllocateReserve { atoms },
        )
    }

    pub fn ix_release(&self, owner: &Pk, k: &MarketKeys, atoms: u64) -> Instruction {
        ix(
            eros_engine::accounts::Release {
                owner: *owner,
                core: Self::core(k),
                vault_account: vault_account_pda(owner),
                trader_index: trader_pda(&k.market, owner),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::Release { atoms },
        )
    }

    pub fn ix_activate_market(&self, gov: &Pk, k: &MarketKeys) -> Instruction {
        ix(
            eros_engine::accounts::ActivateMarket {
                governance: *gov,
                core: Self::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::ActivateMarket {},
        )
    }

    /// A funded wallet with a token account holding `usdc` whole USDC.
    pub fn wallet(&mut self, usdc: u64) -> (Keypair, Pk) {
        let w = kp();
        self.fund(w.pubkey(), 100_000_000_000);
        let mint = self.mint;
        let t = self.token_account(&mint, &w.pubkey(), usdc * USDC);
        (w, t)
    }

    /// `freeAtoms` and `feeEscrowQ` of an owner (zero when the vault account does not exist).
    pub fn free_atoms(&self, owner: &Pk) -> u128 {
        let d = self.data(&vault_account_pda(owner));
        if d.is_empty() {
            return 0;
        }
        let v: eros_engine::state::VaultAccount = bytemuck::pod_read_unaligned(&d[8..8 + 104]);
        words(v.free_atoms)
    }

    pub fn recognized_atoms(&self) -> u128 {
        let v: eros_engine::state::CollateralVault = self.zc(&vault_pda());
        words(v.recognized_atoms)
    }
}

/// A 4-word little-endian value that fits u128 (test amounts).
pub fn words(w: [u64; 4]) -> u128 {
    assert_eq!((w[2], w[3]), (0, 0), "value above u128");
    u128::from(w[0]) | (u128::from(w[1]) << 64)
}

/// An Anchor instruction to this program.
pub fn ix(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: id(),
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

/// `ComputeBudgetInstruction::SetComputeUnitLimit`.
pub fn compute_budget(units: u32) -> Instruction {
    Instruction::new_with_bytes(
        solana_sdk_ids::compute_budget::id(),
        &[&[2u8][..], &units.to_le_bytes()].concat(),
        vec![],
    )
}

/// Replace account `i` of an instruction (for substitution attacks).
pub fn swap(mut i: Instruction, at: usize, key: Pk, signer: Option<bool>) -> Instruction {
    let m = &mut i.accounts[at];
    m.pubkey = key;
    if let Some(s) = signer {
        m.is_signer = s;
    }
    i
}

pub fn meta(key: Pk, writable: bool) -> AccountMeta {
    if writable {
        AccountMeta::new(key, false)
    } else {
        AccountMeta::new_readonly(key, false)
    }
}

/// The listing's stored (`ListingS`, `#[repr(C)]`) bytes, built by hand from the field layout:
/// eleven 32-byte keys and hashes, seven u64, five 32-byte little-endian wide values, a u32 and
/// four u8 (the last one padding) = 576 bytes, every field at its natural alignment.
pub fn listing_bytes(l: &ListingArgs) -> Vec<u8> {
    let mut b = Vec::with_capacity(576);
    for k in [
        l.market_id,
        l.token.to_bytes(),
        l.registry.to_bytes(),
        l.resolution_authority.to_bytes(),
        l.monitor.to_bytes(),
        l.governance.to_bytes(),
        l.source_hash,
        l.rules_hash,
        l.index_source_id,
        l.index_signer.to_bytes(),
        l.index_rules_hash,
    ] {
        b.extend_from_slice(&k);
    }
    for v in [
        l.scheduled_t,
        l.listed_at,
        l.capture_grace_secs,
        l.void_secs,
        l.min_order_lots,
        l.max_order_lots,
        l.max_liq_lots_per_slot,
    ] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for w in [
        l.fallback_price_wad,
        l.deployment_cap_x,
        l.depth_n_lots,
        l.max_spread_wad,
        l.bootstrap_band_wad,
    ] {
        b.extend_from_slice(&w);
    }
    b.extend_from_slice(&l.max_traders.to_le_bytes());
    b.extend_from_slice(&[l.fallback_listed, l.template, l.funding_enabled, 0]);
    assert_eq!(b.len(), 576);
    assert_eq!(b.len(), std::mem::size_of::<eros_risk::state::ListingS>());
    b
}

/// The listing hash, computed independently of the program: sha256 over (len, part) pairs of
/// the domain and the hand-built listing bytes (SD-21).
pub fn listing_hash(l: &ListingArgs) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let bytes = listing_bytes(l);
    let parts: [&[u8]; 2] = [b"eros.risk.listing.v1", &bytes];
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().into()
}

/// The error name a failed transaction reported: the Anchor error code from the log, or the
/// runtime error.
pub fn err_name(e: &FailedTransactionMetadata) -> String {
    for l in &e.meta.logs {
        if let Some(i) = l.find("Error Code: ") {
            let rest = &l[i + 12..];
            return rest.split('.').next().unwrap_or(rest).to_string();
        }
    }
    for l in &e.meta.logs {
        if l.contains("already in use") {
            return "AlreadyInUse".into();
        }
    }
    format!("{:?}", e.err)
}

/// Every engine event the transaction emitted, in order (from the `emit_cpi!` self-CPIs).
pub fn engine_events(m: &TransactionMetadata) -> Vec<EngineEvent> {
    let tag = anchor_lang::event::EVENT_IX_TAG_LE;
    let disc = eros_engine::views::EngineEvents::DISCRIMINATOR;
    let mut out = Vec::new();
    for group in &m.inner_instructions {
        for inner in group {
            let d = &inner.instruction.data;
            if d.len() > 16 && &d[..8] == tag && &d[8..16] == disc {
                let ev = eros_engine::views::EngineEvents::deserialize(&mut &d[16..]).unwrap();
                out.extend(ev.events);
            }
        }
    }
    out
}

/// The program-level events of type `E` the transaction emitted.
pub fn program_events<E: anchor_lang::Event + AnchorDeserialize + Discriminator>(
    m: &TransactionMetadata,
) -> Vec<E> {
    let tag = anchor_lang::event::EVENT_IX_TAG_LE;
    let mut out = Vec::new();
    for group in &m.inner_instructions {
        for inner in group {
            let d = &inner.instruction.data;
            if d.len() > 8 + E::DISCRIMINATOR.len()
                && &d[..8] == tag
                && &d[8..8 + E::DISCRIMINATOR.len()] == E::DISCRIMINATOR
            {
                out.push(E::deserialize(&mut &d[8 + E::DISCRIMINATOR.len()..]).unwrap());
            }
        }
    }
    out
}

impl Env {
    /// A wallet whose token account is written directly (no SPL transactions): for tests that
    /// need many traders. The vault's own balances still move only by real transfers.
    pub fn fast_wallet(&mut self, usdc: u64) -> (Keypair, Pk) {
        assert!(
            self.validator.is_none(),
            "fast_wallet writes accounts directly; use wallet() on a validator"
        );
        let w = kp();
        self.svm.airdrop(&w.pubkey(), 10_000_000_000).unwrap();
        let t = kp().pubkey();
        let acct = spl_token::state::Account {
            mint: self.mint,
            owner: w.pubkey(),
            amount: usdc * USDC,
            state: spl_token::state::AccountState::Initialized,
            ..Default::default()
        };
        let mut data = vec![0u8; spl_token::state::Account::LEN];
        spl_token::state::Account::pack(acct, &mut data).unwrap();
        let lamports = self.svm.minimum_balance_for_rent_exemption(data.len());
        self.svm
            .set_account(
                t,
                solana_account::Account {
                    lamports,
                    data,
                    owner: spl_token::ID,
                    executable: false,
                    rent_epoch: 0,
                },
            )
            .unwrap();
        // The mint's supply must cover the new tokens.
        let mut m = self.svm.get_account(&self.mint).unwrap();
        let mut mint = spl_token::state::Mint::unpack(&m.data).unwrap();
        mint.supply += usdc * USDC;
        spl_token::state::Mint::pack(mint, &mut m.data).unwrap();
        self.svm.set_account(self.mint, m).unwrap();
        (w, t)
    }
}

// ---------------------------------------------------------------------- trading and keepers

impl Env {
    pub fn ix_trade(&self, owner: &Pk, k: &MarketKeys, data: impl InstructionData) -> Instruction {
        ix(
            eros_engine::accounts::Trade {
                owner: *owner,
                core: Self::core(k),
                book: k.book.pubkey(),
                trader_index: trader_pda(&k.market, owner),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn ix_place(&self, owner: &Pk, k: &MarketKeys, p: eros_engine::PlaceArgs) -> Instruction {
        self.ix_trade(owner, k, eros_engine::instruction::PlaceOrder { args: p })
    }

    /// A permissionless `Keep` instruction.
    pub fn ix_keep(&self, k: &MarketKeys, data: impl InstructionData) -> Instruction {
        ix(
            eros_engine::accounts::Keep {
                core: Self::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn read_core(k: &MarketKeys) -> eros_engine::accounts::ReadCore {
        eros_engine::accounts::ReadCore {
            market: k.market,
            traders: k.traders.pubkey(),
            observations: k.observations.pubkey(),
            reserve: k.reserve.pubkey(),
        }
    }

    pub fn ix_read(&self, k: &MarketKeys, data: impl InstructionData) -> Instruction {
        ix(
            eros_engine::accounts::Read {
                core: Self::read_core(k),
            },
            data,
        )
    }

    pub fn ix_read_book(&self, k: &MarketKeys, data: impl InstructionData) -> Instruction {
        ix(
            eros_engine::accounts::ReadBook {
                core: Self::read_core(k),
                book: k.book.pubkey(),
            },
            data,
        )
    }

    pub fn ix_sample_perp(&self, k: &MarketKeys) -> Instruction {
        ix(
            eros_engine::accounts::KeepBook {
                core: Self::core(k),
                book: k.book.pubkey(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::SamplePerp {},
        )
    }

    /// The listing's index observation at `t` for price `price_wad`.
    pub fn observation(
        &self,
        k: &MarketKeys,
        seq: u64,
        t: u64,
        price_wad: u128,
    ) -> eros_engine::ObservationArgs {
        let l = self.listing(k.id);
        let cent = Q / 100;
        eros_engine::ObservationArgs {
            market_id: k.id,
            source_id: l.index_source_id,
            sequence: seq,
            observed_at: t,
            published_at: t,
            price_wad: le(price_wad),
            impact_bid_wad: le(price_wad - cent),
            impact_ask_wad: le(price_wad + cent),
            bid_depth_lots: le(500),
            ask_depth_lots: le(500),
            source_rules_hash: l.index_rules_hash,
        }
    }

    /// [ed25519 verification of `signer`'s signature over the digest, submit_observation].
    pub fn ix_observe(
        &self,
        k: &MarketKeys,
        o: eros_engine::ObservationArgs,
        signer: &Keypair,
    ) -> Vec<Instruction> {
        let digest = observation_digest(&self.cluster_tag, &o);
        let sig = signer.sign_message(&digest);
        let sig: [u8; 64] = sig.as_ref().try_into().unwrap();
        let ed = solana_ed25519_program::new_ed25519_instruction_with_signature(
            &digest,
            &sig,
            &signer.pubkey().to_bytes(),
        );
        let submit = ix(
            eros_engine::accounts::SubmitObservation {
                core: Self::core(k),
                instructions: solana_sdk_ids::sysvar::instructions::ID,
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::SubmitObservation { obs: o },
        );
        vec![ed, submit]
    }

    /// Index observations every 10 s over [from, to] at `price_wad`, each followed by a book
    /// capture, advancing the clock and the slot.
    pub fn feed(&mut self, k: &MarketKeys, from: i64, to: i64, price_wad: u128) {
        let mut t = from;
        while t <= to {
            self.set_time(t);
            let seq = self.engine(&k.market).price.source_last_sequence + 1;
            let o = self.observation(k, seq, t as u64, price_wad);
            let s = self.index_signer.insecure_clone();
            let ixs = self.ix_observe(k, o, &s);
            self.ok("submit_observation", &ixs, &[]);
            let i = self.ix_sample_perp(k);
            self.ok("sample_perp", &[i], &[]);
            t += 10;
        }
    }
}

/// 32-byte little-endian of a u128 (wide argument and event encoding).
pub fn le(v: u128) -> [u8; 32] {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(&v.to_le_bytes());
    b
}

/// The observation digest, computed independently from SD-08:
/// `sha256(domain || payload)`, `domain = sha256("eros:" || "observation" || program_id ||
/// cluster_tag || version)` with version 1 as u32 little-endian, the payload the 280-byte Borsh
/// encoding of the observation.
pub fn observation_digest(cluster_tag: &[u8; 32], o: &eros_engine::ObservationArgs) -> [u8; 32] {
    use anchor_lang::AnchorSerialize;
    use sha2::{Digest, Sha256};
    let mut payload = Vec::new();
    o.serialize(&mut payload).unwrap();
    assert_eq!(payload.len(), 280);
    let mut d = Sha256::new();
    d.update(b"eros:");
    d.update(b"observation");
    d.update(id().as_ref());
    d.update(cluster_tag);
    d.update(1u32.to_le_bytes());
    let domain: [u8; 32] = d.finalize().into();
    let mut h = Sha256::new();
    h.update(domain);
    h.update(&payload);
    h.finalize().into()
}

pub fn place(kind: u8, buy: bool, tick: u16, size: u64) -> eros_engine::PlaceArgs {
    eros_engine::PlaceArgs {
        kind,
        is_buy: buy,
        reduce_only: false,
        tick,
        size,
        max_fills: eros_engine::state::DEFAULT_MAX_FILLS,
        expiry_slot: 0,
    }
}

/// The return data of a successful transaction.
pub fn returned(m: &TransactionMetadata) -> Vec<u8> {
    m.return_data.data.clone()
}

impl Env {
    pub fn ix_resolve(
        &self,
        authority: &Pk,
        k: &MarketKeys,
        data: impl InstructionData,
    ) -> Instruction {
        ix(
            eros_engine::accounts::Resolve {
                resolution_authority: *authority,
                global: global_pda(),
                core: Self::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    pub fn ix_prepare_payout(&self, k: &MarketKeys, max_accounts: u64) -> Instruction {
        ix(
            eros_engine::accounts::PreparePayout {
                core: Self::core(k),
                global: global_pda(),
                collateral_vault: vault_pda(),
                treasury_vault: vault_account_pda(&self.treasury.pubkey()),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::PreparePayoutChunk { max_accounts },
        )
    }

    pub fn ix_claim(&self, owner: &Pk, to: &Pk, k: &MarketKeys) -> Instruction {
        ix(
            eros_engine::accounts::Claim {
                owner: *owner,
                core: Self::core(k),
                custody: self.custody_accounts(),
                owner_token: *to,
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::Claim {},
        )
    }

    /// `redeem_reserve` for `owner`, sent by anyone.
    pub fn ix_redeem(&self, owner: &Pk, k: &MarketKeys) -> Instruction {
        ix(
            eros_engine::accounts::RedeemReserve {
                owner: *owner,
                core: Self::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::RedeemReserve {},
        )
    }

    pub fn ix_reserve(
        &self,
        owner: &Pk,
        k: &MarketKeys,
        data: impl InstructionData,
    ) -> Instruction {
        ix(
            eros_engine::accounts::ReserveHolder {
                owner: *owner,
                core: Self::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            data,
        )
    }

    /// `backstop_fund`: `allocator` earmarks `atoms` from `from` to market `k`.
    pub fn ix_backstop_fund(
        &self,
        allocator: &Pk,
        from: &Pk,
        k: &MarketKeys,
        atoms: u64,
    ) -> Instruction {
        ix(
            eros_engine::accounts::BackstopFund {
                allocator: *allocator,
                global: global_pda(),
                market: k.market,
                ledger: pda(&[eros_engine::state::BACKSTOP_SEED, k.market.as_ref()]),
                backstop: pda(&[eros_engine::state::BACKSTOP_SEED]),
                backstop_token: pda(&[
                    eros_engine::state::BACKSTOP_SEED,
                    eros_engine::state::VAULT_TOKEN_SEED,
                ]),
                from: *from,
                mint: self.mint,
                token_program: anchor_spl::token::spl_token::ID,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::BackstopFund { atoms },
        )
    }

    /// `roll_pages` with the caller's expected (epoch, work, cursor).
    pub fn ix_roll_pages(
        k: &MarketKeys,
        epoch: u64,
        work: u8,
        cursor: u64,
        max_pages: u8,
    ) -> Instruction {
        ix(
            eros_engine::accounts::Keep {
                core: Env::core(k),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::RollPages {
                expected_epoch: epoch,
                expected_work: work,
                expected_cursor: cursor,
                max_pages,
            },
        )
    }

    /// `grow_book`: `payer` adds `additional` order slots to `book` (normally `k.book`).
    pub fn ix_grow_book(
        &self,
        payer: &Pk,
        k: &MarketKeys,
        book: Pk,
        additional: u32,
    ) -> Instruction {
        ix(
            eros_engine::accounts::GrowBook {
                payer: *payer,
                market: k.market,
                book,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: event_authority(),
                program: id(),
            },
            eros_engine::instruction::GrowBook { additional },
        )
    }

    /// A seeded (10,000 USDC), activated 1x market with a book of `cap` slots and `n` funded
    /// traders (1,000 USDC each, allocated), the index fed for a minute.
    pub fn trading_market(&mut self, n: usize, cap: u32) -> (MarketKeys, Vec<Keypair>) {
        self.init_global();
        let k = self.new_market(1, cap);
        let (lp, lp_t) = self.wallet(10_000);
        let ixs = [
            self.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
            self.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
        ];
        self.ok("deposit+allocate_reserve", &ixs, &[&lp]);
        let gov = self.governance.insecure_clone();
        let i = self.ix_activate_market(&gov.pubkey(), &k);
        self.ok("activate_market", &[i], &[&gov]);
        let mut ws = Vec::new();
        for _ in 0..n {
            let (w, t) = self.fast_wallet(1_000);
            let ixs = [
                self.ix_deposit(&w.pubkey(), &t, 1_000 * USDC),
                self.ix_allocate(&w.pubkey(), &k, 1_000 * USDC),
            ];
            self.ok("deposit+allocate", &ixs, &[&w]);
            ws.push(w);
        }
        let t0 = self.now();
        self.feed(&k, t0, t0 + 60, Q / 2);
        (k, ws)
    }

    /// Finish a rollover already begun: pages until done, then finish.
    pub fn roll_rest(&mut self, k: &MarketKeys) {
        loop {
            let i = self.ix_keep(k, eros_engine::instruction::RollPage { maximum: 32 });
            let m = self.ok("roll_page", &[i], &[]);
            if returned(&m) == [1] {
                break;
            }
        }
        let i = self.ix_keep(k, eros_engine::instruction::FinishRollover {});
        self.ok("finish_rollover", &[i], &[]);
    }

    /// One complete rollover: begin, pages until done, finish.
    pub fn roll(&mut self, k: &MarketKeys) {
        let i = self.ix_keep(k, eros_engine::instruction::BeginRollover {});
        self.ok("begin_rollover", &[i], &[]);
        loop {
            let i = self.ix_keep(k, eros_engine::instruction::RollPage { maximum: 32 });
            let m = self.ok("roll_page", &[i], &[]);
            if returned(&m) == [1] {
                break;
            }
        }
        let i = self.ix_keep(k, eros_engine::instruction::FinishRollover {});
        self.ok("finish_rollover", &[i], &[]);
    }

    /// Hourly rollovers until the current epoch contains `at` (or T), then the clock at `at`.
    pub fn advance(&mut self, k: &MarketKeys, at: i64) {
        loop {
            let e = self.engine(&k.market);
            let (end, t) = (e.acct.epoch.end as i64, e.acct.scheduled_t as i64);
            if end > at || end >= t {
                break;
            }
            self.set_time(end);
            self.roll(k);
        }
        self.set_time(at);
    }
}
