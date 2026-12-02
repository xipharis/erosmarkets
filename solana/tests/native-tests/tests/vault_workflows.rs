//! CP08 vault workflows against real oracle-created records, the native SBF program and classic SPL.
mod support;

use anchor_lang::{AccountSerialize, AnchorDeserialize, Discriminator, Event};
use anchor_spl::token::spl_token::{self, state};
use eros_engine::state::MarketAccount;
use eros_math::U256;
use eros_native::{events, instruction as ixn, OutcomeVault};
use eros_oracle::MarketCore;
use litesvm::types::TransactionMetadata;
use proptest::{prelude::*, test_runner::RngSeed};
use solana_instruction::Instruction;
use solana_program_pack::Pack;
use solana_signer::Signer;
use support::oracle::{pda, world::World, Env, Pk};
use support::vault::{Holder, Vault, INITIAL_CASH};
use support::{init_native, load_native_and_dex};

const WAD: u64 = 1_000_000_000_000_000_000;

fn event(m: &TransactionMetadata, expected: impl Event) {
    let body = expected.data();
    assert!(
        m.inner_instructions.iter().flatten().any(|i| i
            .instruction
            .data
            .strip_prefix(anchor_lang::event::EVENT_IX_TAG_LE)
            == Some(body.as_slice())),
        "event missing in {:?}",
        m.logs
    );
}

fn balance(e: &Env, key: &Pk) -> u64 {
    state::Account::unpack(&e.data(key)).unwrap().amount
}

fn mint(e: &Env, key: &Pk) -> state::Mint {
    state::Mint::unpack(&e.data(key)).unwrap()
}

fn transfer(from: Pk, mint: Pk, to: Pk, owner: Pk, atoms: u64) -> Instruction {
    spl_token::instruction::transfer_checked(
        &spl_token::ID,
        &from,
        &mint,
        &to,
        &owner,
        &[],
        atoms,
        6,
    )
    .unwrap()
}

fn with_engine(e: &mut Env, key: Pk, change: impl FnOnce(&mut eros_risk::Market)) {
    let mut account = e.svm.get_account(&key).unwrap();
    let header = bytemuck::from_bytes_mut::<MarketAccount>(
        &mut account.data[MarketAccount::DISCRIMINATOR.len()..],
    );
    change(bytemuck::from_bytes_mut(&mut header.engine));
    e.svm.set_account(key, account).unwrap();
}

fn fixture() -> (World, Vault, MarketCore) {
    let mut w = World::new();
    load_native_and_dex(&mut w.env);
    init_native(&mut w.env);
    let (l, _) = w.listed_no_feed(41, [0; 32]);
    let v = Vault::new(l.id, w.env.usdc, l.market);
    let core = w.env.anchor(&v.core);
    (w, v, core)
}

fn substitute(mut ix: Instruction, field: usize, key: Pk) -> Instruction {
    ix.accounts[field].pubkey = key;
    ix
}

#[test]
fn vault_binding_and_token_substitutions() {
    let (mut w, v, core) = fixture();
    let e = &mut w.env;
    let gov = e.governance.insecure_clone();
    let stranger = e.guardian.insecure_clone();
    let none = solana_sdk_ids::system_program::id();
    let cap = U256::from(100u64);
    let max_cap = U256::new(10u128.pow(30));
    let create = v.create(e, core.rules_hash, core.tau, cap);
    let mut serialized = Vec::new();
    core.try_serialize(&mut serialized).unwrap();
    let prefix = eros_native::vault::CoreBinding::deserialize(&mut &serialized[8..]).unwrap();
    assert_eq!(
        (
            prefix.market_id,
            prefix.engine,
            prefix.engine_program,
            prefix.tau,
            prefix.rules_hash
        ),
        (
            core.market_id,
            core.engine,
            core.engine_program,
            core.tau,
            core.rules_hash
        )
    );
    let foreign = Vault::new([91; 32], e.usdc, Pk::new_unique());
    for (name, ix) in [
        (
            "zero id",
            Vault::new([0; 32], e.usdc, none).create(e, core.rules_hash, core.tau, cap),
        ),
        ("zero rules", v.create(e, [0; 32], core.tau, cap)),
        ("T now", v.create(e, core.rules_hash, e.now() as u64, cap)),
        (
            "zero cap",
            v.create(e, core.rules_hash, core.tau, U256::ZERO),
        ),
        (
            "above cap",
            v.create(e, core.rules_hash, core.tau, max_cap + 1),
        ),
        (
            "high cap limb",
            v.create(e, core.rules_hash, core.tau, U256::from_words(1, 1)),
        ),
    ] {
        e.fails(name, &[ix], &[&gov], "BadConfig");
    }
    e.fails(
        "stranger creates vault",
        &[substitute(create.clone(), 1, stranger.pubkey())],
        &[&stranger],
        "RiskUnauthorized",
    );
    let bad_mint = e.new_mint(5);
    e.fails(
        "five-decimal collateral",
        &[substitute(create.clone(), 4, bad_mint)],
        &[&gov],
        "BadConfig",
    );
    e.ok(
        "maximum configured cap",
        &[foreign.create(e, core.rules_hash, core.tau, max_cap)],
        &[&gov],
    );
    assert_eq!(
        U256::from_le_bytes(e.anchor::<OutcomeVault>(&foreign.vault).issuance_cap),
        max_cap
    );
    e.fails(
        "missing registry listing",
        &[foreign.bind()],
        &[],
        "NotListed",
    );

    let pre_fund = [v.vault, v.yes, v.no, v.escrow].map(|key| {
        anchor_lang::solana_program::system_instruction::transfer(
            &e.payer.pubkey(),
            &key,
            e.svm.minimum_balance_for_rent_exemption(0),
        )
    });
    e.ok("prefund public vault PDAs", &pre_fund, &[]);
    e.ok(
        "create_outcome_vault",
        std::slice::from_ref(&create),
        &[&gov],
    );
    e.fails(
        "second create",
        &[create],
        &[&gov],
        "InstructionError(1, Custom(0))",
    );
    for key in [v.yes, v.no] {
        let m = mint(e, &key);
        assert_eq!((m.decimals, m.supply), (6, 0));
        assert_eq!(Option::<Pk>::from(m.mint_authority), Some(v.vault));
        assert_eq!(Option::<Pk>::from(m.freeze_authority), None);
    }
    let escrow = state::Account::unpack(&e.data(&v.escrow)).unwrap();
    assert_eq!(
        (escrow.owner, escrow.mint, escrow.amount),
        (v.vault, e.usdc, 0)
    );
    let a = Holder::new(e, &v);
    let b = Holder::new(e, &v);
    assert_eq!(
        e.ok("unbound issuance", &[v.issuance(none)], &[])
            .return_data
            .data,
        [0]
    );
    e.fails(
        "unbound split",
        &[v.split(&a, &a, none, 1)],
        &[&a.key],
        "IssuanceClosed",
    );
    e.fails(
        "unbound merge",
        &[v.burn(&a, &b, ixn::Merge { atoms: 1 })],
        &[&a.key],
        "NotBound",
    );
    e.fails("unbound sync", &[v.sync(none)], &[], "NotBound");
    e.fails(
        "unresolved value",
        &[v.value(U256::ONE, U256::ONE)],
        &[],
        "NotResolved",
    );

    let saved_core = e.svm.get_account(&v.core).unwrap();
    let saved_market = e.svm.get_account(&v.market).unwrap();
    for field in 1..=8 {
        if field <= 2 {
            let mut changed: MarketCore = e.anchor(&v.core);
            if field == 1 {
                changed.tau += 1;
            } else {
                changed.rules_hash = [0; 32];
            }
            let mut acc = saved_core.clone();
            changed.try_serialize(&mut acc.data.as_mut_slice()).unwrap();
            e.svm.set_account(v.core, acc).unwrap();
        } else {
            with_engine(e, v.market, |m| match field {
                3 => m.cfg.listing.market_id = [0; 32],
                4 => m.cfg.listing.token = [0; 32],
                5 => m.cfg.listing.registry = [0; 32],
                6 => m.cfg.listing.scheduled_t += 1,
                7 => m.cfg.listing.rules_hash = [0; 32],
                8 => m.cfg.listing.resolution_authority = [0; 32],
                _ => unreachable!(),
            });
        }
        let logs = e.fails("binding field", &[v.bind()], &[], "BindingMismatch");
        assert_eq!(
            support::oracle::world::logged(&logs, "BindingMismatch"),
            Some(field)
        );
        assert_eq!(e.anchor::<OutcomeVault>(&v.vault).engine, Pk::default());
        e.svm.set_account(v.core, saved_core.clone()).unwrap();
        e.svm.set_account(v.market, saved_market.clone()).unwrap();
    }
    for (key, original) in [(v.core, &saved_core), (v.market, &saved_market)] {
        for change in 0..3 {
            let mut invalid = original.clone();
            match change {
                0 => invalid.owner = stranger.pubkey(),
                1 => invalid.data[0] ^= 1,
                _ => invalid.data.truncate(12),
            }
            e.svm.set_account(key, invalid).unwrap();
            e.fails("binding malformed account", &[v.bind()], &[], "BadAccount");
            e.svm.set_account(key, original.clone()).unwrap();
        }
    }
    let mut staged = saved_market.clone();
    bytemuck::from_bytes_mut::<MarketAccount>(&mut staged.data[8..]).status =
        eros_engine::state::STATUS_CREATED;
    e.svm.set_account(v.market, staged).unwrap();
    e.fails(
        "CREATED engine is not permanent",
        &[v.bind()],
        &[],
        "BadAccount",
    );
    e.svm.set_account(v.market, saved_market.clone()).unwrap();
    for (field, foreign_key, error) in [
        (2, foreign.core, "ConstraintSeeds"),
        (3, foreign.market, "BadAccount"),
    ] {
        e.fails(
            "foreign binding account",
            &[substitute(v.bind(), field, foreign_key)],
            &[],
            error,
        );
    }
    let meta = e.ok("bind_market", &[v.bind()], &[]);
    assert_eq!(meta.return_data.data, v.market.to_bytes());
    event(
        &meta,
        events::Bound {
            engine: v.market,
            resolution_authority: pda(&[eros_oracle::RESOLUTION_SIGNER_SEED]),
            listing_hash: bytemuck::from_bytes::<MarketAccount>(&saved_market.data[8..])
                .listing_hash,
        },
    );
    e.fails("second bind", &[v.bind()], &[], "AlreadyBound");
    e.fails(
        "sync before finality",
        &[v.sync(v.market)],
        &[],
        "FinalityNotAccepted",
    );
    e.fails(
        "zero split",
        &[v.split(&a, &b, v.market, 0)],
        &[&a.key],
        "ZeroAmount",
    );
    e.fails(
        "zero merge",
        &[v.burn(&b, &a, ixn::Merge { atoms: 0 })],
        &[&b.key],
        "ZeroAmount",
    );
    e.fails(
        "redeem unresolved",
        &[v.burn(
            &b,
            &a,
            ixn::Redeem {
                yes_atoms: 1,
                no_atoms: 0,
            },
        )],
        &[&b.key],
        "NotResolved",
    );

    let split = v.split(&a, &b, v.market, 100);
    // Account substitutions live in the lifecycle's exhaustive instruction table.
    e.fails(
        "different YES/NO receivers",
        &[substitute(split.clone(), 7, a.claims[0])],
        &[&a.key],
        "ConstraintTokenOwner",
    );
    for key in [v.collateral, v.yes, v.no] {
        let original = e.svm.get_account(&key).unwrap();
        let mut changed = original.clone();
        let mut wrong = mint(e, &key);
        wrong.decimals = 5;
        state::Mint::pack(wrong, &mut changed.data).unwrap();
        e.svm.set_account(key, changed).unwrap();
        e.fails(
            "mint decimals",
            std::slice::from_ref(&split),
            &[&a.key],
            "ConstraintMintDecimals",
        );
        e.svm.set_account(key, original).unwrap();
    }
    let unfunded = e.token_account(&v.collateral, &a.key.pubkey(), 0);
    e.fails(
        "unfunded split",
        &[substitute(split.clone(), 6, unfunded)],
        &[&a.key],
        "InstructionError(1, Custom(1))",
    );
    assert_eq!(
        (
            balance(e, &v.escrow),
            mint(e, &v.yes).supply,
            mint(e, &v.no).supply
        ),
        (0, 0, 0)
    );
    let meta = e.ok("split to a separate receiver", &[split], &[&a.key]);
    event(
        &meta,
        events::Split {
            payer: a.key.pubkey(),
            receiver: b.key.pubkey(),
            atoms: cap.to_le_bytes(),
        },
    );
    e.fails(
        "cap on outstanding",
        &[v.split(&a, &a, v.market, 1)],
        &[&a.key],
        "CapExceeded",
    );
    let merge = v.burn(&b, &a, ixn::Merge { atoms: 1 });
    let forbidden_mint = spl_token::instruction::mint_to(
        &spl_token::ID,
        &v.yes,
        &a.claims[0],
        &a.key.pubkey(),
        &[],
        1,
    )
    .unwrap();
    e.fails(
        "direct mint without vault authority",
        &[forbidden_mint],
        &[&a.key],
        "InstructionError(1, Custom(4))",
    );
    assert_eq!(balance(e, &v.escrow), 100);
    with_engine(e, v.market, |m| m.res.halted = 1);
    e.fails(
        "early halt",
        &[v.split(&a, &b, v.market, 1)],
        &[&a.key],
        "IssuanceClosed",
    );
    let meta = e.ok(
        "merge after early halt",
        std::slice::from_ref(&merge),
        &[&b.key],
    );
    event(
        &meta,
        events::Merged {
            owner: b.key.pubkey(),
            receiver: a.key.pubkey(),
            atoms: U256::ONE.to_le_bytes(),
        },
    );
    e.svm.set_account(v.market, saved_market).unwrap();
    e.set_time(core.tau as i64 - 1);
    assert_eq!(
        e.ok("open at T-1", &[v.issuance(v.market)], &[])
            .return_data
            .data,
        [1]
    );
    e.ok(
        "merge freed cap",
        &[v.split(&a, &b, v.market, 1)],
        &[&a.key],
    );
    e.set_time(core.tau as i64);
    e.fails(
        "closed at T",
        &[v.split(&a, &b, v.market, 1)],
        &[&a.key],
        "IssuanceClosed",
    );
    with_engine(e, v.market, |m| {
        m.res.halted = 1;
        m.res.final_outcome = 3;
    });
    e.ok(
        "merge before vault latch",
        std::slice::from_ref(&merge),
        &[&b.key],
    );
    e.fails(
        "INVALID awaits capture",
        &[v.sync(v.market)],
        &[],
        "InvalidPricePending",
    );
    with_engine(e, v.market, |m| {
        m.res.invalid_captured = 1;
        m.res.invalid_price_wad.set(U256::from(WAD + 1));
    });
    e.fails(
        "captured price exceeds WAD",
        &[v.sync(v.market)],
        &[],
        "BadSettlementPrice",
    );
    with_engine(e, v.market, |m| {
        m.res.final_outcome = 1;
        m.res.snapshot_id = [39; 32];
    });
    let meta = e.ok("NO resolution", &[v.sync(v.market)], &[]);
    assert_eq!(meta.return_data.data, [0; 32]);
    event(
        &meta,
        events::ResolutionSynced {
            outcome: 1,
            payout_yes_wad: [0; 32],
            snapshot_id: [39; 32],
            outstanding_sets: U256::from(99u64).to_le_bytes(),
        },
    );
    with_engine(e, v.market, |m| {
        m.res.final_outcome = 2;
        m.res.halted = 0;
    });
    assert_eq!(
        e.ok("sync idempotent", &[v.sync(v.market)], &[])
            .return_data
            .data,
        [0; 32]
    );
    e.fails(
        "foreign emitter on latched sync",
        &[substitute(v.sync(v.market), 3, eros_engine::ID)],
        &[],
        "BadAccount",
    );
    e.fails("merge after vault latch", &[merge], &[&b.key], "Resolved");
    e.set_time(core.tau as i64 - 1);
    assert_eq!(
        e.ok("latched issuance view", &[v.issuance(v.market)], &[])
            .return_data
            .data,
        [0]
    );
    e.fails(
        "latched issuance",
        &[v.split(&a, &b, v.market, 1)],
        &[&a.key],
        "IssuanceClosed",
    );
    e.fails(
        "zero redeem",
        &[v.burn(
            &b,
            &a,
            ixn::Redeem {
                yes_atoms: 0,
                no_atoms: 0,
            },
        )],
        &[&b.key],
        "ZeroAmount",
    );
    e.fails(
        "uint256 view overflow",
        &[v.value(U256::ZERO, U256::MAX)],
        &[],
        "ArithmeticOverflow",
    );
    let large = U256::new(1u128 << 100);
    assert_eq!(
        e.ok(
            "uint256 view above SPL width",
            &[v.value(U256::MAX, large)],
            &[]
        )
        .return_data
        .data,
        large.to_le_bytes()
    );
    let too_many_no = v.burn(
        &b,
        &a,
        ixn::Redeem {
            yes_atoms: 99,
            no_atoms: 100,
        },
    );
    e.fails(
        "second burn exceeds NO balance",
        &[too_many_no],
        &[&b.key],
        "InstructionError(1, Custom(1))",
    );
    assert_eq!(
        b.claims.map(|key| balance(e, &key)),
        [99, 99],
        "second burn rolls back the first"
    );
    for (y, n, paid) in [(99, 0, 0u64), (0, 99, 99)] {
        let i = v.burn(
            &b,
            &a,
            ixn::Redeem {
                yes_atoms: y,
                no_atoms: n,
            },
        );
        e.fails(
            "non-owner redeem",
            &[substitute(i.clone(), 0, a.key.pubkey())],
            &[&a.key],
            "ConstraintTokenOwner",
        );
        let meta = e.ok("burn YES/NO separately", &[i], &[&b.key]);
        assert_eq!(meta.return_data.data, paid.to_le_bytes());
        event(
            &meta,
            events::Redeemed {
                owner: b.key.pubkey(),
                receiver: a.key.pubkey(),
                yes_atoms: U256::from(y).to_le_bytes(),
                no_atoms: U256::from(n).to_le_bytes(),
                paid: U256::from(paid).to_le_bytes(),
            },
        );
    }
    assert_eq!(balance(e, &v.escrow), 0);
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 12, rng_seed: RngSeed::Fixed(803_034), failure_persistence: None, ..ProptestConfig::default()
    })]
    #[test]
    fn vault_solvency_under_churn(
        price_millis in 0u64..=1_000,
        steps in prop::collection::vec((0u8..5, 0usize..2, 0usize..2, 1u64..251), 24..61),
    ) {
        let (mut w, v, core) = fixture();
        let e = &mut w.env;
        let gov = e.governance.insecure_clone();
        let create = v.create(e, core.rules_hash, core.tau, U256::new(10u128.pow(30)));
        e.ok("create_outcome_vault", &[create], &[&gov]);
        e.ok("bind_market", &[v.bind()], &[]);
        let holders = [Holder::new(e, &v), Holder::new(e, &v)];
        let dex = support::dex::DexMarket::create(e, v.yes, v.collateral);
        let seats = holders.each_ref().map(|h| dex.open_orders(e, &h.key));
        let mints = [v.yes, v.no];
        let mut cash = [INITIAL_CASH; 2];
        let mut claims = [[0u64; 2]; 2];
        let (mut deposits, mut merges, mut donations, mut paid) = (0, 0, 0, 0);
        let (mut forfeited, mut redeemed) = ([0u64; 2], [0u64; 2]);
        let mut actions = vec![(0, 0, 0, 2000), (0, 1, 0, 1800), (5, 0, 0, 1000), (2, 0, 0, 23), (1, 1, 0, 3),
                               (3, 1, 1, 5), (4, 1, 0, 7)];
        actions.extend(steps);
        let latch = actions.len() / 2;
        // Force a fragmented, mixed redemption as well as the independently generated sequence.
        actions.insert(latch, (0, 0, 1, 3));
        for (step, (op, who, side, requested)) in actions.iter().copied().enumerate() {
            let other = 1 - who;
            let a = &holders[who];
            let b = &holders[other];
            if step == latch {
                // Boundary fixture for arbitrary captured prices. The full oracle/DEX settlement
                // journey exercises actual engine price capture separately.
                with_engine(e, v.market, |m| {
                    m.res.halted = 1;
                    m.res.final_outcome = 3;
                    m.res.invalid_captured = 1;
                    m.res.invalid_price_wad.set(U256::from(price_millis * (WAD / 1_000)));
                });
                let meta = e.ok("sync_resolution", &[v.sync(v.market)], &[]);
                prop_assert_eq!(meta.return_data.data, U256::from(price_millis * (WAD / 1_000)).to_le_bytes());
                // At every price EVM's one combined floor pays one atom for one complete set.
                prop_assert_eq!(e.ok("one set value", &[v.value(U256::ONE, U256::ONE)], &[]).return_data.data,
                    U256::ONE.to_le_bytes());
            }
            match (op, step >= latch) {
                (0, false) => {
                    e.ok("split", &[v.split(a, b, v.market, requested)], &[&a.key]);
                    cash[who] -= requested;
                    deposits += requested;
                    for amount in &mut claims[other] { *amount += requested; }
                }
                (1, false) => {
                    let amount = requested.min(claims[who][0]).min(claims[who][1]);
                    if amount != 0 {
                        e.ok("merge", &[v.burn(a, b, ixn::Merge { atoms: amount })], &[&a.key]);
                        for balance in &mut claims[who] { *balance -= amount; }
                        cash[other] += amount;
                        merges += amount;
                    }
                }
                (0 | 1, true) => {
                    let mut to_burn = [0; 2];
                    to_burn[side] = requested.min(claims[who][side]);
                    if op == 0 { to_burn[1-side] = requested.div_ceil(2).min(claims[who][1-side]); }
                    let [y, n] = to_burn;
                    if y != 0 || n != 0 {
                        // Hand arithmetic in per-mille units, one floor after combining both sides.
                        let expected = (y * price_millis + n * (1_000 - price_millis)) / 1_000;
                        let meta = e.ok("redeem", &[v.burn(a, b, ixn::Redeem { yes_atoms: y, no_atoms: n })], &[&a.key]);
                        prop_assert_eq!(meta.return_data.data, expected.to_le_bytes());
                        for (s, amount) in to_burn.into_iter().enumerate() {
                            claims[who][s] -= amount;
                            redeemed[s] += amount;
                        }
                        paid += expected;
                        cash[other] += expected;
                    }
                }
                (2, _) => {
                    let amount = requested.min(claims[who][side]);
                    if amount != 0 {
                        // Bilateral transfer of claims against collateral in one SPL transaction.
                        let cost = amount.div_ceil(2);
                        let ixs = [transfer(a.claims[side], mints[side], b.claims[side], a.key.pubkey(), amount),
                                   transfer(b.cash, v.collateral, a.cash, b.key.pubkey(), cost)];
                        e.ok("bilateral transfer", &ixs, &[&a.key, &b.key]);
                        claims[who][side] -= amount;
                        claims[other][side] += amount;
                        cash[who] += cost;
                        cash[other] -= cost;
                    }
                }
                (3, _) => {
                    let amount = requested.min(claims[who][side]);
                    if amount != 0 {
                        let i = spl_token::instruction::burn_checked(&spl_token::ID, &a.claims[side],
                            &mints[side], &a.key.pubkey(), &[], amount, 6).unwrap();
                        e.ok("holder forfeits tokens", &[i], &[&a.key]);
                        claims[who][side] -= amount;
                        forfeited[side] += amount;
                    }
                }
                (4, _) => {
                    e.ok("donation", &[transfer(a.cash, v.collateral, v.escrow, a.key.pubkey(), requested)], &[&a.key]);
                    cash[who] -= requested;
                    donations += requested;
                }
                (5, false) => {
                    // One actual OpenBook lot: 1,000 YES atoms for 500 collateral atoms.
                    dex.place(e, &a.key, seats[who], a.claims[0], false, 500, 1, 1, true);
                    dex.place(e, &b.key, seats[other], b.cash, true, 500, 1, 2, false);
                    dex.consume(e, &seats);
                    for (holder, seat) in holders.iter().zip(seats) {
                        dex.settle(e, &holder.key, seat, holder.claims[0], holder.cash);
                    }
                    claims[who][0] -= 1000;
                    claims[other][0] += 1000;
                    cash[who] += 500;
                    cash[other] -= 500;
                }
                _ => unreachable!(),
            }
            let vault: OutcomeVault = e.anchor(&v.vault);
            let sets = deposits - merges;
            prop_assert_eq!(U256::from_le_bytes(vault.outstanding_sets), U256::from(sets));
            prop_assert_eq!(U256::from_le_bytes(vault.total_redeemed_atoms), U256::from(paid));
            let custody = balance(e, &v.escrow);
            prop_assert_eq!(custody, sets - paid + donations);
            let supplies = mints.map(|k| mint(e, &k).supply);
            for i in 0..2 {
                prop_assert_eq!(balance(e, &holders[i].cash), cash[i]);
                prop_assert_eq!(holders[i].claims.map(|key| balance(e, &key)), claims[i]);
                prop_assert_eq!(supplies[i], sets - forfeited[i] - redeemed[i]);
                prop_assert_eq!(supplies[i], claims[0][i] + claims[1][i]);
            }
            if vault.resolved {
                let liability = (supplies[0] * price_millis + supplies[1] * (1_000 - price_millis)) / 1_000;
                prop_assert!(liability <= custody - donations);
                prop_assert!(paid + liability <= sets);
            } else {
                prop_assert_eq!(custody - donations, sets);
            }
        }
    }
}
