//! Helpers for the CP05 capacity, backstop and batched-rollover instructions, and a live market
//! with funded traders.
#![allow(dead_code, clippy::arithmetic_side_effects)]

use super::*;

pub fn backstop_pda() -> Pk {
    pda(&[b"backstop"])
}
pub fn backstop_token_pda() -> Pk {
    pda(&[b"backstop", b"token"])
}
pub fn backstop_ledger_pda(market: &Pk) -> Pk {
    pda(&[b"backstop", market.as_ref()])
}

impl Env {
    /// A seeded (10,000 USDC reserve), activated market of capacity `cap` with `n` traders of
    /// `usdc` each, the index fed for a minute at 0.5.
    pub fn live_market(
        &mut self,
        id_byte: u8,
        cap: u32,
        n: usize,
        usdc: u64,
    ) -> (MarketKeys, Vec<Keypair>) {
        let k = self.new_market(id_byte, cap);
        let (lp, lp_t) = self.fast_wallet(10_000);
        let ixs = [
            self.ix_deposit(&lp.pubkey(), &lp_t, 10_000 * USDC),
            self.ix_allocate_reserve(&lp.pubkey(), &k, 10_000 * USDC),
        ];
        self.ok("deposit+allocate_reserve", &ixs, &[&lp]);
        let gov = self.governance.insecure_clone();
        let i = self.ix_activate_market(&gov.pubkey(), &k);
        self.ok("activate_market", &[i], &[&gov]);
        let ws = self.traders(&k, n, usdc);
        let t0 = self.now();
        self.feed(&k, t0, t0 + 60, Q / 2);
        (k, ws)
    }

    /// `n` new traders registered on `k` with `usdc` each.
    pub fn traders(&mut self, k: &MarketKeys, n: usize, usdc: u64) -> Vec<Keypair> {
        let mut ws = Vec::new();
        for _ in 0..n {
            let (w, t) = self.fast_wallet(usdc);
            let ixs = [
                self.ix_deposit(&w.pubkey(), &t, usdc * USDC),
                self.ix_allocate(&w.pubkey(), k, usdc * USDC),
            ];
            self.ok("deposit+allocate", &ixs, &[&w]);
            ws.push(w);
        }
        ws
    }

    pub fn ix_grow_book(&self, payer: &Pk, k: &MarketKeys, slots: u32) -> Instruction {
        ix(
            eros_engine::accounts::GrowBook {
                payer: *payer,
                market: k.market,
                book: k.book.pubkey(),
                system_program: solana_sdk_ids::system_program::id(),
            },
            eros_engine::instruction::GrowBook { slots },
        )
    }

    pub fn ix_backstop_fund(
        &self,
        allocator: &Pk,
        from: &Pk,
        k: &MarketKeys,
        atoms: u64,
    ) -> Instruction {
        ix(
            eros_engine::accounts::BackstopFund {
                allocator: *allocator,
                global: global_pda(),
                market: k.market,
                backstop_ledger: backstop_ledger_pda(&k.market),
                backstop: backstop_pda(),
                backstop_token: backstop_token_pda(),
                allocator_token: *from,
                mint: self.mint,
                token_program: spl_token::ID,
                system_program: solana_sdk_ids::system_program::id(),
            },
            eros_engine::instruction::BackstopFund { atoms },
        )
    }

    /// `roll_pages` with the market's current (epoch, work, cursor) as the expectation.
    pub fn ix_roll_pages_now(&self, k: &MarketKeys, max_pages: u8) -> Instruction {
        let a = self.engine(&k.market).acct;
        self.ix_keep(
            k,
            eros_engine::instruction::RollPages {
                expected_epoch: a.epoch.id,
                expected_work: a.work,
                expected_cursor: a.cursor,
                max_pages,
            },
        )
    }

    /// The order id a successful `place_order` returned.
    pub fn rest_order(&mut self, w: &Keypair, k: &MarketKeys, p: eros_engine::PlaceArgs) -> u32 {
        let i = self.ix_place(&w.pubkey(), k, p);
        let m = self.ok("place_order (rest)", &[i], &[w]);
        u32::from_le_bytes(returned(&m)[..4].try_into().unwrap())
    }
}
