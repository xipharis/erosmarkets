//! Off-chain publisher boundary (SD-32). The RPC collector supplies all three
//! accounts from one finalized response and the block time of that exact slot.
use super::{DexError, MarketView, ID};
use anchor_lang::prelude::Pubkey;
use eros_engine::{ListingArgs, ObservationArgs};
use eros_math::U256;
use sha2::{Digest, Sha256};

#[derive(Clone, Copy)]
pub struct NativeBinding {
    pub cluster_tag: [u8; 32],
    pub yes_market: Pubkey,
    pub yes_mint: Pubkey,
    pub no_mint: Pubkey,
    pub vault: Pubkey,
}

impl NativeBinding {
    /// SD-32's versioned policy domain, followed by fixed-width keys, hashes
    /// and little-endian schedule/depth/spread. No field has a length prefix.
    pub fn rules_hash(&self, market: &MarketView, listing: &ListingArgs) -> [u8; 32] {
        let mut hash = Sha256::new();
        for part in [
            b"eros.openbook.native-index.v1".as_slice(),
            &self.cluster_tag,
            &listing.market_id,
            &listing.index_source_id,
            ID.as_ref(),
            self.yes_market.as_ref(),
            market.bids.as_ref(),
            market.asks.as_ref(),
            self.yes_mint.as_ref(),
            self.no_mint.as_ref(),
            listing.token.as_ref(),
            self.vault.as_ref(),
            &listing.rules_hash,
            &listing.scheduled_t.to_le_bytes(),
            &listing.depth_n_lots,
            &listing.max_spread_wad,
        ] {
            hash.update(part);
        }
        hash.finalize().into()
    }
}

#[derive(Clone, Copy)]
pub struct DexAccount<'a> {
    pub key: Pubkey,
    pub owner: Pubkey,
    pub data: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct Snapshot<'a> {
    pub market: DexAccount<'a>,
    pub bids: DexAccount<'a>,
    pub asks: DexAccount<'a>,
    pub block_time: u64,
}

#[derive(Clone, Copy)]
pub struct Publication {
    pub sequence: u64,
    pub published_at_ms: u128,
    pub last_observed_at: Option<u64>,
    pub minimum_headroom_ms: u32,
}

impl Snapshot<'_> {
    /// Verify the configured native market against the perp's immutable rules
    /// hash. Only an advancing, fresh snapshot can yield a packet to sign.
    /// A fresh invalid book carries zero prices and the actual total depths.
    pub fn prepare_observation(
        &self,
        binding: &NativeBinding,
        listing: &ListingArgs,
        publication: Publication,
    ) -> Result<Option<ObservationArgs>, DexError> {
        if publication.sequence == 0
            || !(1..=30_000).contains(&publication.minimum_headroom_ms)
            || listing.funding_enabled != 0
        {
            return Err(DexError::BadRules);
        }
        if self.market.key != binding.yes_market
            || [self.market, self.bids, self.asks]
                .iter()
                .any(|a| a.owner != ID)
        {
            return Err(DexError::WrongIdentity);
        }
        let m = MarketView::read(self.market.data)?;
        if (m.base_mint, m.quote_mint) != (binding.yes_mint, listing.token)
            || (m.bids, m.asks) != (self.bids.key, self.asks.key)
            || m.bids == m.asks
            || m.base_decimals != 6
            || m.quote_decimals != 6
            || m.oracle_a.is_some()
            || m.oracle_b.is_some()
            || binding.rules_hash(&m, listing) != listing.index_rules_hash
        {
            return Err(DexError::WrongIdentity);
        }
        let observed_at = self.block_time;
        let published_at = u64::try_from(publication.published_at_ms / 1000)
            .map_err(|_| DexError::BadSourceTime)?;
        if observed_at == 0 {
            return Err(DexError::BadSourceTime);
        }
        if publication
            .last_observed_at
            .is_some_and(|last| observed_at < last)
        {
            return Err(DexError::BackwardsSourceTime);
        }
        let s = m.summarize(
            self.bids.data,
            self.asks.data,
            observed_at,
            U256::from_le_bytes(listing.depth_n_lots),
            U256::from_le_bytes(listing.max_spread_wad),
        )?;
        // OpenBook block times are whole seconds. With positive publication
        // headroom, age in [0, 30s - headroom] implements both time.ts guards.
        let source_ms = u128::from(observed_at) * 1000;
        let age_ms = publication.published_at_ms.checked_sub(source_ms);
        let latest_age_ms = 30_000u32.saturating_sub(publication.minimum_headroom_ms);
        if observed_at >= listing.scheduled_t
            || m.expired_at(observed_at)
            || publication.last_observed_at == Some(observed_at)
            || age_ms.is_none_or(|age| age > u128::from(latest_age_ms))
        {
            return Ok(None);
        }
        let (price, bid, ask) = match (s.price_wad, s.impact_bid_wad, s.impact_ask_wad) {
            (Some(price), Some(bid), Some(ask)) => (price, bid, ask),
            _ => (U256::ZERO, U256::ZERO, U256::ZERO),
        };
        Ok(Some(ObservationArgs {
            market_id: listing.market_id,
            source_id: listing.index_source_id,
            sequence: publication.sequence,
            observed_at,
            published_at,
            price_wad: price.to_le_bytes(),
            impact_bid_wad: bid.to_le_bytes(),
            impact_ask_wad: ask.to_le_bytes(),
            bid_depth_lots: s.bid_depth_lots.to_le_bytes(),
            ask_depth_lots: s.ask_depth_lots.to_le_bytes(),
            source_rules_hash: listing.index_rules_hash,
        }))
    }
}
