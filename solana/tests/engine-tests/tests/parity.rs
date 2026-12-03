//! CP06 scenario driver, Solana side. Every `solana/tests/scenarios/*.json` runs through the real
//! program on LiteSVM, at the EVM harness's clock (same T0, same slots), and prints the canonical
//! lines `solana/scripts/parity.py` diffs against the unchanged Solidity `BookRiskEngine`:
//!   R|<step>|ok|<ret>  or  R|<step>|revert|<ErrorName>     one per step
//!   S|START, S|Acct|…, S|Mkt|…, S|Vault|…                  the final state
//! (the format of `sample_solidity_engine.py` / eros-risk `differential.rs`). Each scenario's
//! `expect` checkpoints are hand arithmetic or spec values, checked here too.
mod support;

use eros_engine::generated::EngineEvent;
use eros_engine::instruction as ixn;
use eros_engine::state::*;
use serde_json::Value;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_program_pack::Pack;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::path::PathBuf;
use support::leverage::{calibrated_5x, native};
use support::*;

/// The EVM harness clock (`sample_solidity_engine.py`): T0 and the first block.
pub const EVM_T0: i64 = 1_000_000;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Actor {
    kp: Keypair,
    token: Pk,
}

struct Run {
    env: Env,
    k: MarketKeys,
    actors: BTreeMap<u64, Actor>,
    ids: Vec<u32>,
    lines: Vec<String>,
    /// Scenario time 0: EVM_T0 on LiteSVM; the validator's clock at start in CP11's validator mode.
    t0: i64,
    /// Validator mode only: how far the scripted timeline is shifted so that its first timed step is not already in
    /// the past (setup takes real time). Fixed at the first warp, so every interval between timed steps stays as
    /// scripted (e.g. the INDEX window's 10 s sample cadence).
    shift: Option<i64>,
    /// Validator mode only: the scripted time of the previous warp. Steps between warps take real time, so each
    /// warp lasts at least its scripted interval from now.
    prev_t: i64,
}

fn u(v: &Value, f: &str) -> u64 {
    v.get(f).and_then(Value::as_u64).unwrap_or(0)
}

impl Run {
    fn set_clock(&mut self, t: i64, slot: u64) {
        if self.env.validator.is_some() {
            // A real validator's clock only moves forward: advance to t (slots follow on their own).
            self.env.set_time(t);
            return;
        }
        let mut c: anchor_lang::solana_program::clock::Clock = self.env.svm.get_sysvar();
        c.unix_timestamp = t;
        c.slot = slot;
        self.env.svm.set_sysvar(&c);
        self.env.svm.expire_blockhash();
    }

    /// The actor's keypair and token account (created on first use, empty).
    fn actor(&mut self, w: u64) -> (Keypair, Pk) {
        if !self.actors.contains_key(&w) {
            let (kp, token) = if self.env.validator.is_some() {
                self.env.wallet(0)
            } else {
                self.env.fast_wallet(0)
            };
            self.actors.insert(w, Actor { kp, token });
        }
        let a = &self.actors[&w];
        (a.kp.insecure_clone(), a.token)
    }

    /// `MockUSDC.mint(owner, atoms)`: credit the actor's token account and the mint supply.
    fn mint(&mut self, token: &Pk, atoms: u64) {
        if self.env.validator.is_some() {
            // A real mint_to by the mint authority (no direct account writes on a validator).
            let mint = self.env.mint;
            let auth = self.env.mint_auth.insecure_clone();
            let ix = anchor_spl::token::spl_token::instruction::mint_to(
                &anchor_spl::token::spl_token::ID,
                &mint,
                token,
                &auth.pubkey(),
                &[],
                atoms,
            )
            .unwrap();
            self.env.ok("spl:mint_to", &[ix], &[&auth]);
            return;
        }
        let mut acc = self.env.svm.get_account(token).unwrap();
        let mut ta = anchor_spl::token::spl_token::state::Account::unpack(&acc.data).unwrap();
        ta.amount += atoms;
        anchor_spl::token::spl_token::state::Account::pack(ta, &mut acc.data).unwrap();
        self.env.svm.set_account(*token, acc).unwrap();
        let mint = self.env.mint;
        let mut m = self.env.svm.get_account(&mint).unwrap();
        let mut mi = anchor_spl::token::spl_token::state::Mint::unpack(&m.data).unwrap();
        mi.supply += atoms;
        anchor_spl::token::spl_token::state::Mint::pack(mi, &mut m.data).unwrap();
        self.env.svm.set_account(mint, m).unwrap();
    }

    /// Send one step; record `R|i|ok|<ret>` or `R|i|revert|<name>`.
    fn step(
        &mut self,
        i: usize,
        ixs: &[Instruction],
        signers: &[&Keypair],
        ret: fn(&[u8]) -> String,
    ) {
        let line = match self.env.send("parity", ixs, signers) {
            Ok(m) => {
                for e in engine_events(&m) {
                    if let EngineEvent::OrderPlaced { id, .. } = e {
                        self.ids.push(id);
                    }
                }
                format!("R|{i}|ok|{}", ret(&m.return_data.data))
            }
            Err(e) => {
                assert!(
                    !matches!(
                        e.err,
                        solana_transaction::TransactionError::InstructionError(
                            _,
                            solana_transaction::InstructionError::ProgramFailedToComplete
                        )
                    ),
                    "step {i}: {:?}\n{:?}",
                    e.err,
                    e.meta.logs
                );
                format!("R|{i}|revert|{}", err_name(&e))
            }
        };
        self.lines.push(line);
    }

    fn id_at(&self, k: u64) -> u32 {
        if self.ids.is_empty() {
            0
        } else {
            self.ids[(k as usize) % self.ids.len()]
        }
    }

    fn final_state(&mut self) {
        let e = self.env.engine(&self.k.market);
        let d = self.env.data(&self.k.traders.pubkey());
        let rows: Vec<eros_risk::TraderRow> = bytemuck::pod_collect_to_vec(&d[HEADER_BYTES..]);
        self.lines.push("S|START".into());
        for (k, row) in rows
            .iter()
            .take(e.acct.participant_count as usize)
            .enumerate()
        {
            let x = &row.acct;
            self.lines.push(format!(
                "S|Acct|{}|{}|{}|{}|{}|{}|{}",
                k + 1,
                x.value.lots.get(),
                x.value.cash_q.get(),
                x.order_epoch,
                x.position_version,
                x.deficit0.get(),
                x.deficit1.get()
            ));
        }
        let m = &e.acct;
        self.lines.push(format!(
            "S|Mkt|{}|{}|{}|{}|{}|{}|{}",
            m.reserve.lots.get(),
            m.reserve.cash_q.get(),
            m.allocation_q.get(),
            m.protocol_fee_q.get(),
            m.keeper_payable_q.get(),
            m.oi_all_lots.get(),
            m.market_order_epoch
        ));
        let v: CollateralVault = self.env.zc(&vault_pda());
        let w = |x: [u64; 4]| eros_math::U256::from_le_bytes(bytemuck::cast(x));
        self.lines.push(format!(
            "S|Vault|{}|{}|{}|{}|{}",
            e.custody.market_atoms.get(),
            e.custody.market_debit_q.get(),
            w(v.recognized_atoms),
            w(v.total_fee_escrow_q),
            e.custody.keeper_pool_q.get()
        ));
        let stage = native(&self.env, &self.k, |e| e.phase_and_stage().unwrap().1 as u8);
        self.lines.push(format!("S|Stage|{stage}"));
        let rd = self.env.data(&self.k.reserve.pubkey());
        let rv: Vec<eros_risk::state::ReserveVaultS> =
            bytemuck::pod_collect_to_vec(&rd[HEADER_BYTES..]);
        let rv = &rv[0];
        self.lines
            .push(format!("S|Reserve|{}", rv.total_shares.get()));
        let mut bd = self.env.data(&self.k.book.pubkey());
        let bp = eros_engine::views::book_parts(&mut bd).unwrap();
        let book = eros_book::Book::new(bp.hdr, bp.levels, bp.orders);
        for id in &self.ids {
            if let Some(o) = book.get_order(*id) {
                self.lines.push(format!(
                    "S|Order|{id}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    o.owner,
                    o.tick,
                    o.size,
                    o.flags,
                    o.reduce_version,
                    o.market_epoch,
                    o.account_epoch,
                    o.expiry_slot,
                    o.fee_cap()
                ));
            }
        }
        let funds = |owner: &Pk| {
            if self.env.data(&vault_account_pda(owner)).is_empty() {
                (eros_math::U256::ZERO, eros_math::U256::ZERO)
            } else {
                let f: VaultAccount = self.env.zc(&vault_account_pda(owner));
                (w(f.free_atoms), w(f.fee_escrow_q))
            }
        };
        let (free, fees) = funds(&self.env.treasury.pubkey());
        self.lines.push(format!(
            "S|Treasury|{}|{free}|{fees}",
            e.settle.treasury_claim_atoms.get()
        ));
        for (who, actor) in &self.actors {
            let owner = actor.kp.pubkey();
            let row = rows
                .iter()
                .find(|r| r.acct.owner == owner.to_bytes())
                .copied()
                .unwrap_or_default();
            let holder = rv
                .holders
                .iter()
                .find(|h| h.owner == owner.to_bytes())
                .copied()
                .unwrap_or_default();
            let (free, fees) = funds(&owner);
            self.lines.push(format!(
                "S|Owner|{who}|{}|{}|{}|{}|{free}|{fees}",
                row.settle.raw_claim_q.get(),
                row.settle.trader_atoms.get(),
                row.settle.claim_atoms.get() + holder.claim_atoms.get(),
                row.settle.trader_claimed
            ));
            self.lines.push(format!(
                "S|Holder|{who}|{}|{}|{}|{}|{}",
                holder.shares.get(),
                holder.noticed_shares.get(),
                holder.notice_at,
                holder.prepared_atoms.get(),
                holder.redeemed
            ));
            let kd = self.env.data(&keeper_pda(&self.k.market, &owner));
            let keeper_q = if kd.is_empty() {
                eros_math::U256::ZERO
            } else {
                let ledger: KeeperLedger = self.env.zc(&keeper_pda(&self.k.market, &owner));
                w(ledger.keeper_q)
            };
            self.lines.push(format!("S|Keeper|{who}|{keeper_q}"));
        }
    }
}

fn ret_unit(_: &[u8]) -> String {
    "0".into()
}
fn ret_bool(d: &[u8]) -> String {
    d.first().copied().unwrap_or(0).to_string()
}
fn ret_id(d: &[u8]) -> String {
    u32::from_le_bytes(d[..4].try_into().unwrap()).to_string()
}
/// A wide (U256, little-endian) or u64 amount: its low 16 bytes.
fn ret_amount(d: &[u8]) -> String {
    let mut b = [0u8; 16];
    let n = d.len().min(16);
    b[..n].copy_from_slice(&d[..n]);
    u128::from_le_bytes(b).to_string()
}
fn ret_batch(d: &[u8]) -> String {
    d.chunks_exact(4)
        .map(|x| u32::from_le_bytes(x.try_into().unwrap()).to_string())
        .collect::<Vec<_>>()
        .join(",")
}
fn place_args(s: &Value) -> eros_engine::PlaceArgs {
    eros_engine::PlaceArgs {
        kind: u(s, "kind") as u8,
        is_buy: u(s, "buy") == 1,
        reduce_only: u(s, "reduce") == 1,
        tick: u(s, "tick") as u16,
        size: u(s, "size"),
        max_fills: u(s, "max_fills") as u8,
        expiry_slot: u(s, "expiry"),
    }
}
fn ret_liq(d: &[u8]) -> String {
    let paired = u64::from_le_bytes(d[2..10].try_into().unwrap());
    let book = u64::from_le_bytes(d[10..18].try_into().unwrap());
    format!("{},{paired},{book}", d[0])
}
fn ret_progress(d: &[u8]) -> String {
    let cursor = u64::from_le_bytes(d[..8].try_into().unwrap());
    format!("{cursor},{}", d[16])
}
fn ret_capture(d: &[u8]) -> String {
    format!("{},{}", d[0], d[1])
}

/// Run one scenario on the program; returns the canonical lines.
pub fn run_scenario(sc: &Value) -> Vec<String> {
    run_scenario_with(sc, &mut |_, _| {})
}

/// Where a validator-mode run is between steps, for CP11's indexer hook.
pub enum Phase {
    /// Before a clock jump longer than the driver's ordinary wait (a warp discards older RPC history).
    BeforeWarp,
    /// After that warp.
    AfterWarp,
    /// After the last step.
    End,
}

/// `run_scenario`, calling `hook` around long warps and at the end (CP11). On LiteSVM the hook is never called
/// and the run is byte-for-byte the parity run.
pub fn run_scenario_with(sc: &Value, hook: &mut dyn FnMut(&mut Env, Phase)) -> Vec<String> {
    let mut env = Env::new();
    let t0 = if env.validator.is_some() {
        env.now()
    } else {
        // The EVM harness's clock: T0 at block 1.
        let mut c: anchor_lang::solana_program::clock::Clock = env.svm.get_sysvar();
        c.unix_timestamp = EVM_T0;
        c.slot = 1;
        env.svm.set_sysvar(&c);
        EVM_T0
    };
    env.init_global();
    let horizon = sc["listing"]["scheduled_t_secs"].as_i64().unwrap_or(86_400);
    // Real time advances while a validator-mode market is set up; preserve the minimum horizon with the bounded setup
    // allowance CP08's and CP09's validator fixtures use (900 s). LiteSVM's frozen clock needs none.
    let allowance = if env.validator.is_some() { 900 } else { 0 };
    let k = env.new_market_with(1, 1024, |l| {
        l.listed_at = t0 as u64;
        l.scheduled_t = (t0 + horizon + allowance) as u64;
        l.deployment_cap_x = le(5);
        l.funding_enabled = 0;
    });
    let mut r = Run {
        env,
        k,
        actors: BTreeMap::new(),
        ids: Vec::new(),
        lines: Vec::new(),
        t0,
        shift: None,
        prev_t: 0,
    };
    let mut seq = 0u64;
    let gov = r.env.governance.insecure_clone();
    let mon = r.env.monitor.insecure_clone();
    let res = r.env.resolution.insecure_clone();
    let signer = r.env.index_signer.insecure_clone();
    let (keeper, _) = r.actor(200);
    for (i, s) in sc["steps"].as_array().unwrap().iter().enumerate() {
        let op = s["op"].as_str().unwrap();
        let k = &r.k;
        match op {
            "warp" => {
                let mut target = r.t0 + s["t"].as_i64().unwrap();
                if r.env.validator.is_some() {
                    let t = s["t"].as_i64().unwrap();
                    let shift = *r.shift.get_or_insert((r.env.now() - target).max(0));
                    target += shift;
                    // Every scripted interval lasts at least its length from now: real execution time between
                    // warps may lengthen an interval, never shorten it (e.g. the INDEX window's coverage of the
                    // first sample by trade time, or the 7-day reserve notice).
                    target = target.max(r.env.now() + (t - r.prev_t));
                    r.prev_t = t;
                }
                let long = r.env.validator.is_some() && target - r.env.now() > 60;
                if long {
                    hook(&mut r.env, Phase::BeforeWarp);
                }
                r.set_clock(target, u(s, "slot"));
                if long {
                    hook(&mut r.env, Phase::AfterWarp);
                }
                r.lines.push(format!("R|{i}|ok|0"));
            }
            "feed" => {
                seq += 1;
                let now = r.env.now() as u64;
                let p = u128::from(u(s, "price")) * 1_000_000_000_000_000;
                let mut o = r.env.observation(k, seq, now, p);
                if u(s, "thin") == 1 {
                    o.bid_depth_lots = le(100);
                }
                let ixs = r.env.ix_observe(k, o, &signer);
                r.step(i, &ixs, &[], ret_unit);
            }
            "sample" => {
                let ix = r.env.ix_sample_perp(k);
                r.step(i, &[ix], &[], ret_bool);
            }
            "place" => {
                let (w, _) = r.actor(u(s, "who"));
                let p = place_args(s);
                let ix = r.env.ix_place(&w.pubkey(), &r.k, p);
                r.step(i, &[ix], &[&w], ret_id);
            }
            "batch" => {
                let (w, _) = r.actor(u(s, "who"));
                let cancels = s["cancels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|n| r.id_at(n.as_u64().unwrap()))
                    .collect();
                let places = s["places"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(place_args)
                    .collect();
                let ix = r
                    .env
                    .ix_trade(&w.pubkey(), &r.k, ixn::Batch { cancels, places });
                r.step(i, &[ix], &[&w], ret_batch);
            }
            "cancel" => {
                let (w, _) = r.actor(u(s, "who"));
                let id = r.id_at(u(s, "order"));
                let ix = r
                    .env
                    .ix_trade(&w.pubkey(), &r.k, ixn::Cancel { order_id: id });
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "cancel_all" => {
                let (w, _) = r.actor(u(s, "who"));
                let ix = r.env.ix_trade(&w.pubkey(), &r.k, ixn::CancelAll {});
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "deposit" => {
                let (w, t) = r.actor(u(s, "who"));
                r.mint(&t, u(s, "atoms"));
                let ix = r.env.ix_deposit(&w.pubkey(), &t, u(s, "atoms"));
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "allocate" => {
                let (w, _) = r.actor(u(s, "who"));
                let ix = if u(s, "reserve") == 1 {
                    r.env.ix_allocate_reserve(&w.pubkey(), &r.k, u(s, "atoms"))
                } else {
                    r.env.ix_allocate(&w.pubkey(), &r.k, u(s, "atoms"))
                };
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "withdraw" => {
                let (w, t) = r.actor(u(s, "who"));
                let ix = r.env.ix_withdraw(&w.pubkey(), &t, u(s, "atoms"));
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "release" => {
                let (w, _) = r.actor(u(s, "who"));
                let ix = r.env.ix_release(&w.pubkey(), &r.k, u(s, "atoms"));
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "begin_roll" => {
                let ix = r.env.ix_keep(k, ixn::BeginRollover {});
                r.step(i, &[ix], &[], ret_unit);
            }
            "roll_page" => {
                let ix = r.env.ix_keep(
                    k,
                    ixn::RollPage {
                        maximum: u(s, "max") as u8,
                    },
                );
                r.step(i, &[ix], &[], ret_bool);
            }
            "finish_roll" => {
                let ix = r.env.ix_keep(k, ixn::FinishRollover {});
                r.step(i, &[ix], &[], ret_unit);
            }
            "activate_pricing" => {
                let ix = r.env.ix_keep(k, ixn::ActivatePricing {});
                r.step(i, &[ix], &[], ret_unit);
            }
            "activate_market" => {
                let ix = r.env.ix_activate_market(&gov.pubkey(), k);
                r.step(i, &[ix], &[&gov], ret_unit);
            }
            "stage_profile" => {
                // Write the profile into the params buffer (SD-22), then stage it: one step.
                let mut profile = calibrated_5x();
                if u(s, "h0_secs") != 0 {
                    profile.h0_secs.set(u(s, "h0_secs").into());
                }
                let params = bytemuck::bytes_of(&profile).to_vec();
                let pp = pda(&[b"params", k.market.as_ref()]);
                for (n, chunk) in params.chunks(800).enumerate() {
                    let ix = ix(
                        eros_engine::accounts::WriteParams {
                            governance: gov.pubkey(),
                            market: k.market,
                            params: pp,
                            system_program: solana_sdk_ids::system_program::id(),
                        },
                        ixn::WriteParams {
                            offset: (n * 800) as u32,
                            bytes: chunk.to_vec(),
                        },
                    );
                    r.env.ok("write_params", &[ix], &[&gov]);
                }
                let ix = ix(
                    eros_engine::accounts::StageRiskParams {
                        governance: gov.pubkey(),
                        core: Env::core(k),
                        params: pp,
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::StageRiskParams {},
                );
                r.step(i, &[ix], &[&gov], ret_unit);
            }
            "liquidate" => {
                let ix = ix(
                    eros_engine::accounts::Liquidate {
                        keeper: keeper.pubkey(),
                        core: Env::core(k),
                        book: k.book.pubkey(),
                        keeper_ledger: keeper_pda(&k.market, &keeper.pubkey()),
                        system_program: solana_sdk_ids::system_program::id(),
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::Liquidate {
                        trader: u(s, "trader") as u32,
                        max_lots: u(s, "max_lots"),
                        max_examinations: u(s, "max_exam") as u16,
                        partner: u(s, "partner") as u32,
                    },
                );
                r.step(i, &[ix], &[&keeper], ret_liq);
            }
            "floor_sweep" => {
                let ix = r.env.ix_keep(
                    k,
                    ixn::FloorSweep {
                        max_accounts: u(s, "max"),
                    },
                );
                r.step(i, &[ix], &[], ret_bool);
            }
            "request_reduce_only" | "clear_reduce_only" | "raise_hazards" => {
                let mut ix = ix(
                    eros_engine::accounts::Monitor {
                        caller: mon.pubkey(),
                        core: Env::core(k),
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::RequestReduceOnly { reason: le(7) },
                );
                if op == "clear_reduce_only" {
                    ix.data =
                        anchor_lang::InstructionData::data(&ixn::ClearReduceOnly { reason: le(8) });
                }
                if op == "raise_hazards" {
                    ix.data = anchor_lang::InstructionData::data(&ixn::RaiseHazards {
                        h0: le(u128::from(u(s, "h0")) * 100_000_000_000),
                        h1: le(u128::from(u(s, "h1")) * 100_000_000_000),
                    });
                }
                r.step(i, &[ix], &[&mon], ret_unit);
            }
            "oracle_halt" => {
                let ix = r.env.ix_resolve(&res.pubkey(), k, ixn::Halt {});
                r.step(i, &[ix], &[&res], ret_unit);
            }
            "sched_halt" => {
                let ix = r.env.ix_keep(k, ixn::MaterializeScheduledHalt {});
                r.step(i, &[ix], &[], ret_unit);
            }
            "settle" => {
                let ix = r.env.ix_resolve(
                    &res.pubkey(),
                    k,
                    ixn::Settle {
                        outcome: u(s, "y") as u8,
                    },
                );
                r.step(i, &[ix], &[&res], ret_bool);
            }
            "settle_invalid" => {
                let ix = r.env.ix_resolve(&res.pubkey(), k, ixn::SettleInvalid {});
                r.step(i, &[ix], &[&res], ret_bool);
            }
            "capture_invalid" => {
                let ix = r.env.ix_keep(k, ixn::CaptureInvalidPrice {});
                r.step(i, &[ix], &[], ret_capture);
            }
            "snap" => {
                let ix = r.env.ix_keep(
                    k,
                    ixn::PrepareSnapshotChunk {
                        max_accounts: u(s, "max"),
                    },
                );
                r.step(i, &[ix], &[], ret_progress);
            }
            "pay" => {
                let ix = r.env.ix_prepare_payout(k, u(s, "max"));
                r.step(i, &[ix], &[], ret_progress);
            }
            "finish_prep" => {
                let ix = r.env.ix_keep(k, ixn::FinishPreparation {});
                r.step(i, &[ix], &[], ret_bool);
            }
            "claim" | "claim_trader" => {
                let (w, t) = r.actor(u(s, "who"));
                let mut ix = r.env.ix_claim(&w.pubkey(), &t, &r.k);
                if op == "claim_trader" {
                    ix.data = anchor_lang::InstructionData::data(&ixn::ClaimTrader {});
                }
                r.step(i, &[ix], &[], ret_amount);
            }
            "notice" => {
                let (w, _) = r.actor(u(s, "who"));
                let ix = r.env.ix_reserve(&w.pubkey(), &r.k, ixn::ReserveNotice {});
                r.step(i, &[ix], &[&w], ret_unit);
            }
            "redeem" => {
                let (w, _) = r.actor(u(s, "who"));
                let ix = r.env.ix_redeem(&w.pubkey(), &r.k);
                r.step(i, &[ix], &[], ret_amount);
            }
            "withdraw_treasury" => {
                let ix = r.env.ix_keep(k, ixn::WithdrawTreasury {});
                r.step(i, &[ix], &[], ret_amount);
            }
            "withdraw_keeper" => {
                let ix = ix(
                    eros_engine::accounts::WithdrawKeeper {
                        keeper: keeper.pubkey(),
                        core: Env::core(k),
                        global: global_pda(),
                        collateral_vault: vault_pda(),
                        keeper_vault: vault_account_pda(&keeper.pubkey()),
                        keeper_ledger: keeper_pda(&k.market, &keeper.pubkey()),
                        system_program: solana_sdk_ids::system_program::id(),
                        event_authority: event_authority(),
                        program: id(),
                    },
                    ixn::WithdrawKeeper {},
                );
                r.step(i, &[ix], &[&keeper], ret_amount);
            }
            other => panic!("unknown scenario op {other}"),
        }
    }
    r.final_state();
    if r.env.validator.is_some() {
        hook(&mut r.env, Phase::End);
    }
    r.lines
}

/// The value of one `S|Acct|<id>|…` field (1 = lots, 2 = cash, …) or `R|<step>|ok|<ret>`.
fn checkpoint(lines: &[String], e: &Value) -> (String, String) {
    if let Some(step) = e.get("step") {
        if let Some(err) = e.get("revert").and_then(Value::as_str) {
            let got = lines
                .iter()
                .find(|l| l.starts_with(&format!("R|{step}|")))
                .cloned()
                .unwrap_or_default();
            return (format!("R|{step}|revert|{err}"), got);
        }
        let want = e["ret"].as_str().unwrap().to_string();
        let got = lines
            .iter()
            .find(|l| l.starts_with(&format!("R|{step}|")))
            .cloned()
            .unwrap_or_default();
        return (format!("R|{step}|ok|{want}"), got);
    }
    let id = e["acct"].as_u64().unwrap();
    let line = lines
        .iter()
        .find(|l| l.starts_with(&format!("S|Acct|{id}|")))
        .cloned()
        .unwrap_or_default();
    let f: Vec<&str> = line.split('|').collect();
    let field = |n: usize| f.get(n).copied().unwrap_or("").to_string();
    let lots = e["lots"].as_str().unwrap();
    let cash = e["cash_q"].as_str().unwrap();
    (
        format!("{lots}|{cash}"),
        format!("{}|{}", field(3), field(4)),
    )
}

#[test]
fn every_scenario_runs_on_the_program_and_meets_its_checkpoints() {
    let dir = root().join("tests/scenarios");
    let out = root().join("target/parity");
    std::fs::create_dir_all(&out).unwrap();
    let mut names: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    assert!(!names.is_empty(), "no scenarios in {}", dir.display());
    let only = std::env::var("EROS_SCENARIO").ok();
    for p in names {
        let sc: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let name = sc["name"].as_str().unwrap().to_string();
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let lines = run_scenario(&sc);
        std::fs::write(
            out.join(format!("{name}.solana.txt")),
            lines.join("\n") + "\n",
        )
        .unwrap();
        for e in sc["expect"].as_array().into_iter().flatten() {
            let (want, got) = checkpoint(&lines, e);
            assert_eq!(got, want, "{name}: checkpoint {e}");
        }
        println!("{name}: {} lines, checkpoints met", lines.len());
    }
}

/// One CP11 indexer request to the validator driver (op "cp11"); returns the runner's public result.
fn cp11(env: &mut Env, request: Value) -> Value {
    env.validator
        .as_mut()
        .expect("CP11 needs the validator")
        .call(serde_json::json!({"op":"cp11", "request":request}))["result"]
        .clone()
}

/// CP11: the CP06 `halt_payout_chunks_claim_once` scenario on a private Agave validator with the indexer attached.
/// Before the scenario's 7-day warp (which discards older RPC history), the indexer is crashed mid-backfill,
/// restarted to completion, and a second indexer replays from the deploy slot into a fresh database; after the
/// warp it continues on a new scanner segment. Results are printed for solana/indexer/test/workflows.test.ts,
/// which checks them against a projection derived from the scenario script.
#[test]
#[ignore = "requires the private Agave validator (EROS_NATIVE_VALIDATOR=1) and the CP11 indexer packages"]
fn cp11_validator_scenario() {
    assert!(std::env::var_os("EROS_NATIVE_VALIDATOR").is_some());
    let path = root().join("tests/scenarios/halt_payout_chunks_claim_once.json");
    let sc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let dir = std::env::temp_dir().join(format!("eros-cp11-{}", std::process::id()));
    let (state, replay) = (dir.join("state"), dir.join("replay"));
    // CP10's journal refuses a directory others can read: the indexer state lives in private (0700) directories.
    for dir in [&state, &replay] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (state, replay) = (
        state.to_string_lossy().to_string(),
        replay.to_string_lossy().to_string(),
    );
    let chain = 1; // a private local cluster
    let mut segment = 0;
    let lines = run_scenario_with(&sc, &mut |env, phase| match phase {
        Phase::BeforeWarp => {
            let crash = cp11(
                env,
                serde_json::json!({"mode":"crash","stateDir":state,"chainId":chain,"segment":0,"after":3}),
            );
            let index = cp11(
                env,
                serde_json::json!({"mode":"index","stateDir":state,"chainId":chain,"segment":0}),
            );
            let rerun = cp11(
                env,
                serde_json::json!({"mode":"replay","stateDir":state,"replayDir":replay,"chainId":chain}),
            );
            let q = cp11(
                env,
                serde_json::json!({"mode":"query","stateDir":state,"replayDir":replay,"chainId":chain}),
            );
            println!(
                "CP11_REPLAY:{}",
                serde_json::json!({"crash":crash,"index":index,"replay":rerun,"tables":q["tables"],"replayTables":q["replayTables"]})
            );
        }
        Phase::AfterWarp => segment += 1,
        Phase::End => {
            let index = cp11(
                env,
                serde_json::json!({"mode":"index","stateDir":state,"chainId":chain,"segment":segment}),
            );
            let q = cp11(
                env,
                serde_json::json!({"mode":"query","stateDir":state,"chainId":chain}),
            );
            println!(
                "CP11_FINAL:{}",
                serde_json::json!({"index":index,"segment":segment,"tables":q["tables"],"graphql":q["graphql"]})
            );
        }
    });
    println!("CP11_LINES:{}", serde_json::to_string(&lines).unwrap());
    std::fs::remove_dir_all(&dir).ok();
}
