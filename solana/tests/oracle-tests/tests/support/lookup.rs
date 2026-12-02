//! Real address lookup table program instructions and signed v0 transactions for packet boundaries.
use super::*;
use solana_address_lookup_table_interface::instruction::{
    create_lookup_table, extend_lookup_table,
};
use solana_message::{v0, AddressLookupTableAccount, VersionedMessage};
use solana_transaction::versioned::VersionedTransaction;
use std::collections::BTreeSet;

pub const PACKET_BYTES: usize = 1232;

pub fn create_table(env: &mut Env, ixs: &[Instruction]) -> AddressLookupTableAccount {
    let payer = env.payer.pubkey();
    let addresses: BTreeSet<_> = ixs
        .iter()
        .flat_map(|i| i.accounts.iter().filter(|a| !a.is_signer).map(|a| a.pubkey))
        .collect();
    let addresses = Vec::from_iter(addresses);
    // Slot zero is in the initial LiteSVM SlotHashes history, including after Env advances Clock.
    let (create, key) = create_lookup_table(payer, payer, 0);
    let extend = extend_lookup_table(key, payer, Some(payer), addresses.clone());
    env.ok("create and extend lookup table", &[create, extend], &[]);
    env.next_slot();
    AddressLookupTableAccount { key, addresses }
}

pub fn signed(
    env: &Env,
    ixs: &[Instruction],
    extra_signers: &[&Keypair],
    table: Option<&AddressLookupTableAccount>,
) -> VersionedTransaction {
    let payer = env.payer.pubkey();
    let mut instructions = vec![compute_budget(CU_LIMIT)];
    instructions.extend_from_slice(ixs);
    let block = env.svm.latest_blockhash();
    let msg = match table {
        Some(table) => {
            let msg =
                v0::Message::try_compile(&payer, &instructions, std::slice::from_ref(table), block)
                    .unwrap();
            assert_eq!(msg.address_table_lookups.len(), 1);
            VersionedMessage::V0(msg)
        }
        None => VersionedMessage::Legacy(Message::new_with_blockhash(
            &instructions,
            Some(&payer),
            &block,
        )),
    };
    let mut signers = vec![&env.payer];
    signers.extend_from_slice(extra_signers);
    VersionedTransaction::try_new(msg, &signers).unwrap()
}

pub fn packet_bytes(tx: &VersionedTransaction) -> usize {
    bincode::serialize(tx).unwrap().len()
}

pub fn send(env: &mut Env, tx: VersionedTransaction) -> TxResult {
    let size = packet_bytes(&tx);
    assert!(size <= PACKET_BYTES, "transaction is {size} bytes");
    let result = env.svm.send_transaction(tx);
    env.svm.expire_blockhash();
    if let Ok(meta) = &result {
        cu::record(meta);
    }
    result
}
