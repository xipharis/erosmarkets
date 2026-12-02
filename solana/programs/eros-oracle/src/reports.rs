//! Keystone Forwarder receiver. The forwarder signs for this receiver and passes
//! raw_report[45..109] as metadata, followed by the application's bare Borsh payload.
//! The signed account hash binds the receiver-specific forwarder authority PDA, so the
//! 114-byte report omits the redundant oracle key and fits the CRE chain-write limit.
use crate::{
    assertions::PATH_L1, lifecycle::*, listing::*, proposals::S_PROPOSED, sim::*, state::*,
};
use anchor_lang::prelude::*;
use solana_instructions_sysvar::{load_current_index_checked, load_instruction_at_checked};

#[derive(AnchorDeserialize, AnchorSerialize)]
pub struct ReportV1 {
    pub version: u8,
    pub chain_selector: u64,
    pub market_id: [u8; 32],
    pub outcome: u8,
    pub observed_at: u64,
    pub value_hash: [u8; 32],
    pub spec_hash: [u8; 32],
}

#[event]
pub struct ProposedL1 {
    pub market_id: [u8; 32],
    pub outcome: u8,
    pub observed_at: u64,
    pub value_hash: [u8; 32],
    pub evidence_hash: [u8; 32],
}

#[event_cpi]
#[derive(Accounts)]
pub struct OnReport<'info> {
    /// CHECK: authenticate verifies the pinned state key and its program owner.
    pub forwarder_state: UncheckedAccount<'info>,
    pub forwarder_authority: Signer<'info>,
    #[account(seeds = [ORACLE_SEED], bump = config.bump)]
    pub config: Box<Account<'info, OracleConfig>>,
    #[account(seeds = [MARKET_CORE_SEED, core.market_id.as_ref()], bump = core.bump)]
    pub core: Box<Account<'info, MarketCore>>,
    #[account(mut, seeds = [RESOLUTION_SEED, core.market_id.as_ref()], bump = resolution.bump)]
    pub resolution: Box<Account<'info, Resolution>>,
    #[account(seeds = [TRUST_SET_SEED, &resolution.trust_set_id.to_le_bytes()], bump = trust_set.bump)]
    pub trust_set: Box<Account<'info, TrustSet>>,
    /// CHECK: the sysvar authenticates the mock forwarder's top-level transmitter.
    #[account(address = solana_sdk_ids::sysvar::instructions::ID)]
    pub instructions: UncheckedAccount<'info>,
}

impl OnReport<'_> {
    fn authenticate(&self, metadata: &[u8], remaining: &[AccountInfo]) -> Result<()> {
        let owner = self.forwarder_state.owner;
        let state = self.forwarder_state.key();
        let cfg = &self.config;
        let set = &self.trust_set;
        let authority = Pubkey::find_program_address(
            &[b"forwarder", state.as_ref(), crate::ID.as_ref()],
            owner,
        )
        .0;
        require_keys_eq!(
            authority,
            self.forwarder_authority.key(),
            OracleError::Unauthorized
        );
        if cfg.sim_mode && *owner == cfg.sim_forwarder {
            require!(
                !set.cfg.production && state == cfg.sim_forwarder_state,
                OracleError::Unauthorized
            );
            let [relayer] = remaining else {
                return err!(OracleError::Unauthorized);
            };
            let sysvar = self.instructions.to_account_info();
            let i = load_instruction_at_checked(
                usize::from(load_current_index_checked(&sysvar)?),
                &sysvar,
            )?;
            require_keys_eq!(i.program_id, *owner, OracleError::Unauthorized);
            // Both the real and mock forwarder strip signer privileges from extra accounts.
            // The mock report instruction itself requires account 1 (transmitter) to sign.
            let signer = i
                .accounts
                .get(1)
                .filter(|m| m.is_signer)
                .ok_or(OracleError::Unauthorized)?;
            let (key, bump) = Pubkey::find_program_address(
                &[SIM_RELAYER_SEED, signer.pubkey.as_ref()],
                &crate::ID,
            );
            require_keys_eq!(key, relayer.key(), OracleError::Unauthorized);
            require_keys_eq!(*relayer.owner, crate::ID, OracleError::Unauthorized);
            let entry = SimRelayer::try_deserialize(&mut &relayer.try_borrow_data()?[..])?;
            require!(
                entry.allowed && entry.bump == bump,
                OracleError::Unauthorized
            );
            return Ok(());
        }
        require_keys_eq!(*owner, set.cfg.forwarder, OracleError::Unauthorized);
        require_keys_eq!(state, set.cfg.forwarder_state, OracleError::Unauthorized);
        require!(set.cfg.production, OracleError::ProductionSetRequired);
        require!(remaining.is_empty(), OracleError::BadArgument);
        require!(metadata.len() == 64, OracleError::BadMetadata);
        let accepted = set
            .cfg
            .workflow_ids
            .iter()
            .zip(set.workflow_id_revoked)
            .any(|(id, revoked)| !revoked && *id != [0; 32] && id[..] == metadata[..32]);
        require!(
            accepted
                && set.cfg.workflow_owner[..] == metadata[42..62]
                && (set.cfg.workflow_name == [0; 10]
                    || set.cfg.workflow_name[..] == metadata[32..42]),
            OracleError::WrongWorkflow
        );
        Ok(())
    }
}

pub fn run_on_report(ctx: Context<OnReport>, metadata: Vec<u8>, report: Vec<u8>) -> Result<()> {
    let bad = |n| coded(OracleError::BadReport, "BadReport", n);
    let p = ReportV1::try_from_slice(&report).map_err(|_| bad(1))?;
    let a = &mut *ctx.accounts;
    require!(p.market_id == a.core.market_id, OracleError::BadArgument);
    if a.resolution.state != S_L1_PENDING {
        return Err(coded(
            OracleError::WrongState,
            "WrongState",
            a.resolution.state,
        ));
    }
    a.authenticate(&metadata, ctx.remaining_accounts)?;
    if p.version != 1 {
        return Err(bad(1));
    }
    if p.chain_selector != a.config.cre_chain_selector {
        return Err(bad(2));
    }
    if !matches!(p.outcome, 1 | 2) {
        return Err(bad(4));
    }
    if p.spec_hash != a.core.spec_hash {
        return Err(bad(5));
    }
    if p.observed_at < a.resolution.l1_observable_from || p.observed_at > now()? {
        return Err(bad(6));
    }
    let evidence_hash = crate::keccak(&[&report]);
    let r = &mut a.resolution;
    r.proposed = p.outcome;
    r.path = PATH_L1;
    r.evidence_hash = evidence_hash;
    r.value_hash = p.value_hash;
    r.state = S_PROPOSED;
    emit_cpi!(StateChanged {
        market_id: p.market_id,
        from: S_L1_PENDING,
        to: S_PROPOSED
    });
    emit_cpi!(ProposedL1 {
        market_id: p.market_id,
        outcome: p.outcome,
        observed_at: p.observed_at,
        value_hash: p.value_hash,
        evidence_hash
    });
    Ok(())
}
