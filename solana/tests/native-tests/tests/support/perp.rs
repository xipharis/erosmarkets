//! Existing engine instructions composed with the oracle's real listing fixture.
use super::oracle::{
    world::{engine_pda, Live},
    Env, Pk, CLUSTER_TAG,
};
use anchor_lang::{AnchorSerialize, InstructionData, ToAccountMetas};
use anchor_spl::token::spl_token;
use eros_engine::{accounts, instruction as ixn};
use sha2::{Digest, Sha256};
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_signer::Signer;

pub fn ix(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: eros_engine::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

pub fn core(l: &Live) -> accounts::MarketCore {
    accounts::MarketCore {
        market: l.market,
        traders: l.traders,
        observations: l.observations,
        reserve: l.reserve,
    }
}

pub fn custody(mint: Pk) -> accounts::Custody {
    accounts::Custody {
        global: engine_pda(&[b"global"]),
        collateral_vault: engine_pda(&[b"collateral_vault"]),
        vault_token: engine_pda(&[b"collateral_vault", b"token"]),
        mint,
        token_program: spl_token::ID,
    }
}

pub fn keep(l: &Live, data: impl InstructionData) -> Instruction {
    ix(
        accounts::Keep {
            core: core(l),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        data,
    )
}

pub fn read(l: &Live, data: impl InstructionData) -> Instruction {
    ix(
        accounts::Read {
            core: accounts::ReadCore {
                market: l.market,
                traders: l.traders,
                observations: l.observations,
                reserve: l.reserve,
            },
        },
        data,
    )
}

pub fn deposit(env: &mut Env, owner: &Keypair, token: Pk, atoms: u64) {
    env.fund(owner.pubkey(), 1_000_000_000);
    let i = ix(
        accounts::Deposit {
            owner: owner.pubkey(),
            custody: custody(env.usdc),
            owner_token: token,
            vault_account: engine_pda(&[b"vault_account", owner.pubkey().as_ref()]),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::Deposit { atoms },
    );
    env.ok("perp deposit", &[i], &[owner]);
}

pub fn allocate(env: &mut Env, l: &Live, owner: &Keypair, atoms: u64) {
    let i = ix(
        accounts::Allocate {
            owner: owner.pubkey(),
            core: core(l),
            global: engine_pda(&[b"global"]),
            vault_account: engine_pda(&[b"vault_account", owner.pubkey().as_ref()]),
            trader_index: engine_pda(&[b"trader", l.market.as_ref(), owner.pubkey().as_ref()]),
            system_program: solana_sdk_ids::system_program::id(),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::Allocate { atoms },
    );
    env.ok("perp allocate", &[i], &[owner]);
}

pub fn seed_and_activate(env: &mut Env, l: &Live) {
    let lp = super::oracle::kp();
    let mint = env.usdc;
    let token = env.token_account(&mint, &lp.pubkey(), 10_000_000_000);
    deposit(env, &lp, token, 10_000_000_000);
    let i = ix(
        accounts::AllocateReserve {
            owner: lp.pubkey(),
            core: core(l),
            vault_account: engine_pda(&[b"vault_account", lp.pubkey().as_ref()]),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::AllocateReserve {
            atoms: 10_000_000_000,
        },
    );
    env.ok("perp allocate reserve", &[i], &[&lp]);
    let gov = env.governance.insecure_clone();
    let i = ix(
        accounts::ActivateMarket {
            governance: gov.pubkey(),
            core: core(l),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::ActivateMarket {},
    );
    env.ok("perp activate", &[i], &[&gov]);
}

pub fn observe(
    env: &mut Env,
    l: &Live,
    signer: &Keypair,
    observation: eros_engine::ObservationArgs,
) {
    let mut domain = Sha256::new();
    domain.update(b"eros:");
    domain.update(b"observation");
    domain.update(eros_engine::ID.as_ref());
    domain.update(CLUSTER_TAG);
    domain.update(1u32.to_le_bytes());
    let mut body = Vec::new();
    observation.serialize(&mut body).unwrap();
    assert_eq!(body.len(), 280);
    let mut digest = Sha256::new();
    digest.update(domain.finalize());
    digest.update(body);
    let digest: [u8; 32] = digest.finalize().into();
    let signature = signer.sign_message(&digest);
    let verify = solana_ed25519_program::new_ed25519_instruction_with_signature(
        &digest,
        &signature.as_ref().try_into().unwrap(),
        &signer.pubkey().to_bytes(),
    );
    let submit = ix(
        accounts::SubmitObservation {
            core: core(l),
            instructions: solana_sdk_ids::sysvar::instructions::ID,
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::SubmitObservation { obs: observation },
    );
    env.ok("DEX publisher -> engine", &[verify, submit], &[]);
}

pub fn place(env: &mut Env, l: &Live, owner: &Keypair, buy: bool, kind: u8) {
    let i = ix(
        accounts::Trade {
            owner: owner.pubkey(),
            core: core(l),
            book: l.book,
            trader_index: engine_pda(&[b"trader", l.market.as_ref(), owner.pubkey().as_ref()]),
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::PlaceOrder {
            args: eros_engine::PlaceArgs {
                kind,
                is_buy: buy,
                reduce_only: false,
                tick: 500,
                size: 10,
                max_fills: eros_engine::state::DEFAULT_MAX_FILLS,
                expiry_slot: 0,
            },
        },
    );
    env.ok("perp trade", &[i], &[owner]);
}

pub fn prepare(env: &mut Env, l: &Live) {
    let global: eros_engine::state::Global = env.anchor(&engine_pda(&[b"global"]));
    for _ in 0..3 {
        let i = keep(l, ixn::PrepareSnapshotChunk { max_accounts: 2 });
        if env.ok("perp snapshot", &[i], &[]).return_data.data[16] == 1 {
            break;
        }
    }
    for _ in 0..3 {
        let i = ix(
            accounts::PreparePayout {
                core: core(l),
                global: engine_pda(&[b"global"]),
                collateral_vault: engine_pda(&[b"collateral_vault"]),
                treasury_vault: engine_pda(&[b"vault_account", global.treasury.as_ref()]),
                event_authority: engine_pda(&[b"__event_authority"]),
                program: eros_engine::ID,
            },
            ixn::PreparePayoutChunk { max_accounts: 2 },
        );
        if env.ok("perp payout", &[i], &[]).return_data.data[16] == 1 {
            break;
        }
    }
    env.ok(
        "perp finish preparation",
        &[keep(l, ixn::FinishPreparation {})],
        &[],
    );
}

pub fn claim(env: &mut Env, l: &Live, owner: Pk, token: Pk) {
    let i = ix(
        accounts::Claim {
            owner,
            core: core(l),
            custody: custody(env.usdc),
            owner_token: token,
            event_authority: engine_pda(&[b"__event_authority"]),
            program: eros_engine::ID,
        },
        ixn::Claim {},
    );
    env.ok("perp claim", &[i], &[]);
}
