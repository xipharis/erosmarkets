//! Governance controls for the CRE simulation forwarder and its relayers.
use crate::{state::*, Governed};
use anchor_lang::prelude::*;

/// SD-10: the CRE selector declared by a devnet deployment.
pub const DEVNET_SELECTOR: u64 = 16_423_721_717_087_811_551;
pub const SIM_RELAYER_SEED: &[u8] = b"sim_relayer";

#[account]
#[derive(InitSpace)]
pub struct SimRelayer {
    pub allowed: bool,
    pub bump: u8,
}

#[event]
pub struct SimForwarderSet {
    pub forwarder: Pubkey,
    pub forwarder_state: Pubkey,
}
#[event]
pub struct SimRelayerSet {
    pub relayer: Pubkey,
    pub allowed: bool,
}
#[event]
pub struct ProductionLocked {}

pub fn run_set_sim_forwarder(
    ctx: Context<Governed>,
    forwarder: Pubkey,
    forwarder_state: Pubkey,
) -> Result<()> {
    let config = &mut ctx.accounts.config;
    require!(config.sim_mode, OracleError::SimModeOff);
    config.sim_forwarder = forwarder;
    config.sim_forwarder_state = forwarder_state;
    emit_cpi!(SimForwarderSet {
        forwarder,
        forwarder_state
    });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
#[instruction(relayer: Pubkey)]
pub struct SetSimRelayer<'info> {
    #[account(mut)]
    pub governance: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(init_if_needed, payer = governance, space = 8 + SimRelayer::INIT_SPACE,
        seeds = [SIM_RELAYER_SEED, relayer.as_ref()], bump)]
    pub sim_relayer: Account<'info, SimRelayer>,
    pub system_program: Program<'info, System>,
}

pub fn run_set_sim_relayer(
    ctx: Context<SetSimRelayer>,
    relayer: Pubkey,
    allowed: bool,
) -> Result<()> {
    require!(ctx.accounts.config.sim_mode, OracleError::SimModeOff);
    ctx.accounts.sim_relayer.allowed = allowed;
    ctx.accounts.sim_relayer.bump = ctx.bumps.sim_relayer;
    emit_cpi!(SimRelayerSet { relayer, allowed });
    Ok(())
}

#[event_cpi]
#[derive(Accounts)]
pub struct LockProduction<'info> {
    pub governance: Signer<'info>,
    #[account(mut, seeds = [ORACLE_SEED], bump = config.bump, has_one = governance @ OracleError::Unauthorized)]
    pub config: Account<'info, OracleConfig>,
    #[account(seeds = [TRUST_SET_SEED, &config.active_trust_set_id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Option<Account<'info, TrustSet>>,
}

pub fn run_lock_production(ctx: Context<LockProduction>) -> Result<()> {
    let s = ctx
        .accounts
        .trust_set
        .as_ref()
        .ok_or(OracleError::ProductionSetRequired)?;
    let live_workflow = s
        .cfg
        .workflow_ids
        .iter()
        .zip(s.workflow_id_revoked)
        .any(|(id, revoked)| *id != [0; 32] && !revoked);
    require!(
        s.cfg.production
            && s.cfg.forwarder != Pubkey::default()
            && s.cfg.workflow_owner != [0; 20]
            && live_workflow,
        OracleError::ProductionSetRequired
    );
    let config = &mut ctx.accounts.config;
    config.sim_mode = false;
    config.sim_forwarder = Pubkey::default();
    config.sim_forwarder_state = Pubkey::default();
    emit_cpi!(ProductionLocked {});
    Ok(())
}
