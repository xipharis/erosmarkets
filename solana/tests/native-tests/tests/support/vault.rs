//! Shared instruction builders for the native vault journeys.
use super::oracle::{kp, pda, Env, Pk};
use super::{native_ix, native_pda};
use anchor_lang::InstructionData;
use anchor_spl::token::spl_token;
use eros_math::U256;
use eros_native::{accounts, instruction as ixn};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_signer::Signer;

pub const INITIAL_CASH: u64 = 1_000_000;

pub struct Vault {
    pub id: [u8; 32],
    pub vault: Pk,
    pub escrow: Pk,
    pub yes: Pk,
    pub no: Pk,
    pub collateral: Pk,
    pub core: Pk,
    pub market: Pk,
}

impl Vault {
    pub fn new(id: [u8; 32], collateral: Pk, market: Pk) -> Self {
        Self {
            id,
            vault: native_pda(&[eros_native::VAULT_SEED, &id]),
            escrow: native_pda(&[eros_native::ESCROW_SEED, &id]),
            yes: native_pda(&[eros_native::YES_SEED, &id]),
            no: native_pda(&[eros_native::NO_SEED, &id]),
            collateral,
            core: pda(&[eros_oracle::MARKET_CORE_SEED, &id]),
            market,
        }
    }

    pub fn create(
        &self,
        e: &Env,
        rules_hash: [u8; 32],
        scheduled_t: u64,
        cap: U256,
    ) -> Instruction {
        native_ix(
            accounts::CreateOutcomeVault {
                payer: e.payer.pubkey(),
                governance: e.governance.pubkey(),
                config: native_pda(&[eros_native::CONFIG_SEED]),
                vault: self.vault,
                collateral: self.collateral,
                yes: self.yes,
                no: self.no,
                escrow: self.escrow,
                token_program: spl_token::ID,
                system_program: solana_sdk_ids::system_program::id(),
            },
            ixn::CreateOutcomeVault {
                market_id: self.id,
                rules_hash,
                scheduled_t,
                issuance_cap: cap.to_le_bytes(),
            },
        )
    }

    pub fn bind(&self) -> Instruction {
        native_ix(
            accounts::BindMarket {
                config: native_pda(&[eros_native::CONFIG_SEED]),
                vault: self.vault,
                registry_core: self.core,
                market: self.market,
                event_authority: native_pda(&[b"__event_authority"]),
                program: eros_native::ID,
            },
            ixn::BindMarket {},
        )
    }

    pub fn split(&self, owner: &Holder, receiver: &Holder, market: Pk, atoms: u64) -> Instruction {
        native_ix(
            accounts::SplitSets {
                owner: owner.key.pubkey(),
                vault: self.vault,
                collateral: self.collateral,
                yes: self.yes,
                no: self.no,
                escrow: self.escrow,
                collateral_from: owner.cash,
                yes_to: receiver.claims[0],
                no_to: receiver.claims[1],
                market,
                token_program: spl_token::ID,
                event_authority: native_pda(&[b"__event_authority"]),
                program: eros_native::ID,
            },
            ixn::Split { atoms },
        )
    }

    pub fn burn(
        &self,
        owner: &Holder,
        receiver: &Holder,
        data: impl InstructionData,
    ) -> Instruction {
        native_ix(
            accounts::BurnSets {
                owner: owner.key.pubkey(),
                vault: self.vault,
                collateral: self.collateral,
                yes: self.yes,
                no: self.no,
                escrow: self.escrow,
                yes_from: owner.claims[0],
                no_from: owner.claims[1],
                collateral_to: receiver.cash,
                token_program: spl_token::ID,
                event_authority: native_pda(&[b"__event_authority"]),
                program: eros_native::ID,
            },
            data,
        )
    }

    pub fn sync(&self, market: Pk) -> Instruction {
        native_ix(
            accounts::SyncResolution {
                vault: self.vault,
                market,
                event_authority: native_pda(&[b"__event_authority"]),
                program: eros_native::ID,
            },
            ixn::SyncResolution {},
        )
    }

    pub fn issuance(&self, market: Pk) -> Instruction {
        native_ix(
            accounts::ReadIssuance {
                vault: self.vault,
                market,
            },
            ixn::ViewIssuanceOpen {},
        )
    }

    pub fn value(&self, yes: U256, no: U256) -> Instruction {
        native_ix(
            accounts::ReadVault { vault: self.vault },
            ixn::ViewRedeemValue {
                yes_atoms: yes.to_le_bytes(),
                no_atoms: no.to_le_bytes(),
            },
        )
    }
}

pub struct Holder {
    pub key: Keypair,
    pub cash: Pk,
    pub claims: [Pk; 2],
}

impl Holder {
    pub fn new(e: &mut Env, v: &Vault) -> Self {
        let key = kp();
        Self {
            cash: e.token_account(&v.collateral, &key.pubkey(), INITIAL_CASH),
            claims: [v.yes, v.no].map(|mint| e.token_account(&mint, &key.pubkey(), 0)),
            key,
        }
    }
}
