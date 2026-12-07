//! SD-18 / owner decision D1: the batched event self-CPI is allowed instead of one `emit_cpi!`
//! per event only if
//! (a) every batch is in Anchor's event-CPI format: an instruction to this program whose data is
//!     the event-CPI tag, the `EngineEvents` discriminator and its Borsh body, with the
//!     `__event_authority` PDA as its only account, signing; and
//! (b) every event the engine records reaches a flushed batch, in order, including on a
//!     max-work instruction (the 8-fill taker and the leveraged batch at its SD-03e bounds).
//! (b) is checked against an independent replay: the same engine call is run natively from the
//! exact on-chain account bytes taken just before the transaction, with a host that records
//! every event, and the decoded batches must equal that record.
mod support;

use anchor_lang::Discriminator;
use eros_book::{BookHeader, Level, Order, LEVELS};
use eros_engine::state::*;
use eros_math::U256;
use eros_risk::state::{ObsStore, ReserveVaultS};
use eros_risk::{Engine, Event, Host, Market, TraderRow, R};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use support::*;

/// Records every event; no custody effect is expected from a trade.
struct Recorder {
    now: u64,
    slot: u64,
    events: Vec<Event>,
}

impl Host for Recorder {
    fn now(&self) -> u64 {
        self.now
    }
    fn slot(&self) -> u64 {
        self.slot
    }
    fn emit(&mut self, e: Event) {
        self.events.push(e);
    }
    fn hash(&self, parts: &[&[u8]]) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for p in parts {
            h.update((p.len() as u64).to_le_bytes());
            h.update(p);
        }
        h.finalize().into()
    }
    fn sha256(&self, parts: &[&[u8]]) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for p in parts {
            h.update(p);
        }
        h.finalize().into()
    }
    fn vault_credit_free(&mut self, _: &[u8; 32], _: U256) -> R<()> {
        unreachable!("a trade moves no free atoms")
    }
    fn vault_debit_free(&mut self, _: &[u8; 32], _: U256) -> R<()> {
        unreachable!("a trade moves no free atoms")
    }
    fn vault_fee_escrow_add(&mut self, _: &[u8; 32], _: U256) -> R<()> {
        unreachable!("no fee escrow in a trade")
    }
    fn vault_total_fee_escrow_add(&mut self, _: U256) -> R<()> {
        unreachable!("no fee escrow in a trade")
    }
    fn vault_pay_fees(&mut self, _: &[u8; 32]) -> R<U256> {
        unreachable!("no fee escrow in a trade")
    }
    fn vault_unrecognize(&mut self, _: U256) -> R<()> {
        unreachable!("no claim in a trade")
    }
    fn vault_send(&mut self, _: &[u8; 32], _: U256) -> R<()> {
        unreachable!("no claim in a trade")
    }
    fn keeper_q(&self, _: &[u8; 32]) -> U256 {
        unreachable!("no keeper in a trade")
    }
    fn set_keeper_q(&mut self, _: &[u8; 32], _: U256) {
        unreachable!("no keeper in a trade")
    }
}

/// Sends `ix` (signed by `taker`), checks (a) on its batches and (b) against `native` run on the
/// exact account bytes from just before; returns the recorded events.
fn replay(
    env: &mut Env,
    k: &MarketKeys,
    taker: &Keypair,
    ix: Instruction,
    name: &str,
    native: impl FnOnce(&mut eros_book::Book, &mut Engine<Recorder>, u32, u64),
) -> Vec<eros_engine::generated::EngineEvent> {
    // Snapshot every account the trade touches, and the clock, before it runs.
    let snap = |key: &Pk| env.data(key);
    let (md, td, od, rd, bd) = (
        snap(&k.market),
        snap(&k.traders.pubkey()),
        snap(&k.observations.pubkey()),
        snap(&k.reserve.pubkey()),
        snap(&k.book.pubkey()),
    );
    let clock: anchor_lang::solana_program::clock::Clock = env.svm.get_sysvar();
    let msg = Message::new(
        &[compute_budget(CU_LIMIT), ix.clone()],
        Some(&env.payer.pubkey()),
    );
    let meta = env.ok(name, &[ix], &[taker]);

    // (a) The batches are Anchor event CPIs.
    let mut batches = 0;
    for group in &meta.inner_instructions {
        for inner in group {
            let c = &inner.instruction;
            if msg.account_keys[usize::from(c.program_id_index)] != id() {
                continue;
            }
            batches += 1;
            assert_eq!(
                &c.data[..8],
                anchor_lang::event::EVENT_IX_TAG_LE,
                "event-CPI tag"
            );
            assert_eq!(
                &c.data[8..16],
                eros_engine::views::EngineEvents::DISCRIMINATOR
            );
            assert_eq!(c.accounts.len(), 1, "only the event authority");
            let auth = msg.account_keys[usize::from(c.accounts[0])];
            assert_eq!(auth, event_authority(), "the __event_authority PDA");
        }
    }
    assert!(
        batches >= 2,
        "{name}: a max-work trade spans several batches ({batches})"
    );

    // (b) The same call, natively, from the snapshot.
    let mut m: Vec<Market> =
        bytemuck::pod_collect_to_vec(&md[ENGINE_OFFSET..ENGINE_OFFSET + ENGINE_BYTES]);
    let mut rows: Vec<TraderRow> = bytemuck::pod_collect_to_vec(&td[HEADER_BYTES..]);
    let mut obs: Vec<ObsStore> = bytemuck::pod_collect_to_vec(&od[HEADER_BYTES..]);
    let mut rv: Vec<ReserveVaultS> = bytemuck::pod_collect_to_vec(&rd[HEADER_BYTES..]);
    let hdr_end = HEADER_BYTES + std::mem::size_of::<BookHeader>();
    let mut hdr: Vec<BookHeader> = bytemuck::pod_collect_to_vec(&bd[HEADER_BYTES..hdr_end]);
    let mut levels: Vec<[[Level; 2]; LEVELS]> =
        bytemuck::pod_collect_to_vec(&bd[hdr_end..BOOK_FIXED_BYTES]);
    let mut orders: Vec<Order> = bytemuck::pod_collect_to_vec(&bd[BOOK_FIXED_BYTES..]);
    let mut host = Recorder {
        now: clock.unix_timestamp as u64,
        slot: clock.slot,
        events: Vec::new(),
    };
    {
        let mut e = Engine::new(&mut m[0], &mut rows, &mut rv[0], &mut obs[0], &mut host);
        let mut book = eros_book::Book::new(&mut hdr[0], &mut levels[0], &mut orders);
        let id = e.trader_of(&taker.pubkey().to_bytes()).unwrap();
        let slot = e.slot();
        native(&mut book, &mut e, id, slot);
    }
    let recorded: Vec<_> = host
        .events
        .iter()
        .map(eros_engine::generated::convert)
        .collect();
    let emitted = engine_events(&meta);
    println!("{name}: {} events", recorded.len());
    assert_eq!(
        emitted.len(),
        recorded.len(),
        "{name}: every recorded event is emitted"
    );
    assert_eq!(emitted, recorded, "{name}: in the recorded order");
    recorded
}

fn fills(events: &[eros_engine::generated::EngineEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, eros_engine::generated::EngineEvent::Fill { .. }))
        .count()
}

#[test]
fn every_recorded_event_reaches_a_flushed_batch_in_order() {
    // The max-work trade: a taker that examines and fills maxFills = 8 makers.
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 256);
    let (lp, lp_t) = env.wallet(10_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);
    let mut ws = Vec::new();
    for _ in 0..9 {
        let (w, t) = env.fast_wallet(1_000);
        let ixs = [
            env.ix_deposit(&w.pubkey(), &t, 1_000 * USDC),
            env.ix_allocate(&w.pubkey(), &k, 1_000 * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[&w]);
        ws.push(w);
    }
    let t0 = env.now();
    env.feed(&k, t0, t0 + 60, Q / 2);
    for (n, w) in ws[1..9].iter().enumerate() {
        let i = env.ix_place(&w.pubkey(), &k, place(2, false, 501 + n as u16, 10));
        env.ok("place_order (rest)", &[i], &[w]);
    }
    let p = place(1, true, 540, 80);
    let ix = env.ix_place(&ws[0].pubkey(), &k, p);
    let recorded = replay(
        &mut env,
        &k,
        &ws[0],
        ix,
        "place_order (8 fills)",
        |b, e, id, slot| {
            b.place_order(id, &p.to_place().unwrap(), slot, e).unwrap();
        },
    );
    // Max work is `maxFills` (SD-03b) fills; each fill records several events.
    assert_eq!(
        fills(&recorded),
        usize::from(DEFAULT_MAX_FILLS),
        "a max-work trade"
    );

    // The leveraged batch at its bounds (SD-03e): five cancels, three places, six fills and
    // every halving.
    let mut env = Env::new();
    let (lev, a, cancels, places) = support::leverage::lev_batch(&mut env);
    let ix = env.ix_trade(
        &a.pubkey(),
        &lev.k,
        eros_engine::instruction::Batch {
            cancels: cancels.clone(),
            places: places.clone(),
        },
    );
    let recorded = replay(
        &mut env,
        &lev.k,
        &a,
        ix,
        "batch (leveraged max)",
        |b, e, id, slot| {
            let ps: Vec<_> = places.iter().map(|p| p.to_place().unwrap()).collect();
            let mut ids = vec![0u32; ps.len()];
            b.batch(id, &cancels, &ps, slot, &mut ids, e).unwrap();
        },
    );
    assert_eq!(
        fills(&recorded),
        eros_engine::instructions::trade::MAX_BATCH_FILLS as usize,
        "a max-work batch"
    );
}
