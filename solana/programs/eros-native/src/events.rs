//! EVM native event names and field order; all mutation events use emit_cpi!.
use anchor_lang::prelude::*;
#[event]
pub struct Bound {
    pub engine: Pubkey,
    pub resolution_authority: Pubkey,
    pub listing_hash: [u8; 32],
}
#[event]
pub struct Split {
    pub payer: Pubkey,
    pub receiver: Pubkey,
    pub atoms: [u8; 32],
}
#[event]
pub struct Merged {
    pub owner: Pubkey,
    pub receiver: Pubkey,
    pub atoms: [u8; 32],
}
#[event]
pub struct ResolutionSynced {
    pub outcome: u8,
    pub payout_yes_wad: [u8; 32],
    pub snapshot_id: [u8; 32],
    pub outstanding_sets: [u8; 32],
}
#[event]
pub struct Redeemed {
    pub owner: Pubkey,
    pub receiver: Pubkey,
    pub yes_atoms: [u8; 32],
    pub no_atoms: [u8; 32],
    pub paid: [u8; 32],
}
#[event]
pub struct SpotMarketDeployed {
    pub market_id: [u8; 32],
    pub anchor: Pubkey,
}
