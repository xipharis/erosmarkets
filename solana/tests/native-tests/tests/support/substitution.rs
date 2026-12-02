//! Account constraints exercised immediately before the lifecycle's first successful call to
//! each native instruction. The four PDA-authorized calls keep the oracle as the CPI caller.
use super::oracle::{compute_budget, err_name, programdata_of, Env, Pk, CU_LIMIT};
use anchor_spl::token::spl_token;
use litesvm::{types::TransactionMetadata, LiteSVM};
use serde_json::Value;
use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

struct Definition {
    name: String,
    roles: Vec<String>,
}

impl Definition {
    fn position(&self, role: &str) -> usize {
        self.roles
            .iter()
            .position(|r| r == role)
            .unwrap_or_else(|| panic!("{}.{}", self.name, role))
    }
}

type Idl = BTreeMap<[u8; 8], Definition>;
static NATIVE: LazyLock<Idl> =
    LazyLock::new(|| definitions(include_str!("../../../../idl/eros_native.json")));
static ORACLE: LazyLock<Idl> =
    LazyLock::new(|| definitions(include_str!("../../../../idl/eros_oracle.json")));

fn definitions(json: &str) -> Idl {
    fn roles(accounts: &Value, prefix: &str, out: &mut Vec<String>) {
        for account in accounts.as_array().unwrap() {
            let name = format!("{prefix}{}", account["name"].as_str().unwrap());
            if let Some(children) = account.get("accounts") {
                roles(children, &format!("{name}."), out);
            } else {
                out.push(name);
            }
        }
    }
    let json: Value = serde_json::from_str(json).unwrap();
    json["instructions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            let mut accounts = Vec::new();
            roles(&i["accounts"], "", &mut accounts);
            (
                serde_json::from_value(i["discriminator"].clone()).unwrap(),
                Definition {
                    name: i["name"].as_str().unwrap().into(),
                    roles: accounts,
                },
            )
        })
        .collect()
}

struct DexCreate {
    before: LiteSVM,
    ix: Instruction,
    market: Keypair,
}

#[derive(Default)]
struct Coverage {
    seen: BTreeMap<String, usize>,
    alternate_mint: Pk,
    five_decimals: Pk,
    dex_create: Option<DexCreate>,
}

thread_local! { static TABLE: RefCell<Coverage> = RefCell::default(); }

pub fn install(env: &mut Env) {
    TABLE.with_borrow_mut(|t| {
        if t.seen.is_empty() {
            t.alternate_mint = env.new_mint(6);
            t.five_decimals = env.new_mint(5);
        }
    });
    env.before_send = Some(before_send);
}

pub fn finish() {
    TABLE.with_borrow_mut(|table| {
        let want: BTreeSet<_> = NATIVE.values().map(|d| &d.name).collect();
        assert_eq!(table.seen.keys().collect::<BTreeSet<_>>(), want);
        assert!(table.seen.values().all(|count| *count > 0));
        println!(
            "native account constraints exercised per instruction: {:?}",
            table.seen
        );
        *table = Coverage::default();
    });
}

/// An independent, funded fee payer lets a flagged instruction payer be made unsigned or
/// read-only. All remaining signatures come from actual lifecycle keypairs.
fn simulate(
    vm: &LiteSVM,
    env: &Env,
    ixs: &[Instruction],
    signers: &[&Keypair],
) -> (Message, Result<TransactionMetadata, String>) {
    let mut instructions = vec![compute_budget(CU_LIMIT)];
    instructions.extend_from_slice(ixs);
    let msg = Message::new(&instructions, Some(&env.guardian.pubkey()));
    let need = &msg.account_keys[..usize::from(msg.header.num_required_signatures)];
    assert!(
        1 + 64 * need.len() + msg.serialize().len() <= 1232,
        "oversize substitution transaction"
    );
    let keys: Vec<_> = need
        .iter()
        .map(|key| {
            [&env.guardian, &env.payer, &env.upgrade, &env.lister]
                .into_iter()
                .chain(signers.iter().copied())
                .find(|s| s.pubkey() == *key)
                .expect("real required signer")
        })
        .collect();
    let tx = Transaction::new(&keys, msg.clone(), vm.latest_blockhash());
    let result = vm.simulate_transaction(tx).map(|s| s.meta).map_err(|e| {
        assert!(
            e.meta.logs.iter().any(|l| {
                [eros_oracle::ID, eros_native::ID]
                    .iter()
                    .any(|id| l.starts_with(&format!("Program {id} invoke [")))
            }),
            "failed before the tested program executed: {:?}\n{:?}",
            e.err,
            e.meta.logs
        );
        assert!(
            !format!("{:?}", e.err).contains("ComputationalBudgetExceeded"),
            "{:?}",
            e.meta.logs
        );
        err_name(&e)
    });
    (msg, result)
}

struct Call<'a> {
    env: &'a Env,
    ixs: &'a [Instruction],
    signers: &'a [&'a Keypair],
    at: usize,
    native: &'a Definition,
    outer: &'a Definition,
    positions: Vec<usize>,
    count: Cell<usize>,
}

impl Call<'_> {
    fn pos(&self, role: &str) -> usize {
        self.positions[self.native.position(role)]
    }

    /// None requires refusal, Some("ok") requires success, a named error checks its exact guard.
    fn check(
        &self,
        vm: &LiteSVM,
        label: &str,
        expected: Option<&str>,
        change: impl FnOnce(&mut Instruction),
    ) {
        let mut ixs = self.ixs.to_vec();
        change(&mut ixs[self.at]);
        let (_, result) = simulate(vm, self.env, &ixs, self.signers);
        match expected {
            Some("ok") => assert!(
                result.is_ok(),
                "{} {label}: {:?}",
                self.native.name,
                result.err()
            ),
            Some(error) => assert_eq!(
                result.err().as_deref(),
                Some(error),
                "{} {label}",
                self.native.name
            ),
            None => assert!(result.is_err(), "{} accepted {label}", self.native.name),
        }
        self.count.set(self.count.get() + 1);
    }

    fn account_cases(&self, t: &Coverage) {
        let ix = &self.ixs[self.at];
        let vm = &self.env.svm;
        let direct = ix.program_id == eros_native::ID;
        let existing = |name| ix.accounts[self.pos(name)].pubkey;
        for role in &self.native.roles {
            let r = role.as_str();
            let i = self.pos(r);
            let meta = &ix.accounts[i];
            let payer_is_open = direct && r == "payer";
            // Use funded signers, real token accounts of another mint and real programs. The
            // native payer is freely selectable; the oracle's spot lister is governance-pinned.
            let foreign = match r {
                "payer" if payer_is_open => self.env.lister.pubkey(),
                "payer"
                | "governance"
                | "owner"
                | "upgrade_authority"
                | "registry"
                | "resolution_authority" => self.env.guardian.pubkey(),
                "program_data" => programdata_of(&eros_oracle::ID),
                "program" => eros_venue::ID,
                "system_program" => spl_token::ID,
                "token_program" => anchor_spl::token_2022::ID,
                "yes" => existing("no"),
                "no" => existing("yes"),
                "collateral" if self.native.name != "initialize_native" => t.alternate_mint,
                "yes_market" => existing("no_market"),
                "no_market" => existing("yes_market"),
                "yes_to" => existing("no_to"),
                "no_to" | "collateral_from" => existing("yes_to"),
                "yes_from" => existing("no_from"),
                "no_from" | "collateral_to" => existing("yes_from"),
                _ => self.env.upgrade.pubkey(),
            };
            assert_ne!(meta.pubkey, foreign, "{} {r}", self.native.name);
            self.check(
                vm,
                &format!("{r} foreign account"),
                payer_is_open.then_some("ok"),
                |v| {
                    v.accounts[i].pubkey = foreign;
                    if matches!(r, "registry" | "resolution_authority") {
                        // A genuine wallet signature cannot replace the oracle's canonical signed PDA.
                        v.accounts[i].is_signer = true;
                    }
                },
            );
            if meta.is_signer {
                self.check(vm, &format!("{r} unsigned"), None, |v| {
                    v.accounts[i].is_signer = false
                });
            }
            if meta.is_writable {
                self.check(vm, &format!("{r} read-only"), None, |v| {
                    v.accounts[i].is_writable = false
                });
                if let Some(other) = self.positions.iter().map(|p| &ix.accounts[*p]).find(|a| {
                    a.is_writable && !a.is_signer && a.pubkey != meta.pubkey && !meta.is_signer
                }) {
                    self.check(vm, &format!("{r} duplicate mutable account"), None, |v| {
                        v.accounts[i].pubkey = other.pubkey
                    });
                }
            }
            // Isolate the owner, discriminator and address of genuine native state in forks.
            if matches!(r, "config" | "vault" | "anchor") {
                if let Some(mut account) = vm
                    .get_account(&meta.pubkey)
                    .filter(|a| a.owner == eros_native::ID)
                {
                    let other = Pk::new_unique();
                    let mut fork = vm.clone();
                    fork.set_account(other, account.clone()).unwrap();
                    self.check(
                        &fork,
                        &format!("{r} identical contents off PDA"),
                        None,
                        |v| v.accounts[i].pubkey = other,
                    );
                    let mut wrong_owner = account.clone();
                    wrong_owner.owner = solana_sdk_ids::system_program::id();
                    fork.set_account(meta.pubkey, wrong_owner).unwrap();
                    self.check(&fork, &format!("{r} wrong owner at PDA"), None, |_| {});
                    account.data[..8].fill(0);
                    fork.set_account(meta.pubkey, account).unwrap();
                    self.check(
                        &fork,
                        &format!("{r} wrong discriminator at PDA"),
                        None,
                        |_| {},
                    );
                }
            }
        }
        if direct || self.native.name == "create_spot_market" {
            let error = if direct { "BadAccount" } else { "BadArgument" };
            self.check(vm, "unexpected remaining account", Some(error), |v| {
                v.accounts
                    .push(AccountMeta::new_readonly(self.env.upgrade.pubkey(), false))
            });
        }
        if self.native.name == "initialize_native" {
            let collateral = self.pos("collateral");
            self.check(vm, "five-decimal collateral", Some("BadConfig"), |v| {
                v.accounts[collateral].pubkey = t.five_decimals
            });
            self.check(
                vm,
                "authority selects another six-decimal mint",
                Some("ok"),
                |v| v.accounts[collateral].pubkey = t.alternate_mint,
            );
            self.check(
                vm,
                "authority selects an executable oracle",
                Some("ok"),
                |v| v.accounts[self.pos("oracle_program")].pubkey = eros_venue::ID,
            );
            self.check(vm, "zero governance", Some("BadConfig"), |v| {
                v.data[8..].fill(0)
            });
        }
        if self.native.name == "register_dex_markets" {
            let repeated = [ix.clone(), ix.clone()];
            assert!(
                simulate(vm, self.env, &repeated, self.signers).1.is_err(),
                "registration succeeded twice"
            );
            self.count.set(self.count.get() + 1);
            for name in ["yes_market", "no_market"] {
                let i = self.pos(name);
                let market =
                    eros_dex::MarketView::read(&self.env.data(&ix.accounts[i].pubkey)).unwrap();
                self.check(
                    vm,
                    &format!("{name} DEX owner, BookSide discriminator"),
                    Some("BadAccount"),
                    |v| v.accounts[i].pubkey = market.bids,
                );
                self.check(
                    vm,
                    &format!("{name} foreign owner"),
                    Some("BadAccount"),
                    |v| v.accounts[i].pubkey = self.env.usdc,
                );
            }
        }
        if matches!(
            self.native.name.as_str(),
            "halt" | "settle" | "settle_invalid"
        ) {
            for role in [
                "engine.global",
                "engine.traders",
                "engine.observations",
                "engine.reserve",
                "engine.event_authority",
            ] {
                let i = self.outer.position(role);
                assert_eq!(
                    ix.accounts[i],
                    AccountMeta::new_readonly(eros_oracle::ID, false)
                );
                self.check(
                    vm,
                    &format!("{role} present on spot route"),
                    Some("BadArgument"),
                    |v| {
                        v.accounts[i] = AccountMeta::new(self.env.usdc, false);
                    },
                );
            }
        }
    }

    fn cpi_authority(&self, msg: &Message, baseline: &TransactionMetadata) {
        let expected = NATIVE
            .iter()
            .find(|(_, n)| n.name == self.native.name)
            .unwrap()
            .0;
        let inner = baseline
            .inner_instructions
            .iter()
            .flatten()
            .map(|i| &i.instruction)
            .find(|ix| {
                msg.account_keys[usize::from(ix.program_id_index)] == eros_native::ID
                    && ix.data.starts_with(expected)
            })
            .unwrap_or_else(|| panic!("{} did not invoke {}", self.outer.name, self.native.name));
        let mut accounts: Vec<_> = self
            .positions
            .iter()
            .map(|p| self.ixs[self.at].accounts[*p].clone())
            .collect();
        assert_eq!(
            accounts.iter().map(|a| a.pubkey).collect::<Vec<_>>(),
            inner
                .accounts
                .iter()
                .map(|i| msg.account_keys[usize::from(*i)])
                .collect::<Vec<_>>()
        );
        // Exercise the callee's own authority check after observing the real signed oracle CPI.
        let (role, error) = if self.native.name == "create_spot_market" {
            ("registry", "OnlyRegistry")
        } else {
            ("resolution_authority", "RiskUnauthorized")
        };
        accounts[self.native.position(role)] =
            AccountMeta::new_readonly(self.env.guardian.pubkey(), true);
        let direct = Instruction {
            program_id: eros_native::ID,
            accounts,
            data: inner.data.clone(),
        };
        let result = simulate(&self.env.svm, self.env, &[direct], self.signers).1;
        assert_eq!(
            result.err().as_deref(),
            Some(error),
            "{} wallet signature",
            self.native.name
        );
        self.count.set(self.count.get() + 1);
    }

    fn dex_policy(&self, template: DexCreate) {
        let register = &self.ixs[self.at];
        let mut signers = self.signers.to_vec();
        signers.push(&template.market);
        let check = |create: Instruction, label: &str, expected: Option<&str>| {
            let (_, result) = simulate(
                &template.before,
                self.env,
                &[create, register.clone()],
                &signers,
            );
            assert_eq!(
                result.err().as_deref(),
                expected,
                "OpenBook registration {label}"
            );
            self.count.set(self.count.get() + 1);
        };
        // Re-run the actual OpenBook create followed by native registration on its pre-create
        // bank. Each alternative market is serialized by OpenBook itself; no account injection.
        check(template.ix.clone(), "control", None);
        // The pinned IDL ends create_market with quote/base lots, maker/taker fees and expiry.
        let start = template.ix.data.len() - 5 * 8;
        for (i, (name, value)) in [
            ("quote lot", 2i64),
            ("base lot", 999),
            ("maker fee", 1),
            ("taker fee", 1),
        ]
        .into_iter()
        .enumerate()
        {
            let mut create = template.ix.clone();
            let bytes = &mut create.data[start + i * 8..start + (i + 1) * 8];
            bytes.copy_from_slice(&value.to_le_bytes());
            check(create, name, Some("BadConfig"));
        }
        for (i, name) in [
            (16, "orders admin"),
            (17, "consume admin"),
            (18, "close admin"),
        ] {
            let mut create = template.ix.clone();
            assert_eq!(create.accounts[i].pubkey, eros_dex::ID);
            create.accounts[i].pubkey = self.env.governance.pubkey();
            check(create, name, Some("BadConfig"));
        }
    }
}

fn before_send(env: &mut Env, ixs: &[Instruction], signers: &[&Keypair]) {
    TABLE.with_borrow_mut(|t| {
        for (at, ix) in ixs.iter().enumerate() {
            let Some(disc) = ix.data.get(..8).and_then(|b| <[u8; 8]>::try_from(b).ok()) else {
                continue;
            };
            if ix.program_id == eros_dex::ID
                && !t.seen.contains_key("register_dex_markets")
                && disc[..] == Sha256::digest(b"global:create_market")[..8]
            {
                let market = signers
                    .iter()
                    .find(|s| s.pubkey() == ix.accounts[0].pubkey)
                    .unwrap();
                t.dex_create = Some(DexCreate {
                    before: env.svm.clone(),
                    ix: ix.clone(),
                    market: market.insecure_clone(),
                });
                continue;
            }
            let (outer, native, positions) = if ix.program_id == eros_native::ID {
                let d = &NATIVE[&disc];
                (d, d, (0..d.roles.len()).collect())
            } else if ix.program_id == eros_oracle::ID {
                let Some(d) = ORACLE.get(&disc) else { continue };
                let (name, program_role) = match d.name.as_str() {
                    "create_market" => ("create_spot_market", "engine_program"),
                    "halt_scheduled" => ("halt", "engine.program"),
                    "finalize_market" => ("settle", "engine.program"),
                    "void_market" => ("settle_invalid", "engine.program"),
                    _ => continue,
                };
                if ix.accounts[d.position(program_role)].pubkey != eros_native::ID {
                    continue;
                }
                let native = NATIVE.values().find(|n| n.name == name).unwrap();
                let positions = native
                    .roles
                    .iter()
                    .map(|r| match r.as_str() {
                        "payer" => d.position("lister"),
                        "registry" => d.position("registry_signer"),
                        "config" => d.position("engine_global"),
                        "anchor" if name == "create_spot_market" => d.position("engine_market"),
                        "anchor" => d.position("engine.market"),
                        "system_program" => d.position("system_program"),
                        "event_authority" => ix.accounts.len() - 1,
                        "program" => d.position("engine_program"),
                        "resolution_authority" => d.position("resolution_signer"),
                        other => panic!("unmapped CPI role {name}.{other}"),
                    })
                    .collect();
                (d, native, positions)
            } else {
                continue;
            };
            if t.seen.contains_key(&native.name) {
                continue;
            }
            let (msg, baseline) = simulate(&env.svm, env, ixs, signers);
            let baseline =
                baseline.unwrap_or_else(|e| panic!("{} baseline failed: {e}", native.name));
            let call = Call {
                env,
                ixs,
                at,
                signers,
                native,
                outer,
                positions,
                count: Cell::new(0),
            };
            if ix.program_id == eros_oracle::ID {
                call.cpi_authority(&msg, &baseline);
            }
            call.account_cases(t);
            if native.name == "register_dex_markets" {
                call.dex_policy(t.dex_create.take().expect("genuine OpenBook NO creation"));
            }
            t.seen.insert(native.name.clone(), call.count.get());
        }
    });
}
