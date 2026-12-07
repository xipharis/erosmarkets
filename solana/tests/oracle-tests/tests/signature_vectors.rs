//! The independent TS signer fixes the bytes; the runtime verifies its signatures and the
//! Rust verifier binds the same payload/domain and only accepts self-contained offsets.
use anchor_lang::{prelude::AccountInfo, AnchorDeserialize};
use eros_oracle::{sig, PanelResult, ReviewedProposal};
use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::{BorrowedInstruction, Instruction};
use solana_instructions_sysvar::{construct_instructions_data, store_current_index_checked};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signer::Signer;
use solana_transaction::Transaction;

fn bytes(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
        .collect()
}

fn signers(ix: &Instruction, message: &[u8; 32]) -> anchor_lang::Result<Vec<Address>> {
    let mut data = construct_instructions_data(&[
        BorrowedInstruction {
            program_id: &ix.program_id,
            accounts: vec![],
            data: &ix.data,
        },
        BorrowedInstruction {
            program_id: &eros_oracle::ID,
            accounts: vec![],
            data: &[],
        },
    ]);
    store_current_index_checked(&mut data, 1).unwrap();
    let mut lamports = 0;
    let info = AccountInfo::new(
        &solana_sdk_ids::sysvar::instructions::ID,
        false,
        false,
        &mut lamports,
        &mut data,
        &solana_sdk_ids::sysvar::ID,
        false,
    );
    sig::signers(&info, message)
}

#[test]
fn independent_ts_signatures_bind_payload_key_domain_and_offsets() {
    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../../programs/eros-oracle/vectors/signatures.json"
    ))
    .unwrap();
    let mut svm = LiteSVM::new();
    let payer = Keypair::new();
    svm.airdrop(&payer.pubkey(), 10_000_000_000).unwrap();
    for v in vectors["vectors"].as_array().unwrap() {
        let read = |name| bytes(v[name].as_str().unwrap());
        assert_eq!(read("program"), eros_oracle::ID.as_ref());
        let purpose = v["purpose"].as_str().unwrap().as_bytes();
        let tag: [u8; 32] = read("cluster").try_into().unwrap();
        let payload = read("payload");
        let digest = |payload: &[u8], tag: &[u8; 32]| {
            if purpose == sig::PANEL_PURPOSE {
                sig::message(purpose, tag, &PanelResult::try_from_slice(payload).unwrap()).unwrap()
            } else {
                sig::message(
                    purpose,
                    tag,
                    &ReviewedProposal::try_from_slice(payload).unwrap(),
                )
                .unwrap()
            }
        };
        let message = digest(&payload, &tag);
        assert_eq!(message.as_slice(), read("message"));
        let key = read("public_key");
        let mut data = vec![1, 0];
        for n in [48u16, u16::MAX, 16, u16::MAX, 112, 32, u16::MAX] {
            data.extend(n.to_le_bytes());
        }
        data.extend(&key);
        data.extend(read("signature"));
        data.extend(message);
        let ix = Instruction::new_with_bytes(solana_sdk_ids::ed25519_program::ID, &data, vec![]);
        let send = |svm: &mut LiteSVM, ix: &Instruction| {
            let tx = Transaction::new(
                &[&payer],
                Message::new(std::slice::from_ref(ix), Some(&payer.pubkey())),
                svm.latest_blockhash(),
            );
            let result = svm.send_transaction(tx).map_err(|e| e.err);
            svm.expire_blockhash();
            result
        };
        send(&mut svm, &ix).expect("TS signature accepted by real Ed25519 precompile");
        assert_eq!(
            signers(&ix, &message).unwrap(),
            [Address::try_from(key.as_slice()).unwrap()]
        );
        let mut other_payload = payload.clone();
        other_payload[0] ^= 1;
        assert!(signers(&ix, &digest(&other_payload, &tag)).is_err());
        let mut other_domain = tag;
        other_domain[0] ^= 1;
        assert!(signers(&ix, &digest(&payload, &other_domain)).is_err());
        let mut other_key = ix.clone();
        other_key.data[16] ^= 1;
        assert!(send(&mut svm, &other_key).is_err());
        let mut referenced_offset = ix.clone();
        referenced_offset.data[4..6].copy_from_slice(&0u16.to_le_bytes());
        send(&mut svm, &referenced_offset)
            .expect("runtime permits an explicit instruction reference");
        assert!(
            signers(&referenced_offset, &message).is_err(),
            "oracle requires self-contained signature offsets"
        );
    }
}
