//! A leveraged market on the SBF build, shared by the liquidation and compute-bound tests: the
//! eros-risk `profile(5, true)` fixture staged through the params buffer (SD-22), pricing
//! activated from sealed book captures, and a market maker quoting around the index.

use super::*;
use eros_engine::instruction as ixn;
use eros_engine::state::*;
use eros_risk::pod::U256s;
use eros_risk::state::{EnvelopeS, ParamsS};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_signer::Signer;

/// The eros-risk `profile(5, true)` fixture.
pub fn calibrated_5x() -> ParamsS {
    let w = |v: u128| U256s::of(eros_math::U256::from(v));
    let env = || {
        let mut e = EnvelopeS {
            valid_from: 0,
            valid_until: u64::MAX,
            h_len: 1,
            sigma_len: 1,
            ..EnvelopeS::default()
        };
        e.h_secs[0] = 1_000_000_000_000;
        e.sigma_wad[0] = w(0);
        e
    };
    ParamsS {
        h0_secs: w(300),
        absorption_claims_per_min: w(1000),
        queue_secs: w(0),
        hazard0_wad_per_day: w(Q / 10_000),
        hazard1_wad_per_day: w(Q / 10_000),
        epsilon_wad: w(Q / 100),
        gamma_wad: w(3 * Q / 2),
        s_wad: w(Q / 200),
        lambda_wad_per_claim: w(Q / 1_000_000),
        deployment_cap_x: w(5),
        realized: env(),
        template_env: env(),
        template: 0,
        calibrated: 1,
        _pad: [0; 6],
    }
}

/// Trader `mm` quotes one bid and one ask 10 ticks around `p` (the book the PERP series
/// samples), first cancelling every order it still has by id, so no stale order stays on the
/// book (`cancel_all` is an O(1) epoch bump that leaves them there until pruned).
pub fn quote(env: &mut Env, k: &MarketKeys, mm: &Keypair, live: &mut Vec<u32>, p: u16, size: u64) {
    cancel_each(env, k, mm, live);
    for (buy, tick) in [(true, p - 10), (false, p + 10)] {
        rest(env, k, mm, live, place(2, buy, tick, size));
    }
}

/// Rest `o` for `mm`, remembering its id when something rests.
pub fn rest(
    env: &mut Env,
    k: &MarketKeys,
    mm: &Keypair,
    live: &mut Vec<u32>,
    o: eros_engine::PlaceArgs,
) {
    let i = env.ix_place(&mm.pubkey(), k, o);
    let m = env.ok("place_order (quote)", &[i], &[mm]);
    let id = u32::from_le_bytes(returned(&m)[..4].try_into().unwrap());
    if id != 0 {
        live.push(id);
    }
}

pub fn cancel_each(env: &mut Env, k: &MarketKeys, mm: &Keypair, live: &mut Vec<u32>) {
    for id in live.drain(..) {
        let i = env.ix_trade(&mm.pubkey(), k, ixn::Cancel { order_id: id });
        // A quote that was filled or pruned is gone already.
        let _ = env.send("cancel", &[i], &[mm]);
    }
}

/// Index points every 10 s over [from, to], each book capture in the next slot (the eros-risk
/// sampler cadence: a capture is sealed by a newer index point in a later slot).
pub fn feed_sealed(env: &mut Env, k: &MarketKeys, from: i64, to: i64, price_wad: u128) {
    let signer = env.index_signer.insecure_clone();
    let mut t = from;
    while t <= to {
        env.set_time(t);
        let seq = env.engine(&k.market).price.source_last_sequence + 1;
        let o = env.observation(k, seq, t as u64, price_wad);
        let ixs = env.ix_observe(k, o, &signer);
        env.ok("submit_observation", &ixs, &[]);
        env.next_slot();
        let i = env.ix_sample_perp(k);
        env.ok("sample_perp", &[i], &[]);
        t += 10;
    }
}

/// A read-only host at the current clock and slot (views only: anything else is unreachable).
pub struct View(pub u64, pub u64);
impl eros_risk::Host for View {
    fn now(&self) -> u64 {
        self.0
    }
    fn slot(&self) -> u64 {
        self.1
    }
    fn emit(&mut self, _: eros_risk::Event) {}
    fn hash(&self, _: &[&[u8]]) -> [u8; 32] {
        unreachable!()
    }
    fn sha256(&self, _: &[&[u8]]) -> [u8; 32] {
        unreachable!()
    }
    fn vault_credit_free(&mut self, _: &[u8; 32], _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn vault_debit_free(&mut self, _: &[u8; 32], _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn vault_fee_escrow_add(&mut self, _: &[u8; 32], _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn vault_total_fee_escrow_add(&mut self, _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn vault_pay_fees(&mut self, _: &[u8; 32]) -> eros_risk::R<eros_math::U256> {
        unreachable!()
    }
    fn vault_unrecognize(&mut self, _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn vault_send(&mut self, _: &[u8; 32], _: eros_math::U256) -> eros_risk::R<()> {
        unreachable!()
    }
    fn keeper_q(&self, _: &[u8; 32]) -> eros_math::U256 {
        unreachable!()
    }
    fn set_keeper_q(&mut self, _: &[u8; 32], _: eros_math::U256) {
        unreachable!()
    }
}

/// Run `f` on the engine natively, over copies of the market's on-chain account bytes at the
/// current clock (nothing is written back): an independent replay of a program view.
pub fn native<T>(
    env: &Env,
    k: &MarketKeys,
    f: impl FnOnce(&mut eros_risk::Engine<'_, View>) -> T,
) -> T {
    let md = env.data(&k.market);
    let mut m: Vec<eros_risk::Market> =
        bytemuck::pod_collect_to_vec(&md[ENGINE_OFFSET..ENGINE_OFFSET + ENGINE_BYTES]);
    let mut rows: Vec<eros_risk::TraderRow> =
        bytemuck::pod_collect_to_vec(&env.data(&k.traders.pubkey())[HEADER_BYTES..]);
    let mut obs: Vec<eros_risk::state::ObsStore> =
        bytemuck::pod_collect_to_vec(&env.data(&k.observations.pubkey())[HEADER_BYTES..]);
    let mut rv: Vec<eros_risk::state::ReserveVaultS> =
        bytemuck::pod_collect_to_vec(&env.data(&k.reserve.pubkey())[HEADER_BYTES..]);
    let clock: anchor_lang::solana_program::clock::Clock = env.svm.get_sysvar();
    let mut h = View(clock.unix_timestamp as u64, clock.slot);
    let mut e = eros_risk::Engine::new(&mut m[0], &mut rows, &mut rv[0], &mut obs[0], &mut h);
    f(&mut e)
}

/// The pricing context the engine would see now, computed natively from the on-chain bytes.
pub fn context(env: &Env, k: &MarketKeys) -> eros_risk::context::RiskContext {
    native(env, k, |e| e.pricing_context().expect("pricing context"))
}

/// Trader row `id - 1` as the engine stores it.
pub fn trader_row(env: &Env, k: &MarketKeys, id: u32) -> eros_risk::TraderRow {
    let d = env.data(&k.traders.pubkey());
    let at = HEADER_BYTES + (id as usize - 1) * ROW_BYTES;
    bytemuck::pod_read_unaligned(&d[at..at + ROW_BYTES])
}

/// Write the calibrated 5x profile into the params buffer and stage it (governance).
pub fn stage_calibrated_5x(env: &mut Env, k: &MarketKeys) {
    stage_profile(env, k, &calibrated_5x());
}

pub fn stage_profile(env: &mut Env, k: &MarketKeys, profile: &ParamsS) {
    let gov = env.governance.insecure_clone();
    let params = bytemuck::bytes_of(profile).to_vec();
    let params_pda = pda(&[b"params", k.market.as_ref()]);
    for (n, chunk) in params.chunks(800).enumerate() {
        let i = ix(
            eros_engine::accounts::WriteParams {
                governance: gov.pubkey(),
                market: k.market,
                params: params_pda,
                system_program: solana_sdk_ids::system_program::id(),
            },
            ixn::WriteParams {
                offset: (n * 800) as u32,
                bytes: chunk.to_vec(),
            },
        );
        env.ok("write_params", &[i], &[&gov]);
    }
    let i = ix(
        eros_engine::accounts::StageRiskParams {
            governance: gov.pubkey(),
            core: Env::core(k),
            params: params_pda,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::StageRiskParams {},
    );
    env.ok("stage_risk_params", &[i], &[&gov]);
}

/// A leveraged market: the parts a test needs to keep driving it.
pub struct Lev {
    pub k: MarketKeys,
    /// The market maker and its live quote ids.
    pub mm: Keypair,
    pub live: Vec<u32>,
    /// (owner, token account) of the reserve LP and the market maker.
    pub wallets: Vec<(Pk, Pk)>,
}

/// Seed and activate a market with `traders` funded wallets (already allocated), then bring
/// leverage on: a minute of history, pricing activated, the calibrated 5x profile staged and
/// activated at the first epoch end, and the market maker quoting 0.490/0.510. The mark is live
/// when this returns. The reserve is `reserve_usdc` and the market maker holds 1,000,000 USDC.
pub fn leveraged_market(env: &mut Env, reserve_usdc: u64, traders: &[(&Keypair, Pk, u64)]) -> Lev {
    env.init_global();
    let k = env.new_market(1, 1024);
    let (lp, lp_t) = env.fast_wallet(reserve_usdc);
    let (mm, mm_t) = env.fast_wallet(1_000_000);
    let ixs = [
        env.ix_deposit(&lp.pubkey(), &lp_t, reserve_usdc * USDC),
        env.ix_allocate_reserve(&lp.pubkey(), &k, reserve_usdc * USDC),
    ];
    env.ok("deposit+allocate_reserve", &ixs, &[&lp]);
    let mut all: Vec<(&Keypair, Pk, u64)> = vec![(&mm, mm_t, 1_000_000)];
    all.extend_from_slice(traders);
    for (who, t, usdc) in all {
        let ixs = [
            env.ix_deposit(&who.pubkey(), &t, usdc * USDC),
            env.ix_allocate(&who.pubkey(), &k, usdc * USDC),
        ];
        env.ok("deposit+allocate", &ixs, &[who]);
    }
    let gov = env.governance.insecure_clone();
    let i = env.ix_activate_market(&gov.pubkey(), &k);
    env.ok("activate_market", &[i], &[&gov]);

    let mut live = Vec::new();
    let t0 = env.now();
    feed_sealed(env, &k, t0, t0, Q / 2);
    quote(env, &k, &mm, &mut live, 500, 5_000_000);
    let mut activated = None;
    let mut t = t0 + 10;
    while t <= t0 + 120 {
        feed_sealed(env, &k, t, t, Q / 2);
        let i = env.ix_keep(&k, ixn::ActivatePricing {});
        if env.send("activate_pricing", &[i], &[]).is_ok() {
            activated = Some(t);
            break;
        }
        t += 10;
    }
    let activated = activated.expect("pricing activates within two minutes of history");
    stage_calibrated_5x(env, &k);
    let end1 = env.engine(&k.market).acct.epoch.end as i64;
    feed_sealed(env, &k, activated + 10, end1 - 10, Q / 2);
    // The rollover opens a new market order epoch: take the quotes off while the epoch is live,
    // quote again after it.
    cancel_each(env, &k, &mm, &mut live);
    feed_sealed(env, &k, end1, end1, Q / 2);
    env.roll(&k);
    quote(env, &k, &mm, &mut live, 500, 5_000_000);
    feed_sealed(env, &k, end1 + 10, end1 + 70, Q / 2);
    assert!(context(env, &k).mark_ok, "the mark is live");
    let wallets = vec![(lp.pubkey(), lp_t), (mm.pubkey(), mm_t)];
    Lev {
        k,
        mm,
        live,
        wallets,
    }
}

/// The keeper's `liquidate` instruction.
pub fn ix_liquidate(
    k: &MarketKeys,
    keeper: &Pk,
    trader: u32,
    max_examinations: u16,
    partner: u32,
) -> Instruction {
    ix(
        eros_engine::accounts::Liquidate {
            keeper: *keeper,
            core: Env::core(k),
            book: k.book.pubkey(),
            keeper_ledger: keeper_pda(&k.market, keeper),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::Liquidate {
            trader,
            max_lots: u64::MAX / 2,
            max_examinations,
            partner,
        },
    )
}

/// Trader `a` (id `a_id`) opens a leveraged long against `b`'s ask at 0.500: it buys until its
/// NO endpoint is short of backing (cash < 0). Each request is sized to pass within the
/// halving cap (SD-03a). Then captures are sealed over the new book.
pub fn leveraged_long(env: &mut Env, lev: &Lev, a: &Keypair, b: &Keypair, a_id: u32) {
    let k = &lev.k;
    let i = env.ix_place(&b.pubkey(), k, place(2, false, 500, 20_000_000));
    env.ok("place_order (rest)", &[i], &[b]);
    let now = env.now();
    feed_sealed(env, k, now + 10, now + 80, Q / 2);
    assert!(
        context(env, k).mark_ok,
        "the mark is live when the long opens"
    );
    for _ in 0..4 {
        if trader_row(env, k, a_id).acct.value.cash_q.get() < eros_math::I256::ZERO {
            break;
        }
        let i = env.ix_place(&a.pubkey(), k, place(1, true, 500, 4_000_000));
        env.ok("place_order (take)", &[i], &[a]);
    }
    assert!(
        trader_row(env, k, a_id).acct.value.cash_q.get() < eros_math::I256::ZERO,
        "a leveraged long"
    );
}

/// Lower the index and the market maker's book together, 30 ticks every 130 s, until a
/// liquidation of `trader` by `keeper` with `partner` closes lots into the book; returns that
/// liquidation instruction, not yet sent (each step is simulated, nothing is committed).
pub fn until_liquidatable(
    env: &mut Env,
    lev: &mut Lev,
    keeper: &Keypair,
    trader: u32,
    partner: u32,
) -> Instruction {
    let mm = lev.mm.insecure_clone();
    let mut t = env.now() + 10;
    let mut p: u16 = 500;
    loop {
        p -= 30;
        assert!(p > 50, "no price made the long liquidatable");
        quote(env, &lev.k, &mm, &mut lev.live, p, 500);
        feed_sealed(env, &lev.k, t, t + 120, u128::from(p) * Q / 1000);
        t += 130;
        for n in 2..=5u16 {
            rest(
                env,
                &lev.k,
                &mm,
                &mut lev.live,
                place(2, true, p - 10 * n, 5_000_000),
            );
        }
        let i = ix_liquidate(
            &lev.k,
            &keeper.pubkey(),
            trader,
            MAX_LIQ_EXAMINATIONS,
            partner,
        );
        if let Ok(m) = env.sim(std::slice::from_ref(&i), &[keeper]) {
            let r = returned(&m);
            if u64::from_le_bytes(r[10..18].try_into().unwrap()) > 0 {
                return i;
            }
        }
    }
}

/// A leveraged market (reserve 100M USDC, so IM binds before the deficit cap) with taker `a`
/// (1,000 USDC, id 2) and `makers` (1B USDC each, ids 3..).
pub fn lev_market(env: &mut Env, makers: usize) -> (Lev, Keypair, Vec<Keypair>) {
    let (a, a_t) = env.fast_wallet(1_000);
    let ms: Vec<(Keypair, Pk)> = (0..makers)
        .map(|_| env.fast_wallet(1_000_000_000))
        .collect();
    let mut tr: Vec<(&Keypair, Pk, u64)> = vec![(&a, a_t, 1_000)];
    for (w, t) in &ms {
        tr.push((w, *t, 1_000_000_000));
    }
    let lev = leveraged_market(env, 100_000_000, &tr);
    (lev, a, ms.into_iter().map(|(w, _)| w).collect())
}

/// SD-03e: a leveraged batch at its place and fill bounds: every place crosses
/// `MAX_BATCH_FILLS / MAX_BATCH_PLACES` makers of its own, and the first spends the instruction's
/// whole halving budget; the others fit as sent. Returns the taker and the batch to send.
pub fn lev_batch(env: &mut Env) -> (Lev, Keypair, Vec<u32>, Vec<eros_engine::PlaceArgs>) {
    use eros_engine::instructions::trade::{MAX_BATCH_FILLS, MAX_BATCH_PLACES};
    let n = MAX_BATCH_PLACES;
    let per = MAX_BATCH_FILLS as usize / n;
    let (lev, a, ms) = lev_market(env, n * per);
    let mut cancels = Vec::new();
    for tick in 400..400 + (usize::from(DEFAULT_MAX_FILLS) - n) as u16 {
        let i = env.ix_place(&a.pubkey(), &lev.k, place(2, true, tick, 1));
        let m = env.ok("place_order (rest)", &[i], &[&a]);
        cancels.push(u32::from_le_bytes(returned(&m)[..4].try_into().unwrap()));
    }
    for (i, w) in ms.iter().enumerate() {
        let ix = env.ix_place(
            &w.pubkey(),
            &lev.k,
            place(2, false, 501 + i as u16, 200_000),
        );
        env.ok("place_order (rest)", &[ix], &[w]);
    }
    let now = env.now();
    feed_sealed(env, &lev.k, now + 10, now + 80, Q / 2);
    let places = (0..n)
        .map(|i| {
            let size = if i == 0 {
                4_100_000u64 << MAX_HALVINGS
            } else {
                200_000 * per as u64
            };
            // Place i reaches the makers at 501 + per * i .. 501 + per * (i + 1) - 1.
            let mut p = place(1, true, 501 + (per * (i + 1) - 1) as u16, size);
            p.max_fills = per as u8;
            p
        })
        .collect();
    (lev, a, cancels, places)
}
