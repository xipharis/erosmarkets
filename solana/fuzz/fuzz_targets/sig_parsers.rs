//! The two Ed25519-precompile introspection decoders: eros-oracle `sig::signers` (panel and
//! committee signatures) and eros-engine `verified_signer` (index observations). Arbitrary bytes
//! become the precompile instruction before the caller in a real instructions-sysvar layout.
//! Neither may panic, and whatever they accept must point only into that instruction's own data
//! and carry the exact 32-byte message.
#![no_main]
#![allow(clippy::arithmetic_side_effects)]

use anchor_lang::prelude::{AccountInfo, Pubkey};
use libfuzzer_sys::fuzz_target;
use solana_instruction::BorrowedInstruction;
use solana_instructions_sysvar::construct_instructions_data;

fuzz_target!(|data: &[u8]| {
    if data.len() < 33 {
        return;
    }
    let (msg, ix_data) = data.split_at(32);
    let msg: [u8; 32] = msg.try_into().unwrap();
    // The flag byte picks the precompile or another program, to exercise the program-id check.
    let precompile = ix_data[0] & 1 == 0;
    let ed = solana_sdk_ids::ed25519_program::ID;
    let other = Pubkey::new_from_array([7; 32]);
    let me = Pubkey::new_from_array([9; 32]);
    let ixs = [
        BorrowedInstruction {
            program_id: if precompile { &ed } else { &other },
            accounts: vec![],
            data: &ix_data[1..],
        },
        BorrowedInstruction {
            program_id: &me,
            accounts: vec![],
            data: &[],
        },
    ];
    let mut sysvar = construct_instructions_data(&ixs);
    let n = sysvar.len();
    sysvar[n - 2..].copy_from_slice(&1u16.to_le_bytes());
    let key = solana_sdk_ids::sysvar::instructions::ID;
    let owner = solana_sdk_ids::sysvar::ID;
    let mut lamports = 0u64;
    let info = AccountInfo::new(
        &key,
        false,
        false,
        &mut lamports,
        &mut sysvar,
        &owner,
        false,
    );
    let d = &ix_data[1..];
    if let Ok(keys) = eros_oracle::sig::signers(&info, &msg) {
        assert!(precompile);
        assert_eq!(keys.len(), usize::from(d[0]));
    }
    if let Ok((_key, digest)) = eros_engine::instructions::keeper::verified_signer(&info) {
        assert!(precompile && d[0] == 1);
        // The digest is 32 bytes of this instruction's own data.
        assert!(d.windows(32).any(|w| w == digest));
    }
});
