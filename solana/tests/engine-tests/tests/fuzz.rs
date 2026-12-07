//! CP06 program-level invariant fuzzing: random multi-actor action sequences run as real
//! transactions through the program on LiteSVM (a leveraged market, the calibrated 5x profile),
//! with the invariants checked after every transaction, successful or not:
//! - atoms: the tokens across every wallet and the vault never change; the vault's tokens are
//!   its recognized custody, which is every owner's free atoms plus the market's atoms;
//! - coverage: both outcome slacks R_y − (D̄_y + B) are ≥ 0 (risk_spec INV-04);
//! - positions: trader and reserve positions sum to zero (INV-01);
//! - the book: bitmap bit ⇔ non-empty level; a level's size is the sum of its orders; the
//!   doubly linked lists are consistent; the free list is disjoint from the queued orders.
//!
//! Seeds are fixed and printed; `EROS_FUZZ_STEPS` lengthens a run.
mod support;

use eros_engine::instruction as ixn;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::{BTreeMap, BTreeSet};
use support::leverage::*;
use support::*;

const SEEDS: [u64; 3] = [0x4552_4f53_0601, 0x4552_4f53_0602, 0x4552_4f53_0603];

/// xorshift64*: deterministic, dependency-free.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

struct World {
    lev: Lev,
    traders: Vec<(Keypair, Pk)>,
    /// Every token account that holds collateral outside the vault.
    tokens: Vec<Pk>,
    /// Every owner with a vault account.
    owners: Vec<Pk>,
    total: u64,
    /// Live order ids and their owners (pruned against the book after every transaction).
    ids: Vec<(usize, u32)>,
}

/// Checks every invariant; returns the queued (live) book slots.
fn check(env: &Env, w: &World, at: &str) -> BTreeSet<u32> {
    let k = &w.lev.k;
    // Atoms.
    let vault = env.token_balance(&vault_token_pda());
    let outside: u64 = w.tokens.iter().map(|t| env.token_balance(t)).sum();
    assert_eq!(outside + vault, w.total, "{at}: atoms conserved");
    assert_eq!(
        u128::from(vault),
        env.recognized_atoms(),
        "{at}: tokens = recognized"
    );
    let free: u128 = w.owners.iter().map(|o| env.free_atoms(o)).sum();
    let market = words(bytemuck::cast(env.engine(&k.market).custody.market_atoms));
    assert_eq!(
        env.recognized_atoms(),
        free + market,
        "{at}: recognized = free + market"
    );
    // Coverage and positions, from the engine on the same bytes.
    let (s0, s1, net) = native(env, k, |e| {
        let (s0, s1) = e.coverage_slacks().unwrap();
        let mut net = e.m.acct.reserve.lots.get();
        for i in 0..e.m.acct.participant_count as usize {
            net += e.rows[i].acct.value.lots.get();
        }
        (s0, s1, net)
    });
    assert!(
        s0 >= eros_math::I256::ZERO && s1 >= eros_math::I256::ZERO,
        "{at}: coverage {s0} {s1}"
    );
    assert_eq!(net, eros_math::I256::ZERO, "{at}: positions net to zero");
    // The book.
    let mut d = env.data(&k.book.pubkey());
    let p = eros_engine::views::book_parts(&mut d).unwrap();
    let mut queued = BTreeSet::new();
    for tick in 1..=999usize {
        for side in [eros_book::ASK, eros_book::BID] {
            let lv = p.levels[tick][side];
            let bit = p.hdr.bits[side][(tick - 1) / 64] >> ((tick - 1) % 64) & 1 == 1;
            assert_eq!(bit, lv.size() > 0, "{at}: bitmap at {tick}/{side}");
            let (mut s, mut prev, mut sum) = (lv.head, 0u32, 0u128);
            while s != 0 {
                let o = p.orders[s as usize];
                assert!(queued.insert(s), "{at}: slot {s} queued twice");
                assert_eq!(o.prev, prev, "{at}: prev link at slot {s}");
                assert_eq!(usize::from(o.tick), tick, "{at}: tick of slot {s}");
                assert_eq!(o.is_buy(), side == eros_book::BID, "{at}: side of slot {s}");
                sum += u128::from(o.size);
                prev = s;
                s = o.next;
            }
            assert_eq!(lv.tail, prev, "{at}: tail at {tick}/{side}");
            assert_eq!(sum, lv.size(), "{at}: level size at {tick}/{side}");
        }
    }
    let mut f = p.hdr.free_head;
    let mut seen = 0;
    while f != 0 {
        assert!(!queued.contains(&f), "{at}: free slot {f} is queued");
        f = p.orders[f as usize].next;
        seen += 1;
        assert!(seen <= p.orders.len(), "{at}: free list cycles");
    }
    queued
}

/// Per action kind: (succeeded, refused).
type Counts = BTreeMap<&'static str, (usize, usize)>;

fn run(seed: u64, steps: usize, counts: &mut Counts) {
    let mut env = Env::new();
    let mut rng = Rng(seed);
    let traders: Vec<(Keypair, Pk)> = (0..6).map(|_| env.fast_wallet(20_000)).collect();
    let tr: Vec<(&Keypair, Pk, u64)> = traders.iter().map(|(k, t)| (k, *t, 1_000)).collect();
    let lev = leveraged_market(&mut env, 100_000, &tr);
    // Every token account and vault owner: the traders', the reserve LP's and the maker's.
    let mut tokens: Vec<Pk> = traders.iter().map(|(_, t)| *t).collect();
    let mut owners: Vec<Pk> = traders.iter().map(|(k, _)| k.pubkey()).collect();
    for &(owner, tok) in &lev.wallets {
        tokens.push(tok);
        owners.push(owner);
    }
    let total = tokens.iter().map(|t| env.token_balance(t)).sum::<u64>()
        + env.token_balance(&vault_token_pda());
    let mut w = World {
        lev,
        traders,
        tokens,
        owners,
        total,
        ids: Vec::new(),
    };
    check(&env, &w, "start");
    let keeper = kp();
    env.svm.airdrop(&keeper.pubkey(), 100_000_000_000).unwrap();
    let mut price: u16 = 500;
    for n in 0..steps {
        // Cross a live epoch and later enter the backing floor, so the random keeper paths
        // execute after real lifecycle transitions as well as testing refusals before them.
        if n == steps / 2 || n == 3 * steps / 4 {
            let e = env.engine(&w.lev.k.market);
            let at = if n == steps / 2 {
                e.acct.epoch.end
            } else {
                e.acct.scheduled_t - 43_200
            };
            env.advance(&w.lev.k, at as i64);
            check(&env, &w, &format!("seed {seed:#x} step {n} (epoch/floor)"));
        }
        let r = rng.below(100);
        let who = rng.below(w.traders.len() as u64) as usize;
        let (kp_, tok) = (w.traders[who].0.insecure_clone(), w.traders[who].1);
        let k = &w.lev.k;
        let (name, ixs, signer): (&str, Vec<solana_instruction::Instruction>, Option<Keypair>) =
            if r < 40 {
                let buy = rng.below(2) == 1;
                let off = rng.below(41) as i64 - 20;
                let tick = (i64::from(price) + if buy { off } else { -off }).clamp(1, 999) as u16;
                let size = rng.pick(&[1u64, 50, 1_000, 20_000, 400_000, 2_000_000]);
                let mut p = place(rng.pick(&[0u8, 1, 1, 2]), buy, tick, size);
                p.reduce_only = rng.below(5) == 0;
                p.max_fills = 1 + rng.below(8) as u8;
                ("place", vec![env.ix_place(&kp_.pubkey(), k, p)], Some(kp_))
            } else if r < 48 {
                let places = (0..1 + rng.below(3))
                    .map(|_| {
                        let buy = rng.below(2) == 1;
                        let mut p = place(
                            rng.pick(&[1u8, 2]),
                            buy,
                            price,
                            rng.pick(&[50, 1_000, 400_000]),
                        );
                        p.max_fills = 1 + rng.below(2) as u8;
                        p
                    })
                    .collect();
                let cancels = w
                    .ids
                    .iter()
                    .filter(|(owner, _)| *owner == who)
                    .take(5)
                    .map(|(_, id)| *id)
                    .collect();
                let i = env.ix_trade(&kp_.pubkey(), k, ixn::Batch { cancels, places });
                ("batch", vec![i], Some(kp_))
            } else if r < 55 && !w.ids.is_empty() {
                let (owner, id) = w.ids[rng.below(w.ids.len() as u64) as usize];
                let o = w.traders[owner].0.insecure_clone();
                let i = env.ix_trade(&o.pubkey(), k, ixn::Cancel { order_id: id });
                ("cancel", vec![i], Some(o))
            } else if r < 60 {
                (
                    "cancel_all",
                    vec![env.ix_trade(&kp_.pubkey(), k, ixn::CancelAll {})],
                    Some(kp_),
                )
            } else if r < 66 {
                let atoms = rng.pick(&[1u64, 1_000_000, 50_000_000]);
                (
                    "release",
                    vec![env.ix_release(&kp_.pubkey(), k, atoms)],
                    Some(kp_),
                )
            } else if r < 72 {
                let atoms = rng.pick(&[1_000_000u64, 100_000_000]);
                let ixs = vec![
                    env.ix_deposit(&kp_.pubkey(), &tok, atoms),
                    env.ix_allocate(&kp_.pubkey(), k, atoms),
                ];
                ("deposit+allocate", ixs, Some(kp_))
            } else if r < 76 {
                let free = env.free_atoms(&kp_.pubkey()) as u64;
                let atoms = free.min(rng.pick(&[1u64, 5_000_000]));
                (
                    "withdraw",
                    vec![env.ix_withdraw(&kp_.pubkey(), &tok, atoms.max(1))],
                    Some(kp_),
                )
            } else if r < 86 {
                let trader = 1 + rng.below(w.traders.len() as u64 + 1) as u32; // the maker is id 1
                let partner = if rng.below(3) == 0 {
                    1 + rng.below(6) as u32
                } else {
                    0
                };
                let i = ix_liquidate(
                    k,
                    &keeper.pubkey(),
                    trader,
                    1 + rng.below(3) as u16,
                    partner,
                );
                ("liquidate", vec![i], Some(keeper.insecure_clone()))
            } else if r < 91 {
                let i = env.ix_keep(
                    k,
                    ixn::FloorSweep {
                        max_accounts: 1 + rng.below(32),
                    },
                );
                ("floor_sweep", vec![i], None)
            } else {
                // Time moves on: the index walks, the book is sampled, the maker requotes.
                if rng.below(2) == 0 {
                    price = (i64::from(price) + rng.below(7) as i64 - 3).clamp(150, 850) as u16;
                }
                let t = env.now() + 10;
                feed_sealed(&mut env, k, t, t, u128::from(price) * Q / 1000);
                if rng.below(8) == 0 {
                    let mm = w.lev.mm.insecure_clone();
                    quote(&mut env, k, &mm, &mut w.lev.live, price, 5_000_000);
                }
                check(&env, &w, &format!("seed {seed:#x} step {n} (time)"));
                continue;
            };
        let signers: Vec<&Keypair> = signer.iter().collect();
        let c = counts.entry(name).or_default();
        match env.send(name, &ixs, &signers) {
            Ok(m) => {
                c.0 += 1;
                for e in engine_events(&m) {
                    if let eros_engine::generated::EngineEvent::OrderPlaced { id, .. } = e {
                        w.ids.push((who, id));
                    }
                }
            }
            Err(_) => c.1 += 1,
        }
        let live = check(&env, &w, &format!("seed {seed:#x} step {n} ({name})"));
        let mut d = env.data(&w.lev.k.book.pubkey());
        let p = eros_engine::views::book_parts(&mut d).unwrap();
        w.ids.retain(|(_, id)| {
            let slot = id & eros_book::SLOT_MASK;
            live.contains(&slot) && u32::from(p.orders[slot as usize].gen) == id >> 24
        });
    }
}

#[test]
fn random_multi_actor_sequences_keep_every_invariant() {
    let steps = std::env::var("EROS_FUZZ_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(150);
    let mut counts = Counts::new();
    for seed in SEEDS {
        run(seed, steps, &mut counts);
    }
    for (name, (ok, failed)) in &counts {
        println!("{name}: {ok} succeeded, {failed} refused");
        assert!(*ok > 0, "{name} never succeeded across the seeds");
    }
    assert_eq!(counts.len(), 9, "every action kind ran: {counts:?}");
}
