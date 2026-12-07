//! Run against the matching default or testnet SBF artifact.
mod support;

#[cfg(feature = "testnet")]
#[test]
fn anyone_can_mint_a_capped_amount_to_another_wallet() {
    use anchor_spl::token::spl_token::{self, instruction::AuthorityType, state::Account};
    use solana_program_pack::Pack;
    use solana_signer::Signer;
    use support::*;

    let mut env = Env::new();
    env.initialize();
    let mint = env.usdc;
    let authority = pda(&[eros_oracle::FAUCET_SEED]);
    let recipient = env.token_account(&mint, &kp().pubkey(), 0);
    let previous = env.mint_auth.insecure_clone();
    let set_authority = |mint, previous_key| {
        spl_token::instruction::set_authority(
            &spl_token::ID,
            &mint,
            Some(&authority),
            AuthorityType::MintTokens,
            &previous_key,
            &[],
        )
        .unwrap()
    };
    let faucet = |usdc, destination, amount| {
        ix(
            eros_oracle::accounts::Faucet {
                config: config_pda(),
                usdc,
                destination,
                faucet_authority: authority,
                token_program: spl_token::ID,
            },
            eros_oracle::instruction::Faucet { amount },
        )
    };
    env.fails(
        "wrong mint authority",
        &[faucet(mint, recipient, 1)],
        &[],
        "ConstraintMintMintAuthority",
    );
    env.ok(
        "give faucet mint authority",
        &[set_authority(mint, previous.pubkey())],
        &[&previous],
    );
    let other = env.new_mint(6);
    let other_token = env.token_account(&other, &kp().pubkey(), 0);
    env.fails(
        "unconfigured mint",
        &[faucet(other, other_token, 1)],
        &[],
        "ConstraintHasOne",
    );
    env.fails(
        "wrong destination mint",
        &[faucet(mint, other_token, 1)],
        &[],
        "ConstraintTokenMint",
    );
    let cap = 100_000_000_000;
    env.fails(
        "over cap",
        &[faucet(mint, recipient, cap + 1)],
        &[],
        "AboveFaucetCap",
    );
    let result = env.ok("at cap", &[faucet(mint, recipient, cap)], &[]);
    assert_eq!(Account::unpack(&env.data(&recipient)).unwrap().amount, cap);
    println!("faucet CU {}", result.compute_units_consumed);

    // Decimals are immutable in SPL. Bind an independent deployment to a misconfigured mint.
    let mut wrong = Env::new();
    wrong.usdc = wrong.new_mint(9);
    wrong.initialize();
    let misconfigured = wrong.usdc;
    let dest = wrong.token_account(&misconfigured, &kp().pubkey(), 0);
    let wrong_auth = wrong.mint_auth.insecure_clone();
    wrong.ok(
        "give faucet authority on nine-decimal mint",
        &[set_authority(misconfigured, wrong_auth.pubkey())],
        &[&wrong_auth],
    );
    wrong.fails(
        "wrong decimals",
        &[faucet(misconfigured, dest, 1)],
        &[],
        "ConstraintMintDecimals",
    );
}

#[cfg(not(feature = "testnet"))]
#[test]
fn default_program_rejects_the_faucet_discriminator() {
    use sha2::{Digest, Sha256};
    use solana_instruction::Instruction;
    use support::*;

    let mut env = Env::new();
    let mut data = Sha256::digest(b"global:faucet")[..8].to_vec();
    data.extend_from_slice(&1_u64.to_le_bytes());
    env.fails(
        "faucet excluded",
        &[Instruction::new_with_bytes(id(), &data, vec![])],
        &[],
        "InstructionFallbackNotFound",
    );
}
