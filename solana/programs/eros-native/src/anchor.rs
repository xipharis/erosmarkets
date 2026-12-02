//! Resolution for a spot-only listing. Its economic halt is always the listed time.
use crate::{state::*, NativeError};
use anchor_lang::prelude::*;
use eros_engine::{instructions::view::HaltView, ListingArgs};
use eros_math::{
    types::{from_binary_y, FinalOutcome},
    U256,
};

const L_HORIZON_VOID: u8 = 2;
const L_INVALID_PRICE: u8 = 3;
const L_ENGINE_INIT: u8 = 4;

#[derive(Accounts)]
pub struct ResolveAnchor<'info> {
    #[account(address = anchor.listing.resolution_authority @ NativeError::RiskUnauthorized)]
    pub resolution_authority: Signer<'info>,
    #[account(mut, seeds = [ANCHOR_SEED, &anchor.listing.market_id], bump = anchor.bump)]
    pub anchor: Box<Account<'info, SpotAnchor>>,
}

#[derive(Accounts)]
pub struct MaterializeAnchor<'info> {
    #[account(mut, seeds = [ANCHOR_SEED, &anchor.listing.market_id], bump = anchor.bump)]
    pub anchor: Box<Account<'info, SpotAnchor>>,
}

pub(crate) fn native_now() -> Result<u64> {
    u64::try_from(Clock::get()?.unix_timestamp).map_err(|_| error!(NativeError::ArithmeticOverflow))
}

fn bad_listing_reason(listing: &ListingArgs, engine_init: &[u8]) -> Option<u8> {
    if !engine_init.is_empty() {
        Some(L_ENGINE_INIT)
    } else if u128::from(listing.scheduled_t).saturating_add(u128::from(listing.capture_grace_secs))
        > u128::from(listing.listed_at).saturating_add(u128::from(listing.void_secs))
    {
        Some(L_HORIZON_VOID)
    } else if listing.fallback_listed != 1
        || listing.fallback_price_wad != U256::from(INVALID_PRICE_WAD).to_le_bytes()
    {
        Some(L_INVALID_PRICE)
    } else {
        None
    }
}

impl SpotAnchor {
    pub(crate) fn initialize(
        &mut self,
        listing: ListingArgs,
        engine_init: &[u8],
        bump: u8,
    ) -> Result<()> {
        // Every successful initialization requires fallback_listed == 1.
        require!(self.listing.fallback_listed == 0, NativeError::MarketExists);
        if let Some(reason) = bad_listing_reason(&listing, engine_init) {
            msg!("BadListing({})", reason);
            return err!(NativeError::BadListing);
        }
        self.listing_hash = eros_engine::instructions::factory::listing_hash(&listing.to_pod());
        self.listing = listing;
        self.bump = bump;
        Ok(())
    }

    fn materialize(&mut self, now: u64) {
        if !self.halted {
            self.halted = true;
            self.halt_recorded_at = now;
            // abi.encode(bytes32,uint64) has two 32-byte words, with the time right-aligned.
            self.snapshot_id = solana_keccak_hasher::hashv(&[
                &self.listing.market_id,
                &[0; 24],
                &self.listing.scheduled_t.to_be_bytes(),
            ])
            .to_bytes();
        }
    }

    fn halt(&mut self, now: u64) -> HaltView {
        self.materialize(now);
        HaltView {
            halted: self.halted,
            economic_halt_at: self.listing.scheduled_t,
            halt_recorded_at: self.halt_recorded_at,
            frozen_account_count: 0,
            frozen_book_epoch: 0,
            oi_halt_lots: [0; 32],
            funding_index_at_halt: [0; 32],
            accounting_epoch_at_halt: 0,
            accrual_cutoff: 0,
            premium_tariff_hash: [0; 32],
            snapshot_id: self.snapshot_id,
        }
    }

    fn accept(&mut self, binary_y: Option<u8>, now: u64) -> Result<bool> {
        let outcome = match binary_y {
            Some(y) => from_binary_y(y).map_err(|_| NativeError::BadOutcome)?,
            None => FinalOutcome::Invalid,
        };
        self.materialize(now);
        if self.final_outcome == outcome as u8 {
            return Ok(false);
        }
        require!(
            self.final_outcome == FinalOutcome::Unset as u8,
            NativeError::ConflictingFinalOutcome
        );
        self.final_outcome = outcome as u8;
        Ok(true)
    }
}

pub fn run_halt(ctx: Context<ResolveAnchor>) -> Result<HaltView> {
    Ok(ctx.accounts.anchor.halt(native_now()?))
}

pub fn run_materialize_scheduled_halt(ctx: Context<MaterializeAnchor>) -> Result<HaltView> {
    let now = native_now()?;
    let anchor = &mut ctx.accounts.anchor;
    require!(
        now >= anchor.listing.scheduled_t,
        NativeError::ScheduledHaltNotYet
    );
    Ok(anchor.halt(now))
}

pub fn run_settle(ctx: Context<ResolveAnchor>, outcome: u8) -> Result<bool> {
    ctx.accounts.anchor.accept(Some(outcome), native_now()?)
}

pub fn run_settle_invalid(ctx: Context<ResolveAnchor>) -> Result<bool> {
    ctx.accounts.anchor.accept(None, native_now()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spot_anchor_finality_is_idempotent_and_conflicts_are_refused() {
        let mut listing = ListingArgs::try_from_slice(&[0; 575]).unwrap();
        listing.market_id = [7; 32];
        listing.scheduled_t = u64::MAX;
        listing.listed_at = u64::MAX - 1;
        listing.capture_grace_secs = 2;
        listing.void_secs = 2;
        // All three rules fail. Correcting them in precedence order also checks the
        // horizon equality when both sums exceed the largest u64 timestamp.
        let mut blank = SpotAnchor::try_from_slice(&[0; SpotAnchor::SPACE - 8]).unwrap();
        assert_eq!(
            blank.initialize(listing.clone(), &[1], 255).unwrap_err(),
            error!(NativeError::BadListing)
        );
        assert_eq!(bad_listing_reason(&listing, &[1]), Some(4));
        assert_eq!(bad_listing_reason(&listing, &[]), Some(2));
        listing.void_secs = 3;
        assert_eq!(bad_listing_reason(&listing, &[]), Some(3));
        listing.fallback_listed = 1;
        assert_eq!(bad_listing_reason(&listing, &[]), Some(3));
        listing.fallback_price_wad[..8].copy_from_slice(&500_000_000_000_000_000u64.to_le_bytes());
        listing.fallback_listed = 2;
        assert_eq!(bad_listing_reason(&listing, &[]), Some(3));
        listing.fallback_listed = 1;

        for (first, final_outcome) in [(Some(0), 1), (Some(1), 2), (None, 3)] {
            let mut anchor = SpotAnchor::try_from_slice(&[0; SpotAnchor::SPACE - 8]).unwrap();
            anchor.initialize(listing.clone(), &[], 255).unwrap();
            assert_eq!(
                anchor.initialize(listing.clone(), &[], 255).unwrap_err(),
                error!(NativeError::MarketExists)
            );
            assert_eq!(
                anchor.accept(Some(2), 99).unwrap_err(),
                error!(NativeError::BadOutcome)
            );
            assert!(!anchor.halted);
            // Authorized settlement can arrive before T without an earlier halt.
            assert!(anchor.accept(first, 100).unwrap());
            let first_halt = anchor.halt(101);
            assert_eq!(
                (first_halt.economic_halt_at, first_halt.halt_recorded_at),
                (u64::MAX, 100)
            );
            // Foundry: cast keccak of cast abi-encode 'f(bytes32,uint64)' with the id and T above.
            assert_eq!(
                first_halt.snapshot_id,
                [
                    0x16, 0x8e, 0x74, 0x33, 0x46, 0x6e, 0x11, 0x9b, 0xe6, 0xc3, 0x10, 0x63, 0x2c,
                    0xcf, 0xc4, 0x86, 0x87, 0x87, 0x4e, 0x82, 0xe6, 0x3f, 0x60, 0xcc, 0xb4, 0x77,
                    0x0c, 0x55, 0x89, 0xc2, 0xdc, 0xdd
                ]
            );
            for retry in [Some(0), Some(1), None] {
                if retry == first {
                    assert!(!anchor.accept(retry, 102).unwrap());
                } else {
                    assert_eq!(
                        anchor.accept(retry, 102).unwrap_err(),
                        error!(NativeError::ConflictingFinalOutcome)
                    );
                }
            }
            assert_eq!(anchor.final_outcome, final_outcome);
            assert_eq!(anchor.halt(103), first_halt);
        }
    }
}
