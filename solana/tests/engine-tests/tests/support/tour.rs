//! The tour: every program instruction in a state where it is valid (or, for state-gated ones,
//! as far as the state allows), across two markets. Used by the substitution table (with
//! attacks on) and by the CU snapshot.
#![allow(dead_code, clippy::arithmetic_side_effects)]

use super::*;
use anchor_lang::InstructionData as D;
use eros_engine::instruction as ixn;
use solana_instruction::Instruction;
use solana_signer::Signer;

const DAY: i64 = 86_400;

fn pair(atk: &mut Attack, a: Pk, b: Pk) {
    atk.other.insert(a, b);
    atk.other.insert(b, a);
}

pub fn tour(env: &mut Env) {
    env.init_global();
    let abandoned = Env::new_market_keys(3);
    let listing = env.listing(abandoned.id);
    let registry = env.registry.insecure_clone();
    let i = env.ix_create_market(
        &registry.pubkey(),
        &abandoned.market,
        listing.clone(),
        listing_hash(&listing),
        64,
    );
    env.ok("create_market", &[i], &[&registry]);
    let i = ix(
        eros_engine::accounts::CloseCreatedMarket {
            authority: registry.pubkey(),
            global: global_pda(),
            market: abandoned.market,
            rent_receiver: env.payer.pubkey(),
        },
        ixn::CloseCreatedMarket {},
    );
    env.ok("close_created_market", &[i], &[&registry]);
    let t0 = env.now();
    let t = t0 + DAY;
    let short = |l: &mut eros_engine::ListingArgs| {
        l.scheduled_t = (t0 + DAY) as u64;
        l.deployment_cap_x = le(1);
        l.max_liq_lots_per_slot = 0;
    };
    let k = env.new_market_with(1, 128, short);
    let d = env.new_market_with(2, 128, short);
    let (lp, lp_t) = env.wallet(20_000);
    let (a, a_t) = env.wallet(2_000);
    let (b, b_t) = env.wallet(2_000);
    let mint = env.mint;
    let _ = mint;
    let foreign_mint = env.new_mint(DECIMALS);
    let foreign = env.token_account(&foreign_mint, &a.pubkey(), USDC);
    {
        let mut none = Attack::default();
        let atk = env.attack.as_mut().unwrap_or(&mut none);
        atk.foreign_token = foreign;
        pair(atk, k.market, d.market);
        pair(atk, k.book.pubkey(), d.book.pubkey());
        pair(atk, k.traders.pubkey(), d.traders.pubkey());
        pair(atk, k.observations.pubkey(), d.observations.pubkey());
        pair(atk, k.reserve.pubkey(), d.reserve.pubkey());
        for o in [&lp, &a, &b] {
            pair(
                atk,
                trader_pda(&k.market, &o.pubkey()),
                trader_pda(&d.market, &o.pubkey()),
            );
            pair(
                atk,
                keeper_pda(&k.market, &o.pubkey()),
                keeper_pda(&d.market, &o.pubkey()),
            );
        }
    }

    // SD-05: anyone grows a book (the payer pays the rent).
    let i = env.ix_grow_book(&lp.pubkey(), &k, k.book.pubkey(), 16);
    env.ok("grow_book", &[i], &[&lp]);
    // The backstop allocator (the test governance key) earmarks atoms to `k`.
    let gov_k = env.governance.insecure_clone();
    let mint = env.mint;
    let gov_t = env.token_account(&mint, &gov_k.pubkey(), 100 * USDC);
    let i = env.ix_backstop_fund(&gov_k.pubkey(), &gov_t, &k, 100 * USDC);
    env.ok("backstop_fund", &[i], &[&gov_k]);

    // Money in; both markets seeded, with the same traders registered in each.
    let i = env.ix_deposit(&lp.pubkey(), &lp_t, 20_000 * USDC);
    env.ok("deposit", &[i], &[&lp]);
    for w in [&a, &b] {
        let t = if w.pubkey() == a.pubkey() { a_t } else { b_t };
        let i = env.ix_deposit(&w.pubkey(), &t, 2_000 * USDC);
        env.ok("deposit", &[i], &[w]);
    }
    let gov = env.governance.insecure_clone();
    for m in [&d, &k] {
        let i = env.ix_allocate_reserve(&lp.pubkey(), m, 10_000 * USDC);
        env.ok("allocate_reserve", &[i], &[&lp]);
        for w in [&a, &b] {
            let i = env.ix_allocate(&w.pubkey(), m, 900 * USDC);
            env.ok("allocate", &[i], &[w]);
        }
        let i = env.ix_activate_market(&gov.pubkey(), m);
        env.ok("activate_market", &[i], &[&gov]);
    }
    env.feed(&k, t0, t0 + 60, Q / 2);
    let i = env.ix_withdraw(&a.pubkey(), &a_t, USDC);
    env.ok("withdraw", &[i], &[&a]);
    let i = ix(
        eros_engine::accounts::WithdrawFees {
            owner: a.pubkey(),
            global: global_pda(),
            collateral_vault: vault_pda(),
            vault_account: vault_account_pda(&a.pubkey()),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::WithdrawFees {},
    );
    env.ok("withdraw_fees", &[i], &[&a]);

    // Trading.
    let i = env.ix_place(&b.pubkey(), &k, place(2, false, 540, 1000));
    let m = env.ok("place_order", &[i], &[&b]);
    let ask = u32::from_le_bytes(returned(&m)[..4].try_into().unwrap());
    let i = env.ix_place(&a.pubkey(), &k, place(1, true, 540, 600));
    env.ok("place_order", &[i], &[&a]);
    let i = env.ix_trade(&b.pubkey(), &k, ixn::Cancel { order_id: ask });
    env.ok("cancel", &[i], &[&b]);
    let i = env.ix_trade(
        &b.pubkey(),
        &k,
        ixn::Batch {
            cancels: vec![],
            places: vec![place(2, false, 560, 10), place(2, false, 570, 10)],
        },
    );
    env.ok("batch", &[i], &[&b]);
    let i = env.ix_trade(&b.pubkey(), &k, ixn::CancelAll {});
    env.ok("cancel_all", &[i], &[&b]);
    let i = env.ix_keep(&k, ixn::Touch { trader: 1 });
    env.ok("touch", &[i], &[]);
    let i = env.ix_read(&k, ixn::ViewStatus {});
    env.ok("view_status", &[i], &[]);
    let i = env.ix_read(&k, ixn::ViewClaimAtoms { owner: a.pubkey() });
    env.ok("view_claim_atoms", &[i], &[]);
    let i = env.ix_release(&a.pubkey(), &k, 10 * USDC);
    env.ok("release", &[i], &[&a]);

    // Keeper: a liquidation attempt on a healthy account, then the keeper's fee withdrawal.
    let i = ix(
        eros_engine::accounts::Liquidate {
            keeper: lp.pubkey(),
            core: Env::core(&k),
            book: k.book.pubkey(),
            keeper_ledger: keeper_pda(&k.market, &lp.pubkey()),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::Liquidate {
            trader: 1,
            max_lots: 10,
            max_examinations: eros_engine::state::MAX_LIQ_EXAMINATIONS,
            partner: 0,
        },
    );
    let base = env.probe_or_ok("liquidate", &[i], &[&lp]);
    println!("liquidate base: {base}");

    // Computed views, read by simulation (attacked first, like every instruction).
    let views: Vec<(&str, Vec<u8>)> = vec![
        (
            "view_account_risk",
            ixn::ViewAccountRisk { trader: 1 }.data(),
        ),
        ("view_accounting_ready", ixn::ViewAccountingReady {}.data()),
        ("view_active_profile", ixn::ViewActiveProfile {}.data()),
        (
            "view_all_trader_claims_paid",
            ixn::ViewAllTraderClaimsPaid {}.data(),
        ),
        (
            "view_basis_twap",
            ixn::ViewBasisTwap {
                end: env.now() as u64,
            }
            .data(),
        ),
        (
            "view_claimable_atoms",
            ixn::ViewClaimableAtoms { owner: a.pubkey() }.data(),
        ),
        ("view_claims_status", ixn::ViewClaimsStatus {}.data()),
        (
            "view_conversion_eligibility",
            ixn::ViewConversionEligibility {}.data(),
        ),
        ("view_coverage_slacks", ixn::ViewCoverageSlacks {}.data()),
        ("view_current_stage", ixn::ViewCurrentStage {}.data()),
        ("view_floor_progress", ixn::ViewFloorProgress {}.data()),
        ("view_freshness", ixn::ViewFreshness {}.data()),
        ("view_halt_snapshot", ixn::ViewHaltSnapshot {}.data()),
        (
            "view_settlement_status",
            ixn::ViewSettlementStatus {}.data(),
        ),
        ("view_grace_state", ixn::ViewGraceState { trader: 1 }.data()),
        (
            "view_index_twap",
            ixn::ViewIndexTwap {
                end: env.now() as u64,
            }
            .data(),
        ),
        ("view_invalid_window", ixn::ViewInvalidWindow {}.data()),
        ("view_leverage_caps", ixn::ViewLeverageCaps {}.data()),
        (
            "view_liquidation_slot_budget",
            ixn::ViewLiquidationSlotBudget {}.data(),
        ),
        ("view_market_risk", ixn::ViewMarketRisk {}.data()),
        (
            "view_perp_twap",
            ixn::ViewPerpTwap {
                end: env.now() as u64,
            }
            .data(),
        ),
        (
            "view_preview_account",
            ixn::ViewPreviewAccount { trader: 1 }.data(),
        ),
        (
            "view_usable_release",
            ixn::ViewUsableRelease {
                trader: 1,
                lo: 0,
                hi: u64::MAX,
            }
            .data(),
        ),
        (
            "view_preview_order",
            ixn::ViewPreviewOrder {
                trader: 1,
                side: 0,
                limit_tick: 520,
                lots: 10,
                reduce_only: false,
            }
            .data(),
        ),
        (
            "view_preview_release",
            ixn::ViewPreviewRelease {
                trader: 1,
                atoms: 1,
            }
            .data(),
        ),
        ("view_price_ready", ixn::ViewPriceReady {}.data()),
        ("view_risk_context", ixn::ViewRiskContext {}.data()),
        ("view_warmup_index", ixn::ViewWarmupIndex {}.data()),
        (
            "view_max_redeem",
            ixn::ViewMaxRedeem { owner: lp.pubkey() }.data(),
        ),
    ];
    for (name, data) in views {
        let mut i = env.ix_read(&k, ixn::ViewStatus {});
        i.data = data;
        let base = env.probe_or_ok(name, &[i], &[]);
        assert_eq!(base, "success", "{name}");
    }
    let i = env.ix_read_book(&k, ixn::ViewBookDepth {});
    let base = env.probe_or_ok("view_book_depth", &[i], &[]);
    assert_eq!(base, "success", "view_book_depth");

    // Monitor and governance.
    let mon = env.monitor.insecure_clone();
    let monitor = |env: &Env, data: Vec<u8>| Instruction {
        program_id: id(),
        accounts: anchor_lang::ToAccountMetas::to_account_metas(
            &eros_engine::accounts::Monitor {
                caller: env.monitor.pubkey(),
                core: Env::core(&k),
                event_authority: event_authority(),
                program: id(),
            },
            None,
        ),
        data,
    };
    let i = monitor(&env, D::data(&ixn::RequestReduceOnly { reason: [7; 32] }));
    env.ok("request_reduce_only", &[i], &[&mon]);
    let i = monitor(&env, D::data(&ixn::ClearReduceOnly { reason: [7; 32] }));
    env.ok("clear_reduce_only", &[i], &[&mon]);
    let i = monitor(
        &env,
        D::data(&ixn::RaiseHazards {
            h0: le(Q / 100),
            h1: le(Q / 100),
        }),
    );
    let base = env.probe_or_ok("raise_hazards", &[i], &[&mon]);
    println!("raise_hazards base: {base}");
    // Stage the current (uncalibrated) profile through the buffer.
    let params = bytemuck::bytes_of(&env.engine(&k.market).cfg.params).to_vec();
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
            core: Env::core(&k),
            params: params_pda,
            event_authority: event_authority(),
            program: id(),
        },
        ixn::StageRiskParams {},
    );
    let base = env.probe_or_ok("stage_risk_params", &[i], &[&gov]);
    println!("stage_risk_params: {base}");
    for (name, data) in [
        ("activate_pricing", D::data(&ixn::ActivatePricing {})),
        (
            "select_conversion_mode",
            D::data(&ixn::SelectConversionMode {}),
        ),
    ] {
        let i = Instruction {
            program_id: id(),
            accounts: anchor_lang::ToAccountMetas::to_account_metas(
                &eros_engine::accounts::Keep {
                    core: Env::core(&k),
                    event_authority: event_authority(),
                    program: id(),
                },
                None,
            ),
            data,
        };
        let base = env.probe_or_ok(name, &[i], &[]);
        println!("{name}: {base}");
    }

    // A batched rollover at the epoch end (`RolloverBatcher.rollover`).
    let e = env.engine(&k.market);
    env.set_time(e.acct.epoch.end as i64);
    let i = Env::ix_roll_pages(
        &k,
        e.acct.epoch.id,
        e.acct.work() as u8,
        e.acct.cursor,
        eros_engine::state::MAX_ROLL_PAGES,
    );
    env.ok("roll_pages", &[i], &[]);

    // Wind-down, halt, resolution, payout and claims on `k`.
    env.advance(&k, t - 43_200);
    env.feed(&k, t - 43_200, t - 43_140, Q / 2);
    let i = env.ix_keep(&k, ixn::FloorSweep { max_accounts: 32 });
    env.ok("floor_sweep", &[i], &[]);
    env.advance(&k, t);
    let i = env.ix_keep(&k, ixn::MaterializeScheduledHalt {});
    env.ok("materialize_scheduled_halt", &[i], &[]);
    loop {
        let i = env.ix_keep(&k, ixn::PrepareSnapshotChunk { max_accounts: 1 });
        if returned(&env.ok("prepare_snapshot_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let res = env.resolution.insecure_clone();
    let i = env.ix_resolve(&res.pubkey(), &k, ixn::Settle { outcome: 1 });
    env.ok("settle", &[i], &[&res]);
    loop {
        let i = env.ix_prepare_payout(&k, 1);
        if returned(&env.ok("prepare_payout_chunk", &[i], &[]))[16] == 1 {
            break;
        }
    }
    let i = env.ix_keep(&k, ixn::FinishPreparation {});
    env.ok("finish_preparation", &[i], &[]);
    let i = env.ix_claim(&a.pubkey(), &a_t, &k);
    env.ok("claim", &[i], &[]);
    let mut i = env.ix_claim(&b.pubkey(), &b_t, &k);
    i.data = anchor_lang::InstructionData::data(&ixn::ClaimTrader {});
    env.ok("claim_trader", &[i], &[]);
    let i = env.ix_reserve(&lp.pubkey(), &k, ixn::ReserveNotice {});
    env.ok("reserve_notice", &[i], &[&lp]);
    env.set_time(env.now() + 7 * DAY);
    let i = env.ix_redeem(&lp.pubkey(), &k);
    env.ok("redeem_reserve", &[i], &[&lp]);
    let i = env.ix_keep(&k, ixn::WithdrawTreasury {});
    env.ok("withdraw_treasury", &[i], &[]);
    let i = ix(
        eros_engine::accounts::WithdrawKeeper {
            keeper: lp.pubkey(),
            core: Env::core(&k),
            global: global_pda(),
            collateral_vault: vault_pda(),
            keeper_vault: vault_account_pda(&lp.pubkey()),
            keeper_ledger: keeper_pda(&k.market, &lp.pubkey()),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: event_authority(),
            program: id(),
        },
        ixn::WithdrawKeeper {},
    );
    let base = env.probe_or_ok("withdraw_keeper", &[i], &[&lp]);
    println!("withdraw_keeper: {base}");

    // The other market: an early halt by the resolution authority, then INVALID.
    let i = env.ix_resolve(&res.pubkey(), &d, ixn::Halt {});
    let base = env.probe_or_ok("halt", &[i], &[&res]);
    println!("halt: {base}");
    let i = env.ix_resolve(&res.pubkey(), &d, ixn::SettleInvalid {});
    let base = env.probe_or_ok("settle_invalid", &[i], &[&res]);
    println!("settle_invalid: {base}");
    let i = env.ix_keep(&d, ixn::CaptureInvalidPrice {});
    let base = env.probe_or_ok("capture_invalid_price", &[i], &[]);
    println!("capture_invalid_price: {base}");

    let _ = lp_t;
}
