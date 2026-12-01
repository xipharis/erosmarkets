//! CP04g differential replay: the scripted sessions in `vectors/engine_sample.json` were run on
//! the unchanged Solidity `BookRiskEngine` (real CollateralVault, FastTestnet profile) by
//! `solana/scripts/sample_solidity_engine.py`. This replays each session on `eros-risk` +
//! `eros-book` + the vault ledger and requires every action to produce the same canonical lines
//! (return or revert name, every engine and vault event, the final state). Lines are compared per
//! action by count and hash; the full Solidity lines are in artifacts/port/CP04/ for diffing.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

mod support;

use eros_book::{BookEvent, OrderKind, Place};
use eros_math::pricing::PricingProfile;
use eros_risk::collateral;
use eros_risk::pod::{Addr, U256s};
use eros_risk::pricing::Observation;
use eros_risk::sampler::EngineSettings;
use eros_risk::{Event, RiskError};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use support::*;

// Action kinds (same order as the generator).
const WARP: u64 = 0;
const FEED: u64 = 1;
const SAMPLE: u64 = 2;
const PLACE: u64 = 3;
const CANCEL: u64 = 4;
const CANCEL_ALL: u64 = 5;
const DEPOSIT: u64 = 6;
const ALLOCATE: u64 = 7;
const RELEASE: u64 = 8;
const BEGIN_ROLL: u64 = 9;
const ROLL_PAGE: u64 = 10;
const FINISH_ROLL: u64 = 11;
const ACTIVATE_PRICING: u64 = 12;
const STAGE_PROFILE: u64 = 13;
const LIQUIDATE: u64 = 14;
const FLOOR_SWEEP: u64 = 15;
const MONITOR: u64 = 16;
const ORACLE_HALT: u64 = 17;
const SCHED_HALT: u64 = 18;
const SETTLE: u64 = 19;
const SETTLE_INVALID: u64 = 20;
const CAPTURE_INVALID: u64 = 21;
const SNAP: u64 = 22;
const PAY: u64 = 23;
const FINISH_PREP: u64 = 24;
const CLAIM: u64 = 25;
const NOTICE: u64 = 26;
const REDEEM: u64 = 27;
const WITHDRAW_TREASURY: u64 = 28;
const WITHDRAW_KEEPER: u64 = 29;
const ACTIVATE_MARKET: u64 = 30;

fn who(w: u64) -> Addr {
    match w {
        100 => addr(LP),
        200 => addr(KEEPER),
        _ => addr(0x1000 + w),
    }
}

// ------------------------------------------------------------------------------ canonical lines

fn a(x: &Addr) -> String {
    if *x == MARKET {
        return "ENGINE".into();
    }
    let mut s = String::from("0x");
    for b in &x[12..] {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn h(x: &[u8; 32]) -> String {
    let mut s = String::from("#");
    for b in x {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn b(x: bool) -> String {
    u8::from(x).to_string()
}

macro_rules! line {
    ($tag:literal, $name:literal $(, $f:expr)*) => {{
        let mut v: Vec<String> = vec![$tag.to_string(), $name.to_string()];
        $( v.push($f); )*
        v.join("|")
    }};
}

fn event_line(e: &Event) -> String {
    use Event as E;
    match e {
        E::AccountRegistered { owner, index } => {
            line!("E", "AccountRegistered", a(owner), index.to_string())
        }
        E::CashAllocated {
            owner,
            atoms,
            cash_q,
        } => line!(
            "E",
            "CashAllocated",
            a(owner),
            atoms.to_string(),
            cash_q.to_string()
        ),
        E::AccountSynced {
            owner,
            funding_payment_q,
            premium_q,
            cutoff,
        } => line!(
            "E",
            "AccountSynced",
            a(owner),
            funding_payment_q.to_string(),
            premium_q.to_string(),
            cutoff.to_string()
        ),
        E::PairedPosting {
            buyer,
            seller,
            lots,
            tick,
            fees_q,
        } => line!(
            "E",
            "PairedPosting",
            a(buyer),
            a(seller),
            lots.to_string(),
            tick.to_string(),
            fees_q.to_string()
        ),
        E::FundingAdvanced {
            funding_f_q,
            flow_q,
            reserve_payment_q,
            cutoff,
            stopped,
        } => line!(
            "E",
            "FundingAdvanced",
            funding_f_q.to_string(),
            flow_q.to_string(),
            reserve_payment_q.to_string(),
            cutoff.to_string(),
            b(*stopped)
        ),
        E::EpochOpened {
            epoch,
            start,
            end,
            rate_q_per_lot_sec,
            budget_q,
        } => line!(
            "E",
            "EpochOpened",
            epoch.to_string(),
            start.to_string(),
            end.to_string(),
            rate_q_per_lot_sec.to_string(),
            budget_q.to_string()
        ),
        E::SweepProgress {
            kind,
            generation,
            cursor,
            count,
        } => line!(
            "E",
            "SweepProgress",
            kind.to_string(),
            generation.to_string(),
            cursor.to_string(),
            count.to_string()
        ),
        E::AccountTakenOver {
            owner,
            lots,
            cash_q,
            cutoff,
        } => line!(
            "E",
            "AccountTakenOver",
            a(owner),
            lots.to_string(),
            cash_q.to_string(),
            cutoff.to_string()
        ),
        E::EconomicHalt {
            economic_halt_at,
            recorded_at,
            accrual_cutoff,
            oi_halt_lots,
        } => line!(
            "E",
            "EconomicHalt",
            economic_halt_at.to_string(),
            recorded_at.to_string(),
            accrual_cutoff.to_string(),
            oi_halt_lots.to_string()
        ),
        E::ClaimsPrepared {
            trader_atoms,
            reserve_residual_q,
        } => line!(
            "E",
            "ClaimsPrepared",
            trader_atoms.to_string(),
            reserve_residual_q.to_string()
        ),
        E::FeesReclassified {
            protocol_fee_q,
            keeper_fee_q,
        } => line!(
            "E",
            "FeesReclassified",
            protocol_fee_q.to_string(),
            keeper_fee_q.to_string()
        ),
        E::AccountBalance {
            owner,
            position_lots,
            cash_q,
            funding_checkpoint_q,
        } => line!(
            "E",
            "AccountBalance",
            a(owner),
            position_lots.to_string(),
            cash_q.to_string(),
            funding_checkpoint_q.to_string()
        ),
        E::MarketBalance {
            allocation_q,
            reserve_lots,
            reserve_cash_q,
            protocol_fee_q,
            keeper_payable_q,
            funding_clearing_q,
            funding_cushion_q,
            funding_budget_q,
            oi_all_lots,
        } => line!(
            "E",
            "MarketBalance",
            allocation_q.to_string(),
            reserve_lots.to_string(),
            reserve_cash_q.to_string(),
            protocol_fee_q.to_string(),
            keeper_payable_q.to_string(),
            funding_clearing_q.to_string(),
            funding_cushion_q.to_string(),
            funding_budget_q.to_string(),
            oi_all_lots.to_string()
        ),
        E::Deposit { owner, atoms } => line!("V", "Deposit", a(owner), atoms.to_string()),
        E::Allocation {
            market,
            owner,
            atoms,
            reserve,
        } => line!(
            "V",
            "Allocation",
            a(market),
            a(owner),
            atoms.to_string(),
            b(*reserve)
        ),
        E::Released {
            market,
            owner,
            atoms,
        } => line!("V", "Released", a(market), a(owner), atoms.to_string()),
        E::Escrowed {
            market,
            owner,
            atoms,
        } => line!("V", "Escrowed", a(market), a(owner), atoms.to_string()),
        E::Paid {
            market,
            owner,
            atoms,
        } => line!("V", "Paid", a(market), a(owner), atoms.to_string()),
        E::VaultFeesReclassified {
            market,
            beneficiary,
            protocol_q,
            keeper_q,
        } => line!(
            "V",
            "FeesReclassified",
            a(market),
            a(beneficiary),
            protocol_q.to_string(),
            keeper_q.to_string()
        ),
        E::KeeperFeeAssigned {
            market,
            keeper,
            amount_q,
        } => line!(
            "V",
            "KeeperFeeAssigned",
            a(market),
            a(keeper),
            amount_q.to_string()
        ),
        E::FeesPaid { owner, atoms } => line!("V", "FeesPaid", a(owner), atoms.to_string()),
        E::ObservationAccepted {
            source_id,
            sequence,
            observed_at,
            published_at,
            accepted_at,
            price_wad,
            depth_valid,
            payload_digest,
        } => line!(
            "E",
            "ObservationAccepted",
            h(source_id),
            sequence.to_string(),
            observed_at.to_string(),
            published_at.to_string(),
            accepted_at.to_string(),
            price_wad.to_string(),
            b(*depth_valid),
            h(payload_digest)
        ),
        E::PerpObservationRecorded {
            t,
            mid_wad,
            valid,
            basis_wad,
            basis_valid,
        } => line!(
            "E",
            "PerpObservationRecorded",
            t.to_string(),
            mid_wad.to_string(),
            b(*valid),
            basis_wad.to_string(),
            b(*basis_valid)
        ),
        E::FreshnessGap {
            gap_start,
            resumed_at,
            epoch_start,
        } => line!(
            "E",
            "FreshnessGap",
            gap_start.to_string(),
            resumed_at.to_string(),
            epoch_start.to_string()
        ),
        E::MovementRestriction {
            at,
            price_now_wad,
            price_300s_ago_wad,
        } => line!(
            "E",
            "MovementRestriction",
            at.to_string(),
            price_now_wad.to_string(),
            price_300s_ago_wad.to_string()
        ),
        E::PricingModeChanged {
            mode,
            at,
            risk_version,
        } => line!(
            "E",
            "PricingModeChanged",
            mode.to_string(),
            at.to_string(),
            risk_version.to_string()
        ),
        E::RiskProfileActivated {
            risk_version,
            profile_hash,
            effective_at,
        } => line!(
            "E",
            "RiskProfileActivated",
            risk_version.to_string(),
            h(profile_hash),
            effective_at.to_string()
        ),
        E::ReservationChanged {
            trader,
            bid_lots,
            bid_value_q,
            ask_lots,
            ask_value_q,
            fee_cap_q,
            market_epoch,
            account_epoch,
        } => line!(
            "E",
            "ReservationChanged",
            trader.to_string(),
            bid_lots.to_string(),
            bid_value_q.to_string(),
            ask_lots.to_string(),
            ask_value_q.to_string(),
            fee_cap_q.to_string(),
            market_epoch.to_string(),
            account_epoch.to_string()
        ),
        E::MakerPruned {
            maker,
            slot,
            reason,
        } => line!(
            "E",
            "MakerPruned",
            maker.to_string(),
            slot.to_string(),
            reason.to_string()
        ),
        E::MarketOrdersInvalidated {
            old_epoch,
            new_epoch,
            risk_version,
        } => line!(
            "E",
            "MarketOrdersInvalidated",
            old_epoch.to_string(),
            new_epoch.to_string(),
            risk_version.to_string()
        ),
        E::GraceStarted {
            trader,
            anchor,
            risk_version,
        } => line!(
            "E",
            "GraceStarted",
            trader.to_string(),
            anchor.to_string(),
            risk_version.to_string()
        ),
        E::GraceCleared { trader } => line!("E", "GraceCleared", trader.to_string()),
        E::FloorOrdersInvalidated {
            at,
            new_market_epoch,
        } => line!(
            "E",
            "FloorOrdersInvalidated",
            at.to_string(),
            new_market_epoch.to_string()
        ),
        E::FloorSweepProgress {
            generation,
            cursor,
            count,
            takeovers,
            status,
        } => line!(
            "E",
            "FloorSweepProgress",
            generation.to_string(),
            cursor.to_string(),
            count.to_string(),
            takeovers.to_string(),
            status.to_string()
        ),
        E::PairReduction {
            target,
            partner,
            lots,
            tick,
            fee_target_q,
            fee_partner_q,
        } => line!(
            "E",
            "PairReduction",
            target.to_string(),
            partner.to_string(),
            lots.to_string(),
            tick.to_string(),
            fee_target_q.to_string(),
            fee_partner_q.to_string()
        ),
        E::PairSkipped {
            target,
            partner,
            reason,
        } => line!(
            "E",
            "PairSkipped",
            target.to_string(),
            partner.to_string(),
            reason.to_string()
        ),
        E::BookCloseAttempt {
            trader,
            requested_lots,
            closed_lots,
            worst_tick,
            result,
        } => line!(
            "E",
            "BookCloseAttempt",
            trader.to_string(),
            requested_lots.to_string(),
            closed_lots.to_string(),
            worst_tick.to_string(),
            result.to_string()
        ),
        E::LiquidationOutcome {
            trader,
            keeper,
            mode,
            result,
            takeover_predicate,
            paired_lots,
            book_lots,
            cutoff,
        } => line!(
            "E",
            "LiquidationOutcome",
            trader.to_string(),
            a(keeper),
            mode.to_string(),
            result.to_string(),
            takeover_predicate.to_string(),
            paired_lots.to_string(),
            book_lots.to_string(),
            cutoff.to_string()
        ),
        E::MarketHalted {
            market_id,
            snapshot_id,
            economic_halt_at,
            halt_recorded_at,
            oi_halt_lots,
            frozen_account_count,
            frozen_book_epoch,
        } => line!(
            "E",
            "MarketHalted",
            h(market_id),
            h(snapshot_id),
            economic_halt_at.to_string(),
            halt_recorded_at.to_string(),
            oi_halt_lots.to_string(),
            frozen_account_count.to_string(),
            frozen_book_epoch.to_string()
        ),
        E::OracleFinalityAccepted {
            market_id,
            snapshot_id,
            outcome,
        } => line!(
            "E",
            "OracleFinalityAccepted",
            h(market_id),
            h(snapshot_id),
            outcome.to_string()
        ),
        E::InvalidPriceCaptured {
            market_id,
            price_e18,
            window_start,
            window_end,
            provenance_hash,
            reason,
        } => line!(
            "E",
            "InvalidPriceCaptured",
            h(market_id),
            price_e18.to_string(),
            window_start.to_string(),
            window_end.to_string(),
            h(provenance_hash),
            reason.to_string()
        ),
        E::SnapshotPreparationProgress {
            market_id,
            cursor,
            account_count,
        } => line!(
            "E",
            "SnapshotPreparationProgress",
            h(market_id),
            cursor.to_string(),
            account_count.to_string()
        ),
        E::PayoutPreparationProgress {
            market_id,
            cursor,
            account_count,
        } => line!(
            "E",
            "PayoutPreparationProgress",
            h(market_id),
            cursor.to_string(),
            account_count.to_string()
        ),
        E::ClaimsEnabled {
            market_id,
            snapshot_id,
            outcome,
            price_e18,
            total_trader_payout_atoms,
            reserve_contribution_atoms,
        } => line!(
            "E",
            "ClaimsEnabled",
            h(market_id),
            h(snapshot_id),
            outcome.to_string(),
            price_e18.to_string(),
            total_trader_payout_atoms.to_string(),
            reserve_contribution_atoms.to_string()
        ),
        E::RecoveryRequired {
            market_id,
            snapshot_id,
        } => line!("E", "RecoveryRequired", h(market_id), h(snapshot_id)),
        E::BookDepthCaptured {
            observed_at,
            observed_slot,
            examined,
            fingerprint,
        } => line!(
            "E",
            "BookDepthCaptured",
            observed_at.to_string(),
            observed_slot.to_string(),
            examined.to_string(),
            h(fingerprint)
        ),
        E::ClaimModeSelected { mode } => line!("E", "ClaimModeSelected", mode.to_string()),
        E::MonitorRestriction {
            restricted,
            reason,
            at,
        } => line!(
            "E",
            "MonitorRestriction",
            b(*restricted),
            h(reason),
            at.to_string()
        ),
        E::HazardRaiseRequested {
            hazard0_wad_per_day,
            hazard1_wad_per_day,
            at,
        } => line!(
            "E",
            "HazardRaiseRequested",
            hazard0_wad_per_day.to_string(),
            hazard1_wad_per_day.to_string(),
            at.to_string()
        ),
        E::Book(be) => match be {
            BookEvent::MaxFillsSet { max_fills } => {
                line!("E", "MaxFillsSet", max_fills.to_string())
            }
            BookEvent::OrderPlaced {
                id,
                trader,
                tick,
                size,
                flags,
                expiry_slot,
            } => line!(
                "E",
                "OrderPlaced",
                id.to_string(),
                trader.to_string(),
                tick.to_string(),
                size.to_string(),
                flags.to_string(),
                expiry_slot.to_string()
            ),
            BookEvent::OrderCancelled { id, size, reason } => line!(
                "E",
                "OrderCancelled",
                id.to_string(),
                size.to_string(),
                (*reason as u8).to_string()
            ),
            BookEvent::OrderRejected { trader, reason } => line!(
                "E",
                "OrderRejected",
                trader.to_string(),
                (*reason as u8).to_string()
            ),
            BookEvent::AllOrdersCancelled {
                trader,
                market_epoch,
                account_epoch,
            } => line!(
                "E",
                "AllOrdersCancelled",
                trader.to_string(),
                market_epoch.to_string(),
                account_epoch.to_string()
            ),
            BookEvent::Fill {
                maker_order,
                maker,
                taker,
                tick,
                size,
                maker_fee_q,
                taker_fee_q,
            } => line!(
                "E",
                "Fill",
                maker_order.to_string(),
                maker.to_string(),
                taker.to_string(),
                tick.to_string(),
                size.to_string(),
                maker_fee_q.to_string(),
                taker_fee_q.to_string()
            ),
        },
    }
}

fn normalize(lines: &[String]) -> Vec<String> {
    let mut labels: BTreeMap<String, String> = BTreeMap::new();
    lines
        .iter()
        .map(|l| {
            l.split('|')
                .map(|p| {
                    if let Some(hex) = p.strip_prefix('#') {
                        if hex.bytes().all(|c| c == b'0') {
                            return "0".to_string();
                        }
                        let n = labels.len() + 1;
                        return labels
                            .entry(p.to_string())
                            .or_insert_with(|| format!("H{n}"))
                            .clone();
                    }
                    p.to_string()
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect()
}

fn groups(lines: &[String]) -> Vec<(usize, String, Vec<String>)> {
    let mut gs: Vec<Vec<String>> = vec![vec![]];
    for l in lines {
        if l.starts_with("R|") || l.starts_with("S|START") {
            gs.push(vec![]);
        }
        gs.last_mut().unwrap().push(l.clone());
    }
    gs.into_iter()
        .map(|g| {
            let hash = Sha256::digest(g.join("\n").as_bytes());
            let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
            (g.len(), hex, g)
        })
        .collect()
}

// ------------------------------------------------------------------------------ replay

fn kind(k: u64) -> OrderKind {
    match k {
        0 => OrderKind::Limit,
        1 => OrderKind::Ioc,
        _ => OrderKind::PostOnly,
    }
}

fn session_market(t0: u64, t: u64) -> Sim {
    let mut s = Sim::new(16, t0);
    s.book = BookBuf::new(4096);
    let mut l = listing(t0);
    l.scheduled_t = t;
    l.deployment_cap_x = U256s::of(u(5));
    let settings = EngineSettings {
        profile: PricingProfile::FastTestnet,
        ..EngineSettings::default()
    };
    s.custody();
    s.run(|e| e.init_engine(&addr(TREASURY), &l, &settings))
        .unwrap();
    s.trade(|b, e| b.init(8, e).map_err(eros_risk::error::from_book))
        .unwrap();
    s
}

/// One action; returns its result line (events are left in `s.host.events`).
fn step(s: &mut Sim, i: usize, r: &[u64], seq: &mut u64, ids: &[u32]) -> String {
    let ok = |v: String| format!("R|{i}|ok|{v}");
    let res: Result<String, RiskError> = match r[0] {
        WARP => {
            s.host.now = r[1];
            s.host.slot = r[2];
            Ok("0".into())
        }
        FEED => {
            *seq += 1;
            let l = listing(0);
            let p = u(u128::from(r[1]) * Q / 1000);
            let o = Observation {
                market_id: l.market_id,
                source_id: l.index_source_id,
                sequence: *seq,
                observed_at: s.host.now,
                published_at: s.host.now,
                price_wad: p,
                impact_bid_wad: p - u(CENT),
                impact_ask_wad: p + u(CENT),
                bid_depth_lots: u(if r[2] == 1 { 100 } else { 500 }),
                ask_depth_lots: u(500),
                source_rules_hash: l.index_rules_hash,
            };
            let mut digest = [0u8; 32];
            digest[..8].copy_from_slice(&seq.to_le_bytes());
            digest[31] = 1;
            s.run(|e| e.submit_observation(&o, &addr(SIGNER), digest))
                .map(|()| "0".into())
        }
        SAMPLE => s
            .trade(|b, e| e.sample_perp(b))
            .map(|p| u8::from(p).to_string()),
        PLACE => {
            let p = Place {
                kind: kind(r[2]),
                is_buy: r[3] == 1,
                reduce_only: r[4] == 1,
                tick: r[5] as u16,
                size: r[6],
                max_fills: r[7] as u8,
                expiry_slot: r[8],
            };
            s.place(&who(r[1]), p).map(|id| id.to_string())
        }
        CANCEL => {
            let id = if ids.is_empty() {
                0
            } else {
                ids[(r[2] as usize) % ids.len()]
            };
            s.cancel(&who(r[1]), id).map(|()| "0".into())
        }
        CANCEL_ALL => s.cancel_all(&who(r[1])).map(|()| "0".into()),
        DEPOSIT => {
            let w = who(r[1]);
            let c = s.custody();
            c.token_balance += u(u128::from(r[2]));
            let mut usr = *c.user(&w);
            let mut v = c.vault;
            let mut evs = Vec::new();
            let out =
                collateral::deposit(&mut v, &mut usr, u(u128::from(r[2])), &mut |e| evs.push(e));
            if out.is_ok() {
                c.vault = v;
                c.users.insert(w, usr);
                s.host.events.extend(evs);
            }
            out.map(|()| "0".into())
        }
        ALLOCATE => {
            let w = who(r[1]);
            let atoms = u(u128::from(r[2]));
            let reserve = r[3] == 1;
            s.run(|e| {
                let c = e.host.custody.as_mut().unwrap();
                let mut usr = *c.user(&w);
                collateral::allocate(&mut usr, &mut c.market, atoms)?;
                c.users.insert(w, usr);
                if reserve {
                    e.on_reserve_allocate(&w, atoms)?;
                } else {
                    e.on_allocate(&w, atoms)?;
                }
                e.host.events.push(Event::Allocation {
                    market: MARKET,
                    owner: w,
                    atoms,
                    reserve,
                });
                Ok("0".into())
            })
        }
        RELEASE => s
            .run(|e| e.release(&who(r[1]), u(u128::from(r[2]))))
            .map(|()| "0".into()),
        BEGIN_ROLL => s.run(|e| e.begin_rollover()).map(|()| "0".into()),
        ROLL_PAGE => s
            .run(|e| e.roll_page(r[1] as u8))
            .map(|c| u8::from(c).to_string()),
        FINISH_ROLL => s.run(|e| e.finish_rollover()).map(|()| "0".into()),
        ACTIVATE_PRICING => s.run(|e| e.activate_pricing()).map(|()| "0".into()),
        STAGE_PROFILE => s
            .run(|e| e.stage_risk_params(&addr(GOV), &profile(5, true)))
            .map(|()| "0".into()),
        LIQUIDATE => s
            .liquidate(&addr(KEEPER), r[1] as u32, r[2], r[3] as u16, r[4] as u32)
            .map(|x| format!("{},{},{}", x.result as u8, x.paired_lots, x.book_lots)),
        FLOOR_SWEEP => s.run(|e| e.floor_sweep(r[1])).map(|st| st.to_string()),
        MONITOR => {
            let m = addr(support::MONITOR);
            s.run(|e| match r[1] {
                0 => {
                    let mut reason = [0u8; 32];
                    reason[31] = 7;
                    e.request_reduce_only(&m, reason)
                }
                1 => {
                    let mut reason = [0u8; 32];
                    reason[31] = 8;
                    e.clear_reduce_only(&m, reason)
                }
                _ => e.raise_hazards(
                    &m,
                    u(u128::from(r[2]) * 100_000_000_000),
                    u(u128::from(r[3]) * 100_000_000_000),
                ),
            })
            .map(|()| "0".into())
        }
        ORACLE_HALT => s.run(|e| e.halt(&addr(ORACLE))).map(|()| "0".into()),
        SCHED_HALT => s
            .run(|e| e.materialize_scheduled_halt())
            .map(|()| "0".into()),
        SETTLE => s
            .run(|e| e.settle(&addr(ORACLE), r[1] as u8))
            .map(|n| u8::from(n).to_string()),
        SETTLE_INVALID => s
            .run(|e| e.settle_invalid(&addr(ORACLE)))
            .map(|n| u8::from(n).to_string()),
        CAPTURE_INVALID => s
            .run(|e| e.capture_invalid_price())
            .map(|(st, c)| format!("{},{}", st as u8, u8::from(c))),
        SNAP => s
            .run(|e| e.prepare_snapshot_chunk(r[1]))
            .map(|p| format!("{},{}", p.cursor, u8::from(p.done))),
        PAY => s
            .run(|e| e.prepare_payout_chunk(r[1]))
            .map(|p| format!("{},{}", p.cursor, u8::from(p.done))),
        FINISH_PREP => s
            .run(|e| e.finish_preparation())
            .map(|c| u8::from(c).to_string()),
        CLAIM => s.run(|e| e.claim_trader(&who(r[1]))).map(|x| x.to_string()),
        NOTICE => s.run(|e| e.rv_notice(&who(r[1]))).map(|()| "0".into()),
        REDEEM => s
            .run(|e| e.redeem_reserve(&who(r[1])))
            .map(|x| x.to_string()),
        WITHDRAW_TREASURY => s.run(|e| e.withdraw_treasury()).map(|x| x.to_string()),
        WITHDRAW_KEEPER => s
            .run(|e| e.withdraw_keeper(&addr(KEEPER)))
            .map(|x| x.to_string()),
        ACTIVATE_MARKET => s
            .run(|e| e.activate_market(&addr(GOV)))
            .map(|()| "0".into()),
        k => panic!("unknown action {k}"),
    };
    match res {
        Ok(v) => ok(v),
        Err(e) => format!("R|{i}|revert|{}", e.name()),
    }
}

fn final_state(s: &mut Sim) -> Vec<String> {
    let mut out = vec!["S|START".to_string()];
    let n = s.m.acct.participant_count as usize;
    for k in 0..n {
        let x = &s.rows[k].acct;
        out.push(format!(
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
    let m = &s.m.acct;
    out.push(format!(
        "S|Mkt|{}|{}|{}|{}|{}|{}|{}",
        m.reserve.lots.get(),
        m.reserve.cash_q.get(),
        m.allocation_q.get(),
        m.protocol_fee_q.get(),
        m.keeper_payable_q.get(),
        m.oi_all_lots.get(),
        m.market_order_epoch
    ));
    let c = s.custody();
    out.push(format!(
        "S|Vault|{}|{}|{}|{}",
        c.market.market_atoms.get(),
        c.market.market_debit_q.get(),
        c.vault.recognized_atoms.get(),
        c.vault.total_fee_escrow_q.get()
    ));
    out
}

fn replay(session: &serde_json::Value, t0: u64, t: u64) -> Vec<String> {
    let mut s = session_market(t0, t);
    let mut lines: Vec<String> = s.take_events().iter().map(event_line).collect();
    let (mut seq, mut ids) = (0u64, Vec::<u32>::new());
    for (i, row) in session["actions"].as_array().unwrap().iter().enumerate() {
        let r: Vec<u64> = row
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_u64().unwrap())
            .collect();
        let res = step(&mut s, i, &r, &mut seq, &ids);
        lines.push(res);
        for e in s.take_events() {
            if let Event::Book(BookEvent::OrderPlaced { id, .. }) = e {
                ids.push(id);
            }
            lines.push(event_line(&e));
        }
    }
    s.custody().check();
    lines.extend(final_state(&mut s));
    lines
}

#[test]
fn rust_engine_replays_the_solidity_sessions_identically() {
    let data: serde_json::Value =
        serde_json::from_str(include_str!("vectors/engine_sample.json")).unwrap();
    let (t0, t) = (data["t0"].as_u64().unwrap(), data["t"].as_u64().unwrap());
    for (n, session) in data["sessions"].as_array().unwrap().iter().enumerate() {
        let lines = normalize(&replay(session, t0, t));
        let got = groups(&lines);
        let want = session["groups"].as_array().unwrap();
        for (k, w) in want.iter().enumerate() {
            let (wc, wh) = (w[0].as_u64().unwrap() as usize, w[1].as_str().unwrap());
            let Some((gc, gh, g)) = got.get(k) else {
                panic!("session {n}: Rust stopped before group {k}");
            };
            if *gc != wc || gh != wh {
                panic!(
                    "session {n}: first difference in group {k} (action {}); Solidity has {wc} lines \
                     (see artifacts/port/CP04/engine_sample_{n}.txt), Rust produced:\n{}",
                    k as i64 - 1,
                    g.join("\n")
                );
            }
        }
        assert_eq!(got.len(), want.len(), "session {n}: group count");
        assert_eq!(lines.len() as u64, session["lines"].as_u64().unwrap());
        let fills = lines.iter().filter(|l| l.starts_with("E|Fill|")).count();
        assert!(fills > 50, "session {n} must trade ({fills} fills)");
        assert!(
            lines.iter().any(|l| l.starts_with("E|ClaimsEnabled|")),
            "session {n} settles"
        );
    }
}
