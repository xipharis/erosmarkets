//! Storage (zero-copy `Pod`), one struct per Solidity module group. Widths follow the Solidity
//! declarations (SD-16); `uint256` counters bounded by 1024 participants are stored as `u64`.
//! Each group ends with its `u8` flags padded to 8 bytes, so `#[derive(Pod)]` proves there is no
//! implicit padding.

use crate::pod::*;
use bytemuck::{Pod, Zeroable};
use eros_math::types::AccountingState;

/// Maximum participants per market (`participants.length == 1024`, SD-06).
pub const MAX_TRADERS: usize = 1024;

/// `RiskStorage.Epoch`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct EpochS {
    pub id: u64,
    pub start: u64,
    pub end: u64,
    pub last: u64,
    pub stop: u64,
    pub rate: I256s,
    pub stopped: u8,
    pub _pad: [u8; 7],
}

/// `PremiumMath.Tariff`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct TariffS {
    pub hazard0_wad_per_day: U256s,
    pub hazard1_wad_per_day: U256s,
    pub load_wad: U256s,
}

impl TariffS {
    pub fn get(&self) -> eros_math::funding::Tariff {
        eros_math::funding::Tariff {
            hazard0_wad_per_day: self.hazard0_wad_per_day.get(),
            hazard1_wad_per_day: self.hazard1_wad_per_day.get(),
            load_wad: self.load_wad.get(),
        }
    }
    pub fn set(&mut self, t: eros_math::funding::Tariff) {
        self.hazard0_wad_per_day.set(t.hazard0_wad_per_day);
        self.hazard1_wad_per_day.set(t.hazard1_wad_per_day);
        self.load_wad.set(t.load_wad);
    }
}

/// Market-level accounting (RiskStorage, FeeAccounting).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct AcctState {
    pub scheduled_t: u64,
    pub participant_count: u64,
    pub generation: u64,
    pub market_order_epoch: u64,
    pub cursor: u64,
    pub sweep_count: u64,
    pub sweep_cutoff: u64,
    pub economic_halt_at: u64,
    pub halt_recorded_at: u64,
    pub accrual_cutoff: u64,
    /// SD-02: the largest economic time any instruction has used.
    pub last_economic_time: u64,
    pub treasury: Addr,
    pub reserve: ValueS,
    pub allocation_q: U256s,
    pub protocol_fee_q: U256s,
    pub keeper_payable_q: U256s,
    pub reserve_cap_base_q: U256s,
    pub oi_all_lots: U256s,
    pub deficit_sum0: U256s,
    pub deficit_sum1: U256s,
    pub funding_cushion_q: U256s,
    pub funding_budget_q: U256s,
    pub oi_halt_lots: U256s,
    pub reclassified_protocol_fee_q: U256s,
    pub reclassified_keeper_q: U256s,
    pub funding_f_q: I256s,
    pub funding_clearing_q: I256s,
    pub epoch: EpochS,
    pub tariff: TariffS,
    pub work: u8,
    pub active: u8,
    pub halted: u8,
    pub full_backing_reconciled: u8,
    pub claims_enabled: u8,
    /// Padding that keeps the zero-copy layout (EVM `recoveryEnabled`, never read).
    pub reserved: u8,
    pub funding_feature_enabled: u8,
    pub fees_reclassified: u8,
}

impl AcctState {
    pub fn work(&self) -> AccountingState {
        match self.work {
            0 => AccountingState::Ready,
            1 => AccountingState::RolloverSweep,
            2 => AccountingState::FloorSweep,
            _ => AccountingState::HaltSweep,
        }
    }
    pub fn set_work(&mut self, w: AccountingState) {
        self.work = w as u8;
    }
}

/// `RiskStorage.Account` plus the registry entry (`participants[i]`, `registered`).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct AccountS {
    pub owner: Addr,
    pub value: ValueS,
    pub orders: OrdersS,
    pub funding_checkpoint: I256s,
    pub deficit0: U256s,
    pub deficit1: U256s,
    pub premium_paid: U256s,
    pub segment_posted: U256s,
    pub segment_cash: I256s,
    pub segment_start: u64,
    pub surcharge_until: u64,
    pub order_epoch: u64,
    pub position_version: u64,
    pub reservation_market_epoch: u64,
    pub last_touched_at: u64,
    pub fee_charged_version: u64,
    pub registered: u8,
    pub _pad: [u8; 7],
}

/// Per-trader settlement ledgers (SnapshotLedger, PayoutLedger, ClaimEscrow).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct SettleRow {
    /// `frozen[owner]`: the account value at the halt snapshot.
    pub frozen: ValueS,
    pub raw_claim_q: U256s,
    pub trader_atoms: U256s,
    /// `CollateralVault.claimAtoms[engine][owner]` for this participant.
    pub claim_atoms: U256s,
    pub trader_claimed: u8,
    pub _pad: [u8; 7],
}

/// Person B's per-trader state: OrderRisk reservation, the action's taker permit, the touch
/// dedupe, RiskLifecycle grace, and the bridge's `_idOf` memo.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct RiskRow {
    /// `_res[trader].sums`, tagged with the order epochs below.
    pub res: SumsS,
    /// `_permit[trader]`: the running taker's temporary commitment.
    pub permit: SumsS,
    pub res_market_epoch: u64,
    pub res_account_epoch: u64,
    /// `_touchedIn[trader]`: last action id that touched the account.
    pub touched_in: u64,
    pub grace_anchor: u64,
    pub grace_active: u8,
    /// `_idOf[owner] != 0`: the risk layer has seen this trader.
    pub seen: u8,
    pub _pad: [u8; 6],
}

/// All zero, like unwritten EVM storage: `_res[t]` and `_permit[t]` start with
/// `minAskTick == 0`, not `emptySums()`'s 1000, and `delete _permit[t]` returns to zero.
impl Default for RiskRow {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// One trader-table row (SD-06). Row `i` is participant `i`, engine trader id `i + 1`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct TraderRow {
    pub acct: AccountS,
    pub risk: RiskRow,
    pub settle: SettleRow,
}

/// Market-level settlement ledgers: SnapshotLedger, PayoutLedger, ClaimEscrow, ReserveClaims.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct SettleState {
    pub payout_cursor: u64,
    pub allocation_cursor: u64,
    pub unpaid_trader_claims: u64,
    pub reserve_cursor: u64,
    pub frozen_reserve: ValueS,
    pub snapshot_cash_q: I256s,
    pub snapshot_lots: I256s,
    pub frozen_allocation_q: U256s,
    pub frozen_fee_q: U256s,
    pub settlement_price_wad: U256s,
    pub finality_id: [u8; 32],
    pub total_raw_claim_q: U256s,
    pub total_trader_atoms: U256s,
    pub ordinary_trader_atoms: U256s,
    pub available_trader_q: U256s,
    pub reserve_residual_q: U256s,
    pub lp_atoms_allocated: U256s,
    pub treasury_q: U256s,
    pub outstanding_reserve_atoms: U256s,
    /// `CollateralVault.claimAtoms[engine][treasury]`.
    pub treasury_claim_atoms: U256s,
    pub snapshot_complete: u8,
    pub price_ready: u8,
    pub payout_scan_complete: u8,
    pub recovery_required: u8,
    /// Padding that keeps the zero-copy layout (EVM `useRecovery`, never set).
    pub reserved: u8,
    pub payouts_allocated: u8,
    pub any_cash_claim: u8,
    /// ConversionGate `ClaimMode`: 0 UNSELECTED, 1 CASH, 2 CONVERSION.
    pub claim_mode: u8,
}

/// PriceIngress + ObservationStore scalars (the rings are in [`ObsStore`]).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct PriceState {
    pub ingress_market_id: [u8; 32],
    pub index_source_id: [u8; 32],
    pub depth_n_lots: U256s,
    pub max_spread_wad: U256s,
    /// The one configured source (the listing's index source).
    pub source_signer: Addr,
    pub source_rules_hash: [u8; 32],
    pub source_last_sequence: u64,
    pub source_last_observed_at: u64,
    pub invalid_start: u64,
    pub invalid_end: u64,
    pub source_configured: u8,
    /// SD-19: `PricingProfile` (0 Production, 1 FastTestnet), fixed at initialisation.
    pub profile: u8,
    pub has_inv_start: u8,
    pub has_inv_end: u8,
    pub _pad: [u8; 4],
}

/// Person B's risk-side scalars: RiskPricing, SourceGuards, MonitorPolicy and the flags other B
/// modules expose to pricing (early halt, B's claims-enabled latch).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct RiskState {
    pub listed_at: u64,
    pub risk_version: u64,
    /// SourceGuards: continuous coverage end (observedAt + index carry of the last valid sample).
    pub fresh_through: u64,
    /// SourceGuards: start of the funding epoch the gap latch applies to.
    pub guard_epoch_start: u64,
    /// SourceGuards: 0 = no gap inside this epoch yet.
    pub epoch_fresh_stop: u64,
    pub movement_at: u64,
    /// ResolutionIngress `_earlyHalt` (0 = none).
    pub early_halt: u64,
    /// BookRiskAdapter `_actionId` and `_permitSeq`.
    pub action_id: u64,
    pub permit_seq: u64,
    /// BookRiskEngine `_bookRevision` (bumped by every risk action).
    pub book_revision: u64,
    /// FloorLifecycle progress.
    pub floor_count: u64,
    pub floor_cursor: u64,
    pub floor_generation: u64,
    pub floor_takeovers: u64,
    /// LiquidationBookAdapter per-slot pacing (`_liqBlock`, `_liqUsedInBlock`; SD-01).
    pub liq_slot: u64,
    pub liq_used_in_slot: u64,
    pub bootstrap_band_wad: U256s,
    pub profile_hash: [u8; 32],
    pub staged_profile_hash: [u8; 32],
    pub pricing_mode: u8,
    pub has_staged_profile: u8,
    pub movement_restricted: u8,
    /// MonitorPolicy `_monitorFlag`.
    pub monitor_flag: u8,
    /// SettlementController `_claimsEnabled` (distinct from accounting's `claimsEnabled`).
    pub claims_enabled: u8,
    /// RiskLifecycle `_floorOrdersInvalidated`.
    pub floor_orders_invalidated: u8,
    /// FloorLifecycle `FloorStatus`: 0 NOT_STARTED, 1 SWEEPING, 2 RECONCILED, 3 ABANDONED_BY_HALT.
    pub floor_status: u8,
    pub _pad: u8,
}

/// Bins per stored empirical envelope. EVM arrays are unbounded but a calibrated profile is
/// limited to 32 (`BookRiskEngine._validateEnvelope`); storage holds at most 32 of each array.
pub const MAX_ENVELOPE_BINS: usize = 32;

/// `HorizonMath.Envelope`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct EnvelopeS {
    pub valid_from: u64,
    pub valid_until: u64,
    pub h_len: u64,
    pub sigma_len: u64,
    pub h_secs: [u64; MAX_ENVELOPE_BINS],
    pub sigma_wad: [U256s; MAX_ENVELOPE_BINS],
}

/// `MarginMath.RiskParams`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ParamsS {
    pub h0_secs: U256s,
    pub absorption_claims_per_min: U256s,
    pub queue_secs: U256s,
    pub hazard0_wad_per_day: U256s,
    pub hazard1_wad_per_day: U256s,
    pub epsilon_wad: U256s,
    pub gamma_wad: U256s,
    pub s_wad: U256s,
    pub lambda_wad_per_claim: U256s,
    pub deployment_cap_x: U256s,
    pub realized: EnvelopeS,
    pub template_env: EnvelopeS,
    pub template: u8,
    pub calibrated: u8,
    pub _pad: [u8; 6],
}

/// `IMarketConfig.Listing`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ListingS {
    pub market_id: [u8; 32],
    pub token: Addr,
    pub registry: Addr,
    pub resolution_authority: Addr,
    pub monitor: Addr,
    pub governance: Addr,
    pub source_hash: [u8; 32],
    pub rules_hash: [u8; 32],
    pub index_source_id: [u8; 32],
    pub index_signer: Addr,
    pub index_rules_hash: [u8; 32],
    pub scheduled_t: u64,
    pub listed_at: u64,
    pub capture_grace_secs: u64,
    pub void_secs: u64,
    pub min_order_lots: u64,
    pub max_order_lots: u64,
    pub max_liq_lots_per_slot: u64,
    pub fallback_price_wad: U256s,
    pub deployment_cap_x: U256s,
    pub depth_n_lots: U256s,
    pub max_spread_wad: U256s,
    pub bootstrap_band_wad: U256s,
    pub max_traders: u32,
    pub fallback_listed: u8,
    pub template: u8,
    pub funding_enabled: u8,
    pub _pad: u8,
}

/// RiskContextPort: the immutable listing and the versioned calibration.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ConfigState {
    pub listing: ListingS,
    pub listing_hash: [u8; 32],
    pub params: ParamsS,
    pub staged_params: ParamsS,
    pub active_version: u64,
    pub active_effective_at: u64,
    pub active_hash: [u8; 32],
    /// RiskAccountingBridge `_premiumLoadWad` (1e18 in the engine).
    pub premium_load_wad: U256s,
    /// This market's own address (the EVM `address(this)` in vault events).
    pub market_key: Addr,
    /// SD-08 signing domain of this market's price observations (program, cluster, version).
    pub observation_domain: [u8; 32],
    /// The fee hooks (`_feeCapQ`, `_tradeFeeQ`): taker fee per unit of notional, in wad. Zero in
    /// `BookRiskEngine` (DEC-11 initial profile); nonzero only in the EVM fee test harnesses.
    pub taker_fee_wad: U256s,
    /// SD-03a: on-chain bound on taker-cap halvings (EVM `MAX_HALVINGS = 64`).
    pub max_halvings: u64,
    pub initialized: u8,
    pub _pad: [u8; 7],
}

/// ResolutionIngress, InvalidPrice and SettlementController state (`HaltView` and the jobs).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ResolveState {
    pub economic_halt_at: u64,
    pub halt_recorded_at: u64,
    pub frozen_account_count: u64,
    pub frozen_book_epoch: u64,
    pub accounting_epoch_at_halt: u64,
    pub accrual_cutoff: u64,
    pub finality_accepted_at: u64,
    pub snap_cursor: u64,
    pub snap_count: u64,
    pub pay_cursor: u64,
    pub pay_count: u64,
    pub oi_halt_lots: U256s,
    pub funding_index_at_halt: I256s,
    pub premium_tariff_hash: [u8; 32],
    pub snapshot_id: [u8; 32],
    pub invalid_price_wad: U256s,
    pub invalid_provenance: [u8; 32],
    pub total_payout_atoms: U256s,
    pub reserve_contribution_atoms: U256s,
    pub halted: u8,
    /// `MathTypes.FinalOutcome`: 0 UNSET, 1 NO, 2 YES, 3 INVALID.
    pub final_outcome: u8,
    pub invalid_captured: u8,
    pub invalid_reason: u8,
    pub snap_done: u8,
    pub pay_done: u8,
    pub recovery_required: u8,
    pub _pad: u8,
}

/// `BookDepthSampler.BookDepthQuote`.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct DepthQuoteS {
    pub bid_wad: U256s,
    pub ask_wad: U256s,
    pub bid_depth_lots: U256s,
    pub ask_depth_lots: U256s,
    pub fingerprint: [u8; 32],
    pub examined: u16,
    pub _pad: [u8; 6],
}

/// BookRiskEngine's pending book sample (`PendingBookSample`) and sampling clocks (SD-01: slots).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct SampleState {
    pub quote: DepthQuoteS,
    pub index_checkpoint: [u8; 32],
    pub observed_at: u64,
    pub book_revision: u64,
    pub market_epoch: u64,
    pub risk_version: u64,
    pub observed_slot: u64,
    pub last_sampling_slot: u64,
    pub last_capture_time: u64,
    /// A capture is pending (explicit: slot 0 is an ordinary slot on Solana).
    pub has_pending: u8,
    /// `last_sampling_slot` holds a real sample's slot.
    pub has_sampled: u8,
    pub _pad: [u8; 6],
}

/// Per-market state header.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct Market {
    pub acct: AcctState,
    pub settle: SettleState,
    pub price: PriceState,
    pub risk: RiskState,
    pub cfg: ConfigState,
    pub res: ResolveState,
    pub sample: SampleState,
    /// The per-market half of `CollateralVault` (marketAtoms, marketDebitQ, keeperPoolQ).
    pub custody: crate::collateral::MarketCustodyS,
}

/// Reserve shareholders at most (`holders.length == 256`).
pub const MAX_RESERVE_HOLDERS: usize = 256;

/// One `ReserveVault` holder.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ReserveHolder {
    pub owner: Addr,
    pub shares: U256s,
    pub noticed_shares: U256s,
    pub prepared_atoms: U256s,
    /// `CollateralVault.claimAtoms[engine][holder]` for this holder.
    pub claim_atoms: U256s,
    pub notice_at: u64,
    pub redeemed: u8,
    pub _pad: [u8; 7],
}

/// `ReserveVault`: locked, nontransferable reserve shares of one market (its own account).
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ReserveVaultS {
    pub holder_count: u64,
    pub total_shares: U256s,
    pub active: u8,
    pub prepared: u8,
    pub _pad: [u8; 6],
    pub holders: [ReserveHolder; MAX_RESERVE_HOLDERS],
}

impl Default for ReserveVaultS {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// Checkpoints per series ring (`RING = 1024`, SD-07).
pub const RING: usize = 1024;
pub const INDEX: usize = 0;
pub const PERP: usize = 1;
pub const BASIS: usize = 2;

/// `PricingMath.Cum`: a cumulative validity-weighted checkpoint (112 bytes).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct CumS {
    pub t: u64,
    pub price_wad: I256s,
    pub valid: u8,
    pub _pad: [u8; 7],
    pub cum_integral: I256s,
    pub cum_covered: U256s,
}

impl CumS {
    pub fn get(&self) -> eros_math::pricing::Cum {
        eros_math::pricing::Cum {
            t: self.t,
            price_wad: self.price_wad.get(),
            valid: self.valid != 0,
            cum_integral: self.cum_integral.get(),
            cum_covered: self.cum_covered.get(),
        }
    }
    pub fn of(c: &eros_math::pricing::Cum) -> Self {
        Self {
            t: c.t,
            price_wad: I256s::of(c.price_wad),
            valid: u8::from(c.valid),
            _pad: [0; 7],
            cum_integral: I256s::of(c.cum_integral),
            cum_covered: U256s::of(c.cum_covered),
        }
    }
}

/// `ObservationStore`: INDEX, PERP and BASIS rings plus the never-pruned INVALID window record.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Pod, Zeroable)]
pub struct ObsStore {
    /// Index of the newest entry per series.
    pub head: [u16; 3],
    pub count: [u16; 3],
    pub _pad: [u8; 4],
    pub inv_start_cp: CumS,
    pub inv_end_cp: CumS,
    pub cps: [[CumS; RING]; 3],
}

impl Default for ObsStore {
    fn default() -> Self {
        Self::zeroed()
    }
}
