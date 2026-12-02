//! CP08: real OpenBook fills, signed source observations, oracle finality and both cash paths.
mod support;

use anchor_lang::AnchorDeserialize;
use anchor_spl::token::spl_token;
use eros_dex::{DexAccount, MarketView, NativeBinding, Publication, Snapshot};
use eros_math::U256;
use eros_native::{accounts, instruction as native_ixn, OutcomeVault};
use eros_oracle::{instruction as oracle_ixn, MarketCore, Resolution};
use solana_instruction::{AccountMeta, Instruction};
use solana_program_pack::Pack;
use solana_signer::Signer;
use support::oracle::{
    self, kp, pda,
    world::{engine_pda, pack_for, Live, World, BOND},
    Pk,
};
use support::{
    dex::DexMarket,
    native_ix, native_pda, perp,
    vault::{Holder, Vault},
};

fn balance(w: &World, key: Pk) -> u64 {
    spl_token::state::Account::unpack(&w.env.data(&key))
        .unwrap()
        .amount
}

/// The oracle's spot wire uses the outer oracle program as the optional-account sentinel.
fn spot_route(mut ix: Instruction, spot: bool) -> Instruction {
    if spot {
        for meta in &mut ix.accounts {
            if meta.pubkey == eros_engine::ID {
                meta.pubkey = eros_native::ID;
            }
            if [
                engine_pda(&[b"global"]),
                engine_pda(&[b"__event_authority"]),
            ]
            .contains(&meta.pubkey)
            {
                meta.pubkey = eros_oracle::ID;
            }
            if meta.pubkey == eros_oracle::ID {
                meta.is_writable = false;
            }
        }
    }
    ix
}

fn list_spot(w: &mut World, pack: &eros_oracle::ListingPack) -> Live {
    let gov = w.env.governance.insecure_clone();
    let set = oracle::ix(
        eros_oracle::accounts::Governed {
            governance: gov.pubkey(),
            config: oracle::config_pda(),
            event_authority: oracle::event_authority(),
            program: eros_oracle::ID,
        },
        oracle_ixn::SetFactory {
            factory: eros_native::ID,
        },
    );
    w.env.ok("select native factory", &[set], &[&gov]);
    let lister = w.env.lister.insecure_clone();
    let id = pack.listing.market_id;
    let hash = w.stage(&lister, pack);
    w.deposit(eros_oracle::LEDGER_ASSERTION, BOND);
    let anchor = native_pda(&[eros_native::ANCHOR_SEED, &id]);
    // Public PDA pre-funding must not prevent its real oracle CPI initialization.
    let prefund = w.env.svm.minimum_balance_for_rent_exemption(0);
    w.env.fund(anchor, prefund);
    let mut ix = w.create(&lister.pubkey(), id, [0; 32], hash);
    for meta in &mut ix.accounts {
        if meta.pubkey == eros_engine::ID {
            meta.pubkey = eros_native::ID;
        }
        if meta.pubkey == engine_pda(&[b"global"]) {
            meta.pubkey = native_pda(&[eros_native::CONFIG_SEED]);
        }
        if meta.pubkey == engine_pda(&[b"market", &id]) {
            meta.pubkey = anchor;
        }
    }
    ix.accounts.push(AccountMeta::new_readonly(
        native_pda(&[b"__event_authority"]),
        false,
    ));
    w.env.ok("oracle creates spot anchor", &[ix], &[&lister]);
    Live {
        id,
        market: anchor,
        book: eros_oracle::ID,
        traders: eros_oracle::ID,
        observations: eros_oracle::ID,
        reserve: eros_oracle::ID,
    }
}

fn register(w: &mut World, v: &Vault, yes: &DexMarket, no: &DexMarket) {
    let gov = w.env.governance.insecure_clone();
    let registry = native_pda(&[eros_native::DEX_MARKETS_SEED, &v.id]);
    let prefund = w.env.svm.minimum_balance_for_rent_exemption(0);
    w.env.fund(registry, prefund);
    let i = native_ix(
        accounts::RegisterDexMarkets {
            payer: w.env.payer.pubkey(),
            governance: gov.pubkey(),
            config: native_pda(&[eros_native::CONFIG_SEED]),
            vault: v.vault,
            markets: registry,
            yes_market: yes.market,
            no_market: no.market,
            system_program: solana_sdk_ids::system_program::id(),
        },
        native_ixn::RegisterDexMarkets {},
    );
    w.env.ok("register authentic DEX markets", &[i], &[&gov]);
    let stored: eros_native::NativeDexMarkets = w.env.anchor(&registry);
    assert_eq!(
        (stored.yes_market, stored.no_market),
        (yes.market, no.market)
    );
}

fn resolve(w: &mut World, live: &Live, core: &MarketCore, outcome: u8, spot: bool) {
    w.env.set_time(i64::try_from(core.tau).unwrap());
    if spot {
        let materialize = native_ix(
            accounts::MaterializeAnchor {
                anchor: live.market,
            },
            native_ixn::MaterializeScheduledHalt {},
        );
        let result = w.env.ok("permissionless spot halt", &[materialize], &[]);
        let halt =
            eros_engine::instructions::view::HaltView::try_from_slice(&result.return_data.data)
                .unwrap();
        assert_eq!(halt.economic_halt_at, core.tau);
        assert_eq!(halt.oi_halt_lots, [0; 32]);
    }
    let halt = spot_route(
        World::halt_step(live, 1, oracle_ixn::HaltScheduled {}),
        spot,
    );
    w.env.ok("oracle halt", &[halt], &[]);
    let r: Resolution = w
        .env
        .anchor(&pda(&[eros_oracle::RESOLUTION_SEED, &live.id]));
    assert_eq!(r.oi_halt_lots, if spot { 0 } else { 10 });
    let none = solana_sdk_ids::system_program::id();
    let treasury_token = pda(&[eros_oracle::TREASURY_SEED, eros_oracle::TREASURY_TOKEN_SEED]);
    if outcome == 1 {
        w.propose_l2_auto(live, 1);
        w.set_limits(3 * BOND);
        let i = w.assert_ix(live, none);
        w.env.ok("oracle asserts YES", &[i], &[]);
        let r: Resolution = w
            .env
            .anchor(&pda(&[eros_oracle::RESOLUTION_SEED, &live.id]));
        assert_eq!(r.bond, 2_000_000, "minimum oracle bond at this exposure");
        let assertion: eros_venue::Assertion = w.env.anchor(&oracle::world::venue_key(&[
            eros_venue::ASSERTION_SEED,
            &r.assertion_id,
        ]));
        w.env.set_time(i64::try_from(assertion.expires_at).unwrap());
        let i = spot_route(
            w.outcome_ix(live, none, treasury_token, oracle_ixn::FinalizeMarket {}),
            spot,
        );
        w.env.ok("oracle accepts YES", &[i], &[]);
    } else {
        w.env.set_time(i64::try_from(r.void_deadline).unwrap());
        let i = spot_route(
            w.outcome_ix(live, none, treasury_token, oracle_ixn::VoidMarket {}),
            spot,
        );
        w.env.ok("oracle accepts INVALID", &[i], &[]);
    }
    let r: Resolution = w
        .env
        .anchor(&pda(&[eros_oracle::RESOLUTION_SEED, &live.id]));
    assert_eq!((r.state, r.outcome), (10, outcome));
}

#[test]
fn native_lifecycle_yes_and_invalid() {
    let reference: serde_json::Value =
        serde_json::from_str(include_str!("../../fixtures/native-payouts.json")).unwrap();
    for outcome in [1u8, 3] {
        for spot_only in [false, true] {
            let mut w = World::new();
            support::load_native_and_dex(&mut w.env);
            support::substitution::install(&mut w.env);
            support::init_native(&mut w.env);
            let id = [outcome
                .checked_add(if spot_only { 40 } else { 20 })
                .unwrap(); 32];
            let t0 = u64::try_from(w.env.now()).unwrap();
            let mut pack = pack_for(&w, id, t0);
            if w.env.validator.is_some() {
                // RPC setup takes real time; retain the existing one-day minimum horizon.
                pack.listing.tau = pack.listing.tau.checked_add(900).unwrap();
                pack.listing.window_end = pack.listing.tau;
            }
            pack.listing.has_feed = false;
            pack.text.feed = Default::default();
            pack.engine.market_id = id;
            pack.engine.rules_hash = oracle::keccak(&[&pack.text.rules]);
            pack.engine.scheduled_t = pack.listing.tau;
            pack.engine.deployment_cap_x = U256::ONE.to_le_bytes();
            pack.engine.max_liq_lots_per_slot = 0;
            let signer = kp();
            pack.engine.index_signer = signer.pubkey();
            let source = if spot_only {
                native_pda(&[eros_native::ANCHOR_SEED, &id])
            } else {
                engine_pda(&[b"market", &id])
            };
            let vault = Vault::new(id, w.env.usdc, source);
            let gov = w.env.governance.insecure_clone();
            let create = vault.create(
                &w.env,
                pack.engine.rules_hash,
                pack.listing.tau,
                U256::new(1_000_000_000),
            );
            w.env.ok("create native custody", &[create], &[&gov]);
            let yes = DexMarket::create(&mut w.env, vault.yes, vault.collateral);
            let no = DexMarket::create(&mut w.env, vault.no, vault.collateral);
            register(&mut w, &vault, &yes, &no);
            let binding = NativeBinding {
                cluster_tag: oracle::CLUSTER_TAG,
                yes_market: yes.market,
                yes_mint: vault.yes,
                no_mint: vault.no,
                vault: vault.vault,
            };
            let market = MarketView::read(&w.env.data(&yes.market)).unwrap();
            pack.engine.index_rules_hash = binding.rules_hash(&market, &pack.engine);
            let live = if spot_only {
                list_spot(&mut w, &pack)
            } else {
                w.list_live(&pack)
            };
            let core: MarketCore = w.env.anchor(&vault.core);
            w.env.ok("bind native custody", &[vault.bind()], &[]);
            let maker = Holder::new(&mut w.env, &vault);
            let taker = Holder::new(&mut w.env, &vault);
            let auth = w.env.mint_auth.insecure_clone();
            let topup = spl_token::instruction::mint_to(
                &spl_token::ID,
                &vault.collateral,
                &maker.cash,
                &auth.pubkey(),
                &[],
                3_000_000,
            )
            .unwrap();
            w.env.ok("fund maker USDC", &[topup], &[&auth]);
            w.env.ok(
                "maker splits two claims",
                &[vault.split(&maker, &maker, live.market, 2_000_000)],
                &[&maker.key],
            );
            let open = w.env.ok(
                "bound issuance remains open",
                &[vault.issuance(live.market)],
                &[],
            );
            assert_eq!(open.return_data.data, [1]);
            w.env.ok(
                "maker splits a spare set",
                &[vault.split(&maker, &maker, live.market, 1)],
                &[&maker.key],
            );
            w.env.ok(
                "maker merges a spare set",
                &[vault.burn(&maker, &maker, native_ixn::Merge { atoms: 1 })],
                &[&maker.key],
            );
            let mo = yes.open_orders(&mut w.env, &maker.key);
            let to = yes.open_orders(&mut w.env, &taker.key);
            yes.place(
                &mut w.env, &maker.key, mo, maker.cash, true, 490, 500, 1, true,
            );
            yes.place(
                &mut w.env,
                &maker.key,
                mo,
                maker.claims[0],
                false,
                510,
                1500,
                2,
                true,
            );
            let before = balance(&w, taker.cash);
            yes.place(
                &mut w.env, &taker.key, to, taker.cash, true, 510, 1000, 3, false,
            );
            yes.consume(&mut w.env, &[mo, to]);
            yes.settle(&mut w.env, &taker.key, to, taker.claims[0], taker.cash);
            assert_eq!(balance(&w, taker.claims[0]), 1_000_000);
            assert_eq!(before - balance(&w, taker.cash), 510_000);
            let one_no = spl_token::instruction::transfer_checked(
                &spl_token::ID,
                &maker.claims[1],
                &vault.no,
                &taker.claims[1],
                &maker.key.pubkey(),
                &[],
                1,
                6,
            )
            .unwrap();
            w.env
                .ok("odd atom for INVALID flooring", &[one_no], &[&maker.key]);

            if !spot_only {
                perp::seed_and_activate(&mut w.env, &live);
                for holder in [&maker, &taker] {
                    perp::deposit(&mut w.env, &holder.key, holder.cash, 100_000);
                    perp::allocate(&mut w.env, &live, &holder.key, 100_000);
                }
                let index_start = u64::try_from(w.env.now()).unwrap();
                for sequence in 1u64..=7 {
                    let at = index_start
                        .checked_add(sequence.checked_sub(1).unwrap().checked_mul(10).unwrap())
                        .unwrap();
                    w.env.set_time(i64::try_from(at).unwrap());
                    let raw = [yes.market, yes.bids, yes.asks]
                        .map(|key| w.env.svm.get_account(&key).unwrap());
                    let snapshot = Snapshot {
                        market: DexAccount {
                            key: yes.market,
                            owner: raw[0].owner,
                            data: &raw[0].data,
                        },
                        bids: DexAccount {
                            key: yes.bids,
                            owner: raw[1].owner,
                            data: &raw[1].data,
                        },
                        asks: DexAccount {
                            key: yes.asks,
                            owner: raw[2].owner,
                            data: &raw[2].data,
                        },
                        block_time: at,
                    };
                    let obs = snapshot
                        .prepare_observation(
                            &binding,
                            &pack.engine,
                            Publication {
                                sequence,
                                published_at_ms: u128::from(at) * 1000,
                                last_observed_at: (sequence > 1).then(|| at - 10),
                                minimum_headroom_ms: 1,
                            },
                        )
                        .unwrap()
                        .unwrap();
                    assert_eq!(
                        U256::from_le_bytes(obs.price_wad),
                        U256::new(500_000_000_000_000_000)
                    );
                    perp::observe(&mut w.env, &live, &signer, obs);
                }
                let read = perp::read(&live, eros_engine::instruction::ViewMarketRisk {});
                let m = w.env.ok("perp follows real DEX mid", &[read], &[]);
                let risk =
                    eros_engine::generated::MarketRiskView::try_from_slice(&m.return_data.data)
                        .unwrap();
                assert!(risk.index_available);
                assert_eq!(
                    U256::from_le_bytes(risk.index_wad),
                    U256::new(500_000_000_000_000_000)
                );
                perp::place(&mut w.env, &live, &maker.key, false, 2);
                perp::place(&mut w.env, &live, &taker.key, true, 1);
            }
            yes.cancel(&mut w.env, &maker.key, mo);
            yes.settle(&mut w.env, &maker.key, mo, maker.claims[0], maker.cash);
            resolve(&mut w, &live, &core, outcome, spot_only);
            if !spot_only && outcome == 3 {
                w.env.ok(
                    "capture INVALID fallback",
                    &[perp::keep(
                        &live,
                        eros_engine::instruction::CaptureInvalidPrice {},
                    )],
                    &[],
                );
            }
            w.env.ok(
                "native latches the same finality",
                &[vault.sync(live.market)],
                &[],
            );
            let v: OutcomeVault = w.env.anchor(&vault.vault);
            let payout = if outcome == 1 {
                1_000_000_000_000_000_000
            } else {
                500_000_000_000_000_000
            };
            assert_eq!(U256::from_le_bytes(v.payout_yes_wad), U256::new(payout));
            for (y, n, expected) in [
                (
                    1_000_000u64,
                    0u64,
                    if outcome == 1 { 1_000_000u64 } else { 500_000 },
                ),
                (0, 1_000_000, if outcome == 1 { 0 } else { 500_000 }),
            ] {
                let view = w.env.ok(
                    "native redeem quote",
                    &[vault.value(U256::from(y), U256::from(n))],
                    &[],
                );
                assert_eq!(
                    U256::from_le_bytes(view.return_data.data.try_into().unwrap()),
                    U256::from(expected)
                );
            }
            for (holder, expected) in [
                (&taker, if outcome == 1 { 1_000_000 } else { 500_000 }),
                (&maker, if outcome == 1 { 1_000_000 } else { 1_499_999 }),
            ] {
                let (y, n) = (balance(&w, holder.claims[0]), balance(&w, holder.claims[1]));
                let before = balance(&w, holder.cash);
                let i = vault.burn(
                    holder,
                    holder,
                    native_ixn::Redeem {
                        yes_atoms: y,
                        no_atoms: n,
                    },
                );
                w.env.ok("redeem actual DEX holdings", &[i], &[&holder.key]);
                assert_eq!(balance(&w, holder.cash) - before, expected);
            }
            assert_eq!(balance(&w, vault.escrow), u64::from(outcome == 3));
            if !spot_only {
                perp::prepare(&mut w.env, &live);
                for (index, holder) in [&taker, &maker].into_iter().enumerate() {
                    let before = balance(&w, holder.cash);
                    perp::claim(&mut w.env, &live, holder.key.pubkey(), holder.cash);
                    let name = if outcome == 1 { "YES" } else { "INVALID" };
                    assert_eq!(
                        balance(&w, holder.cash) - before,
                        reference["payouts"][name][index].as_u64().unwrap()
                    );
                }
            }
        }
    }
    support::substitution::finish();
}
