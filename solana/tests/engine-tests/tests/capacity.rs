//! SD-06: the trader table grows one row per registration up to the EVM `maxTraders = 1024`;
//! trader 1025 is rejected like on EVM and leaves nothing behind. The 1024th registration scans
//! every row before it registers (no owner hint exists yet): its CU is the worst case.
mod support;

use eros_engine::state::*;
use solana_signer::Signer;
use support::*;

#[test]
fn trader_1025_is_rejected_like_evm() {
    let mut env = Env::new();
    env.init_global();
    let k = env.new_market(1, 64);
    for n in 1..=1025u32 {
        let (w, t) = env.fast_wallet(10);
        let ixs = [
            env.ix_deposit(&w.pubkey(), &t, 10 * USDC),
            env.ix_allocate(&w.pubkey(), &k, 10 * USDC),
        ];
        if n <= 1024 {
            let name = if n == 1024 {
                "allocate (1024th, full scan)"
            } else {
                "allocate (register)"
            };
            env.ok(name, &ixs, &[&w]);
        } else {
            env.fails("allocate", &ixs, &[&w], "BadState");
            assert!(env
                .svm
                .get_account(&trader_pda(&k.market, &w.pubkey()))
                .is_none());
            assert_eq!(env.free_atoms(&w.pubkey()), 0, "the deposit reverted too");
        }
    }
    assert_eq!(env.zc::<TraderTable>(&k.traders.pubkey()).rows, 1024);
    assert_eq!(env.data(&k.traders.pubkey()).len(), table_bytes(1024));
    assert_eq!(env.engine(&k.market).acct.participant_count, 1024);
    let cu = env.cu["allocate (1024th, full scan)"];
    println!("1024th registration: {cu} CU");
    assert!(cu < u64::from(CU_LIMIT));
}
