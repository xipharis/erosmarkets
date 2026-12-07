//! Governance, monitor and permissionless lifecycle instructions.

use super::common::*;
use crate::host::ProgramHost;
use crate::views::*;
use anchor_lang::prelude::*;

// ------------------------------------------------------------------------- activate_market

#[event_cpi]
#[derive(Accounts)]
pub struct ActivateMarket<'info> {
    /// Checked by the engine against the listing's governance (`_onlyGovernance`).
    pub governance: Signer<'info>,
    pub core: MarketCore<'info>,
}

/// `activateMarket()`: opens the first epoch (governance; needs the reserve seed when the
/// listing allows leverage).
pub fn run_activate_market(ctx: Context<ActivateMarket>) -> Result<()> {
    let a = &ctx.accounts;
    let gov = a.governance.key().to_bytes();
    let ev_auth = a.event_authority.to_account_info();
    let mut host = ProgramHost::new()?.with_emitter(&ev_auth, a.core.market.key());
    run(&a.core, None, &mut host, &[], |e, _| {
        e.activate_market(&gov)
    })?;
    emit_events(
        &a.event_authority.to_account_info(),
        &a.program.to_account_info(),
        a.core.market.key(),
        &mut host.events,
    )
}
