//! Events, with the Solidity names and field order (SD-18). The program emits them with
//! `emit_cpi!`; tests collect them in order.

use crate::pod::Addr;
use eros_math::{I256, U256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    // ---------------------------------------------------------------- AccountingEvents.sol
    AccountRegistered {
        owner: Addr,
        index: u64,
    },
    CashAllocated {
        owner: Addr,
        atoms: U256,
        cash_q: I256,
    },
    AccountSynced {
        owner: Addr,
        funding_payment_q: I256,
        premium_q: U256,
        cutoff: u64,
    },
    PairedPosting {
        buyer: Addr,
        seller: Addr,
        lots: u64,
        tick: u16,
        fees_q: U256,
    },
    FundingAdvanced {
        funding_f_q: I256,
        flow_q: U256,
        reserve_payment_q: I256,
        cutoff: u64,
        stopped: bool,
    },
    EpochOpened {
        epoch: u64,
        start: u64,
        end: u64,
        rate_q_per_lot_sec: I256,
        budget_q: U256,
    },
    SweepProgress {
        kind: u8,
        generation: u64,
        cursor: u64,
        count: u64,
    },
    AccountTakenOver {
        owner: Addr,
        lots: i128,
        cash_q: I256,
        cutoff: u64,
    },
    EconomicHalt {
        economic_halt_at: u64,
        recorded_at: u64,
        accrual_cutoff: u64,
        oi_halt_lots: U256,
    },
    ClaimsPrepared {
        trader_atoms: U256,
        reserve_residual_q: U256,
    },
    FeesReclassified {
        protocol_fee_q: U256,
        keeper_fee_q: U256,
    },
    AccountBalance {
        owner: Addr,
        position_lots: i128,
        cash_q: I256,
        funding_checkpoint_q: I256,
    },
    MarketBalance {
        allocation_q: U256,
        reserve_lots: i128,
        reserve_cash_q: I256,
        protocol_fee_q: U256,
        keeper_payable_q: U256,
        funding_clearing_q: I256,
        funding_cushion_q: U256,
        funding_budget_q: U256,
        oi_all_lots: U256,
    },
    // ---------------------------------------------------------------- CollateralVault.sol
    Deposit {
        owner: Addr,
        atoms: U256,
    },
    Allocation {
        market: Addr,
        owner: Addr,
        atoms: U256,
        reserve: bool,
    },
    Released {
        market: Addr,
        owner: Addr,
        atoms: U256,
    },
    Escrowed {
        market: Addr,
        owner: Addr,
        atoms: U256,
    },
    Paid {
        market: Addr,
        owner: Addr,
        atoms: U256,
    },
    /// The vault's `FeesReclassified(engine, beneficiary, protocolQ, keeperQ)`.
    VaultFeesReclassified {
        market: Addr,
        beneficiary: Addr,
        protocol_q: U256,
        keeper_q: U256,
    },
    KeeperFeeAssigned {
        market: Addr,
        keeper: Addr,
        amount_q: U256,
    },
    FeesPaid {
        owner: Addr,
        atoms: U256,
    },
    // ---------------------------------------------------------------- PriceIngress / ObservationStore
    ObservationAccepted {
        source_id: [u8; 32],
        sequence: u64,
        observed_at: u64,
        published_at: u64,
        accepted_at: u64,
        price_wad: U256,
        depth_valid: bool,
        payload_digest: [u8; 32],
    },
    PerpObservationRecorded {
        t: u64,
        mid_wad: U256,
        valid: bool,
        basis_wad: I256,
        basis_valid: bool,
    },
    // ---------------------------------------------------------------- SourceGuards / RiskPricing
    FreshnessGap {
        gap_start: u64,
        resumed_at: u64,
        epoch_start: u64,
    },
    MovementRestriction {
        at: u64,
        price_now_wad: U256,
        price_300s_ago_wad: U256,
    },
    PricingModeChanged {
        mode: u8,
        at: u64,
        risk_version: u64,
    },
    RiskProfileActivated {
        risk_version: u64,
        profile_hash: [u8; 32],
        effective_at: u64,
    },
    // ---------------------------------------------------------------- OrderRisk
    ReservationChanged {
        trader: u32,
        bid_lots: u128,
        bid_value_q: U256,
        ask_lots: u128,
        ask_value_q: U256,
        fee_cap_q: U256,
        market_epoch: u64,
        account_epoch: u64,
    },
    // ---------------------------------------------------------------- BookRiskAdapter / lifecycle
    MakerPruned {
        maker: u32,
        slot: u32,
        reason: u8,
    },
    MarketOrdersInvalidated {
        old_epoch: u64,
        new_epoch: u64,
        risk_version: u64,
    },
    GraceStarted {
        trader: u32,
        anchor: u64,
        risk_version: u64,
    },
    GraceCleared {
        trader: u32,
    },
    FloorOrdersInvalidated {
        at: u64,
        new_market_epoch: u64,
    },
    FloorSweepProgress {
        generation: u64,
        cursor: u64,
        count: u64,
        takeovers: u64,
        status: u8,
    },
    PairReduction {
        target: u32,
        partner: u32,
        lots: u64,
        tick: u16,
        fee_target_q: U256,
        fee_partner_q: U256,
    },
    PairSkipped {
        target: u32,
        partner: u32,
        reason: u8,
    },
    BookCloseAttempt {
        trader: u32,
        requested_lots: u64,
        closed_lots: u64,
        worst_tick: u16,
        result: u8,
    },
    LiquidationOutcome {
        trader: u32,
        keeper: Addr,
        mode: u8,
        result: u8,
        takeover_predicate: u8,
        paired_lots: u64,
        book_lots: u64,
        cutoff: u64,
    },
    /// A `Book.sol` event.
    Book(eros_book::BookEvent),
    // ---------------------------------------------------------------- MonitorPolicy
    MonitorRestriction {
        restricted: bool,
        reason: [u8; 32],
        at: u64,
    },
    HazardRaiseRequested {
        hazard0_wad_per_day: U256,
        hazard1_wad_per_day: U256,
        at: u64,
    },
    // ---------------------------------------------------------------- resolution / settlement
    MarketHalted {
        market_id: [u8; 32],
        snapshot_id: [u8; 32],
        economic_halt_at: u64,
        halt_recorded_at: u64,
        oi_halt_lots: U256,
        frozen_account_count: u64,
        frozen_book_epoch: u64,
    },
    OracleFinalityAccepted {
        market_id: [u8; 32],
        snapshot_id: [u8; 32],
        outcome: u8,
    },
    InvalidPriceCaptured {
        market_id: [u8; 32],
        price_e18: U256,
        window_start: u64,
        window_end: u64,
        provenance_hash: [u8; 32],
        reason: u8,
    },
    SnapshotPreparationProgress {
        market_id: [u8; 32],
        cursor: u64,
        account_count: u64,
    },
    PayoutPreparationProgress {
        market_id: [u8; 32],
        cursor: u64,
        account_count: u64,
    },
    ClaimsEnabled {
        market_id: [u8; 32],
        snapshot_id: [u8; 32],
        outcome: u8,
        price_e18: U256,
        total_trader_payout_atoms: U256,
        reserve_contribution_atoms: U256,
    },
    RecoveryRequired {
        market_id: [u8; 32],
        snapshot_id: [u8; 32],
    },
    // ---------------------------------------------------------------- BookRiskEngine
    BookDepthCaptured {
        observed_at: u64,
        observed_slot: u64,
        examined: u16,
        fingerprint: [u8; 32],
    },
    // ---------------------------------------------------------------- ConversionGate.sol
    ClaimModeSelected {
        mode: u8,
    },
}
