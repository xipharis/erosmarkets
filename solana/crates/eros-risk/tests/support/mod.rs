//! Test harness: owned storage plus a recording host. Each `run` opens one instruction; a failed
//! instruction is rolled back (storage restored, its events and effects dropped), as a failed
//! transaction would be. With `custody` on, the host also runs the ported CollateralVault ledger
//! and every effect must balance it.
#![allow(
    dead_code,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

use eros_math::pricing::PricingProfile;
use eros_math::{I256, U256};
use eros_risk::collateral::{self, UserFundsS, VaultS};
use eros_risk::host::Host;
use eros_risk::pod::{Addr, U256s};
use eros_risk::pricing::Observation;
use eros_risk::state::{EnvelopeS, ListingS, ParamsS};
use eros_risk::state::{ObsStore, ReserveVaultS};
use eros_risk::{Engine, Event, Market, RiskError, TraderRow, R};
use std::collections::BTreeMap;

pub const Q: u128 = 1_000_000_000_000_000_000;
/// The market's address in vault events.
pub const MARKET: Addr = [0xEE; 32];

pub fn u(v: u128) -> U256 {
    U256::from(v)
}
pub fn i(v: i128) -> I256 {
    I256::from(v)
}

pub fn addr(n: u64) -> Addr {
    let mut a = [0u8; 32];
    a[24..].copy_from_slice(&n.to_be_bytes());
    a
}

/// Custody effects the engine asked the vault for, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    CreditFree(Addr, U256),
    DebitFree(Addr, U256),
    FeeEscrow(Addr, U256),
    TotalFeeEscrow(U256),
    PayFees(Addr, U256),
    Send(Addr, U256),
}

/// The global half of the CollateralVault: recognized atoms, users' free balances and fee
/// escrows, and the tokens it holds. Created on first use; until then the host only records.
#[derive(Clone, Default)]
pub struct Custody {
    pub vault: VaultS,
    pub users: BTreeMap<Addr, UserFundsS>,
    /// Tokens held by the vault (the SPL token account on-chain).
    pub token_balance: U256,
    /// Tokens sent out by claims, per owner.
    pub sent: BTreeMap<Addr, U256>,
}

impl Custody {
    pub fn user(&mut self, a: &Addr) -> &mut UserFundsS {
        self.users.entry(*a).or_insert_with(|| UserFundsS {
            owner: *a,
            ..UserFundsS::default()
        })
    }
}

#[derive(Clone, Default)]
pub struct MockHost {
    pub now: u64,
    pub slot: u64,
    pub events: Vec<Event>,
    pub effects: Vec<Effect>,
    pub keeper_q: BTreeMap<Addr, U256>,
    pub custody: Option<Custody>,
}

impl MockHost {
    fn with<T: Default>(&mut self, f: impl FnOnce(&mut Custody, &mut Vec<Event>) -> R<T>) -> R<T> {
        match self.custody.as_mut() {
            Some(c) => f(c, &mut self.events),
            None => Ok(T::default()),
        }
    }
}

impl Host for MockHost {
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
    fn vault_credit_free(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.effects.push(Effect::CreditFree(*owner, atoms));
        self.with(|c, _| collateral::credit_free(c.user(owner), atoms))
    }
    fn vault_debit_free(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.effects.push(Effect::DebitFree(*owner, atoms));
        self.with(|c, _| collateral::debit_free(c.user(owner), atoms))
    }
    fn vault_fee_escrow_add(&mut self, owner: &Addr, q: U256) -> R<()> {
        self.effects.push(Effect::FeeEscrow(*owner, q));
        self.with(|c, _| collateral::fee_escrow_add(c.user(owner), q))
    }
    fn vault_total_fee_escrow_add(&mut self, q: U256) -> R<()> {
        self.effects.push(Effect::TotalFeeEscrow(q));
        self.with(|c, _| collateral::total_fee_escrow_add(&mut c.vault, q))
    }
    fn vault_pay_fees(&mut self, owner: &Addr) -> R<U256> {
        let atoms = self.with(|c, ev| {
            let mut v = c.vault;
            let mut usr = *c.user(owner);
            let atoms = collateral::pay_fees(&mut v, &mut usr, &mut |e| ev.push(e))?;
            c.vault = v;
            c.users.insert(*owner, usr);
            Ok(atoms)
        })?;
        self.effects.push(Effect::PayFees(*owner, atoms));
        Ok(atoms)
    }
    fn vault_unrecognize(&mut self, atoms: U256) -> R<()> {
        self.with(|c, _| collateral::unrecognize(&mut c.vault, atoms))
    }
    fn vault_send(&mut self, owner: &Addr, atoms: U256) -> R<()> {
        self.effects.push(Effect::Send(*owner, atoms));
        self.with(|c, _| {
            c.token_balance = c
                .token_balance
                .checked_sub(atoms)
                .ok_or(RiskError::TransferFailed)?;
            *c.sent.entry(*owner).or_default() += atoms;
            Ok(())
        })
    }
    fn keeper_q(&self, keeper: &Addr) -> U256 {
        self.keeper_q.get(keeper).copied().unwrap_or_default()
    }
    fn set_keeper_q(&mut self, keeper: &Addr, q: U256) {
        self.keeper_q.insert(*keeper, q);
    }
}

/// The book's storage (header, levels, slab) for one market.
#[derive(Clone)]
pub struct BookBuf {
    pub hdr: eros_book::BookHeader,
    pub levels: Box<[[eros_book::Level; 2]; eros_book::LEVELS]>,
    pub orders: Vec<eros_book::Order>,
}

impl BookBuf {
    pub fn new(capacity: usize) -> Self {
        Self {
            hdr: Default::default(),
            levels: vec![[eros_book::Level::default(); 2]; eros_book::LEVELS]
                .into_boxed_slice()
                .try_into()
                .unwrap(),
            orders: vec![eros_book::Order::default(); capacity],
        }
    }
}

#[derive(Clone)]
pub struct Sim {
    pub book: BookBuf,
    pub m: Box<Market>,
    pub rows: Vec<TraderRow>,
    pub rv: Box<ReserveVaultS>,
    pub obs: Box<ObsStore>,
    pub host: MockHost,
}

impl Sim {
    pub fn new(capacity: usize, now: u64) -> Self {
        Self {
            book: BookBuf::new(1024),
            m: Box::default(),
            rows: vec![TraderRow::default(); capacity],
            rv: Box::default(),
            obs: Box::default(),
            host: MockHost {
                now,
                slot: 1,
                ..Default::default()
            },
        }
    }

    /// One instruction; rolled back on error.
    pub fn run<T>(&mut self, f: impl FnOnce(&mut Engine<'_, MockHost>) -> R<T>) -> R<T> {
        let saved = self.clone();
        let mut e = Engine::new(
            &mut self.m,
            &mut self.rows,
            &mut self.rv,
            &mut self.obs,
            &mut self.host,
        );
        let out = f(&mut e);
        if out.is_err() {
            *self = saved;
        }
        out
    }

    /// One instruction that drives the book with the engine as its risk hooks.
    pub fn trade<T>(
        &mut self,
        f: impl FnOnce(&mut eros_book::Book<'_>, &mut Engine<'_, MockHost>) -> R<T>,
    ) -> R<T> {
        let saved = self.clone();
        let mut book = eros_book::Book::new(
            &mut self.book.hdr,
            &mut self.book.levels,
            &mut self.book.orders,
        );
        let mut e = Engine::new(
            &mut self.m,
            &mut self.rows,
            &mut self.rv,
            &mut self.obs,
            &mut self.host,
        );
        let out = f(&mut book, &mut e);
        if out.is_err() {
            *self = saved;
        }
        out
    }

    /// `placeOrder(p)` by `owner`.
    pub fn place(&mut self, owner: &Addr, p: eros_book::Place) -> R<u32> {
        self.trade(|b, e| {
            let id = e.trader_of(owner)?;
            let slot = e.slot();
            b.place_order(id, &p, slot, e)
                .map_err(eros_risk::error::from_book)
        })
    }

    /// `cancel(id)` by `owner`.
    pub fn cancel(&mut self, owner: &Addr, order: u32) -> R<()> {
        self.trade(|b, e| {
            let id = e.trader_of(owner)?;
            b.cancel(id, order, e).map_err(eros_risk::error::from_book)
        })
    }

    /// `cancelAll()` by `owner`.
    pub fn cancel_all(&mut self, owner: &Addr) -> R<()> {
        self.trade(|b, e| {
            let id = e.trader_of(owner)?;
            b.cancel_all(id, e).map_err(eros_risk::error::from_book)
        })
    }

    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.host.events)
    }

    pub fn custody(&mut self) -> &mut Custody {
        self.host.custody.get_or_insert_with(Custody::default)
    }

    /// Mint tokens to `owner` and deposit them into the vault (no events).
    pub fn deposit(&mut self, owner: &Addr, atoms: u128) {
        let c = self.custody();
        c.token_balance += u(atoms);
        let mut usr = *c.user(owner);
        let mut v = c.vault;
        collateral::deposit(&mut v, &mut usr, u(atoms), &mut |_| {}).unwrap();
        c.vault = v;
        c.users.insert(*owner, usr);
    }

    /// Deposit, then move the atoms into this market's allocation without the engine callback
    /// (for tests that drive the callback themselves).
    pub fn deposit_and_allocate(&mut self, owner: &Addr, atoms: u128) {
        self.deposit(owner, atoms);
        let c = self.host.custody.as_mut().unwrap();
        collateral::debit_free(c.user(owner), u(atoms)).unwrap();
        let m = &mut self.m.custody.market_atoms;
        m.set(m.get() + u(atoms));
    }

    /// The vault's custody identity in Q, across the global ledger, this market's allocation
    /// and its claim entitlements; and token balance >= recognized atoms (INV-03).
    pub fn custody_check(&mut self) {
        let q = u(Q);
        let n = self.m.acct.participant_count as usize;
        let mut claims: U256 = self.rows[..n]
            .iter()
            .map(|r| r.settle.claim_atoms.get())
            .sum();
        claims += self
            .rv
            .holders
            .iter()
            .map(|h| h.claim_atoms.get())
            .sum::<U256>();
        claims += self.m.settle.treasury_claim_atoms.get();
        let m = self.m.custody;
        let c = self.custody();
        let free: U256 = c.users.values().map(|x| x.free_atoms.get()).sum();
        let esc: U256 = c.users.values().map(|x| x.fee_escrow_q.get()).sum();
        assert_eq!(
            esc + m.keeper_pool_q.get(),
            c.vault.total_fee_escrow_q.get(),
            "fee escrow total"
        );
        assert_eq!(
            c.vault.recognized_atoms.get() * q,
            free * q + m.market_atoms.get() * q - m.market_debit_q.get()
                + c.vault.total_fee_escrow_q.get()
                + claims * q,
            "custody identity"
        );
        assert!(
            c.token_balance >= c.vault.recognized_atoms.get(),
            "INV-03 custody"
        );
    }
}

// ---------------------------------------------------------------------------- engine fixture

pub const GOV: u64 = 0x60;
pub const MONITOR: u64 = 0x30;
pub const ORACLE: u64 = 0x0A;
pub const SIGNER: u64 = 0x516;
pub const TREASURY: u64 = 0x777;
pub const LP: u64 = 0xCAFE;
pub const KEEPER: u64 = 0xBEEF;
pub const CENT: u128 = Q / 100;

/// `ListingFixture.make` (contracts/test/risk/B/B019.t.sol).
pub fn listing(listed_at: u64) -> ListingS {
    ListingS {
        market_id: [1; 32],
        token: addr(0x05DC),
        registry: addr(0x5E6),
        resolution_authority: addr(ORACLE),
        monitor: addr(MONITOR),
        governance: addr(GOV),
        source_hash: [4; 32],
        rules_hash: [5; 32],
        index_source_id: [2; 32],
        index_signer: addr(0x516),
        index_rules_hash: [3; 32],
        scheduled_t: listed_at + 10 * 86_400,
        listed_at,
        capture_grace_secs: 3600,
        void_secs: 30 * 86_400,
        min_order_lots: 1,
        max_order_lots: u64::from(u32::MAX),
        max_liq_lots_per_slot: 10_000_000,
        fallback_price_wad: U256s::of(u(Q / 2)),
        deployment_cap_x: U256s::of(u(5)),
        depth_n_lots: U256s::of(u(500)),
        max_spread_wad: U256s::of(u(Q / 20)),
        bootstrap_band_wad: U256s::of(u(Q / 20)),
        max_traders: 1024,
        fallback_listed: 1,
        template: 0,
        funding_enabled: 0,
        _pad: 0,
    }
}

pub fn envelope(sigma: u128, until: u64) -> EnvelopeS {
    let mut e = EnvelopeS {
        valid_from: 0,
        valid_until: until,
        h_len: 1,
        sigma_len: 1,
        ..EnvelopeS::default()
    };
    e.h_secs[0] = 1_000_000_000_000;
    e.sigma_wad[0] = U256s::of(u(sigma));
    e
}

pub fn profile(cap: u128, calibrated: bool) -> ParamsS {
    ParamsS {
        h0_secs: U256s::of(u(300)),
        absorption_claims_per_min: U256s::of(u(1000)),
        queue_secs: U256s::of(u(0)),
        hazard0_wad_per_day: U256s::of(u(Q / 10_000)),
        hazard1_wad_per_day: U256s::of(u(Q / 10_000)),
        epsilon_wad: U256s::of(u(Q / 100)),
        gamma_wad: U256s::of(u(3 * Q / 2)),
        s_wad: U256s::of(u(Q / 200)),
        lambda_wad_per_claim: U256s::of(u(Q / 1_000_000)),
        deployment_cap_x: U256s::of(u(cap)),
        realized: envelope(0, u64::MAX),
        template_env: envelope(0, u64::MAX),
        template: 0,
        calibrated: u8::from(calibrated),
        _pad: [0; 6],
    }
}

/// Trader `k` (1-based) address.
pub fn trader(k: u64) -> Addr {
    addr(0x1000 + k)
}

/// `BookRiskEngine` deployment state through activation: listing (cap `cap`), the 1x
/// uncalibrated initial profile, a reserve seed of `seed_usdc`, traders with `usdc` each, and
/// governance activation at `T0`.
pub fn boot(t0: u64, profile_: PricingProfile, cap: u128, seed_usdc: u128, usdc: &[u128]) -> Sim {
    boot_t(t0, profile_, cap, seed_usdc, usdc, t0 + 10 * 86_400)
}

/// `boot` with an explicit scheduled resolution time.
pub fn boot_t(
    t0: u64,
    profile_: PricingProfile,
    cap: u128,
    seed_usdc: u128,
    usdc: &[u128],
    scheduled_t: u64,
) -> Sim {
    let mut s = Sim::new(usdc.len() + 4, t0);
    s.m.price.profile = profile_ as u8;
    let mut l = listing(t0);
    l.deployment_cap_x = U256s::of(u(cap));
    l.scheduled_t = scheduled_t;
    s.run(|e| {
        e.init_storage(&addr(TREASURY), l.scheduled_t, false, false)?;
        e.m.cfg.premium_load_wad.set(u(Q));
        e.m.cfg.max_halvings = 64;
        e.m.cfg.market_key = MARKET;
        e.init_market(&l, &profile(1, false))
    })
    .unwrap();
    s.custody();
    if seed_usdc != 0 {
        s.deposit_and_allocate(&addr(LP), seed_usdc * 1_000_000);
        s.run(|e| e.on_reserve_allocate(&addr(LP), u(seed_usdc * 1_000_000)))
            .unwrap();
    }
    for (k, x) in usdc.iter().enumerate() {
        let who = trader(k as u64 + 1);
        s.deposit_and_allocate(&who, x * 1_000_000);
        s.run(|e| e.on_allocate(&who, u(x * 1_000_000)).map(|_| ()))
            .unwrap();
    }
    s.run(|e| e.activate_market(&addr(GOV))).unwrap();
    // `_initBook(8)`.
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s.take_events();
    s
}

/// A `Book.Place`.
pub fn order(kind: eros_book::OrderKind, buy: bool, tick: u16, size: u64) -> eros_book::Place {
    eros_book::Place {
        kind,
        is_buy: buy,
        reduce_only: false,
        tick,
        size,
        max_fills: 8,
        expiry_slot: 0,
    }
}

/// A depth-valid index observation at `t` with impact mid `price` (bid/ask ±0.01, depth 500).
pub fn index_obs(seq: u64, t: u64, price: u128) -> Observation {
    let l = listing(0);
    Observation {
        market_id: l.market_id,
        source_id: l.index_source_id,
        sequence: seq,
        observed_at: t,
        published_at: t,
        price_wad: u(price),
        impact_bid_wad: u(price - CENT),
        impact_ask_wad: u(price + CENT),
        bid_depth_lots: u(500),
        ask_depth_lots: u(500),
        source_rules_hash: l.index_rules_hash,
    }
}

impl Sim {
    /// Index at `index` and book captures around `perp` every 10 s over [from, to].
    pub fn feed(&mut self, from: u64, to: u64, index: u128, perp: u128) {
        let mut t = from;
        while t <= to {
            self.host.now = t;
            self.host.slot += 1;
            let seq = self.m.price.source_last_sequence + 1;
            let o = index_obs(seq, t, index);
            self.run(|e| e.submit_observation(&o, &addr(SIGNER), e.observation_digest(&o)))
                .unwrap();
            self.run(|e| e.record_perp(t, u(perp - CENT), u(perp + CENT), u(500), u(500)))
                .unwrap();
            t += 10;
        }
    }
}

impl Sim {
    /// Complete the rollover due now (begin, one page of 32, finish).
    pub fn roll(&mut self) {
        self.run(|e| e.begin_rollover()).unwrap();
        while !self.run(|e| e.roll_page(32)).unwrap() {}
        self.run(|e| e.finish_rollover()).unwrap();
    }

    /// NORMAL_PRICING with a calibrated 5x profile active from the next epoch (opened at END1).
    pub fn leverage_on(&mut self, t0: u64, end1: u64, price: u128) {
        self.feed(t0, t0 + 60, price, price);
        self.run(|e| e.activate_pricing_core()).unwrap();
        self.run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
            .unwrap();
        self.feed(t0 + 70, end1, price, price);
        self.roll();
        self.feed(end1 + 10, end1 + 70, price, price);
    }

    pub fn liquidate(
        &mut self,
        keeper: &Addr,
        trader: u32,
        max_lots: u64,
        max_exam: u16,
        partner: u32,
    ) -> R<eros_risk::liquidation::LiquidationResult> {
        self.trade(|b, e| e.liquidate(b, keeper, trader, max_lots, max_exam, partner))
    }
}
