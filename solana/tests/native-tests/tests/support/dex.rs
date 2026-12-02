//! Instructions from the pinned OpenBook IDL. Every operation executes the pinned official OpenBook SBF.
use super::oracle::{kp, Env, Pk};
use anchor_lang::solana_program::system_instruction;
use anchor_spl::{associated_token, token::spl_token};
use sha2::{Digest, Sha256};
use solana_instruction::{AccountMeta as Meta, Instruction};
use solana_keypair::Keypair;
use solana_signer::Signer;

fn instruction(name: &str, args: &[u8], accounts: Vec<Meta>) -> Instruction {
    let mut data = Sha256::digest(format!("global:{name}").as_bytes())[..8].to_vec();
    data.extend_from_slice(args);
    Instruction {
        program_id: eros_dex::ID,
        accounts,
        data,
    }
}

fn string(value: &str) -> Vec<u8> {
    let mut bytes = u32::try_from(value.len()).unwrap().to_le_bytes().to_vec();
    bytes.extend_from_slice(value.as_bytes());
    bytes
}

pub struct DexMarket {
    pub market: Pk,
    pub bids: Pk,
    pub asks: Pk,
    pub event_heap: Pk,
    pub authority: Pk,
    pub base_vault: Pk,
    pub quote_vault: Pk,
}

impl DexMarket {
    pub fn create(env: &mut Env, base: Pk, quote: Pk) -> Self {
        let market = kp();
        let bids = kp();
        let asks = kp();
        let events = kp();
        // Pinned OpenBook account sizes, including their Anchor discriminator.
        let create: Vec<_> = [(&bids, 90_952usize), (&asks, 90_952), (&events, 91_288)]
            .into_iter()
            .map(|(key, len)| {
                system_instruction::create_account(
                    &env.payer.pubkey(),
                    &key.pubkey(),
                    env.svm.minimum_balance_for_rent_exemption(len),
                    u64::try_from(len).unwrap(),
                    &eros_dex::ID,
                )
            })
            .collect();
        env.ok(
            "openbook book allocation",
            &create,
            &[&bids, &asks, &events],
        );
        let authority =
            Pk::find_program_address(&[b"Market", market.pubkey().as_ref()], &eros_dex::ID).0;
        let base_vault = associated_token::get_associated_token_address(&authority, &base);
        let quote_vault = associated_token::get_associated_token_address(&authority, &quote);
        let event_authority = Pk::find_program_address(&[b"__event_authority"], &eros_dex::ID).0;
        let mut args = string("CP08");
        // OracleConfigParams: zero confFilter bits, None staleness. There are no price oracles.
        args.extend_from_slice(&0u32.to_le_bytes());
        args.push(0);
        for value in [eros_dex::QUOTE_LOT_SIZE, eros_dex::BASE_LOT_SIZE, 0, 0, 0] {
            args.extend_from_slice(&value.to_le_bytes());
        }
        let absent = Meta::new_readonly(eros_dex::ID, false);
        let ix = instruction(
            "create_market",
            &args,
            vec![
                Meta::new(market.pubkey(), true),
                Meta::new_readonly(authority, false),
                Meta::new(bids.pubkey(), false),
                Meta::new(asks.pubkey(), false),
                Meta::new(events.pubkey(), false),
                Meta::new(env.payer.pubkey(), true),
                Meta::new(base_vault, false),
                Meta::new(quote_vault, false),
                Meta::new_readonly(base, false),
                Meta::new_readonly(quote, false),
                Meta::new_readonly(solana_sdk_ids::system_program::id(), false),
                Meta::new_readonly(spl_token::ID, false),
                Meta::new_readonly(associated_token::ID, false),
                absent.clone(),
                absent.clone(),
                Meta::new_readonly(env.governance.pubkey(), false),
                absent.clone(),
                absent.clone(),
                absent.clone(),
                Meta::new_readonly(event_authority, false),
                absent,
            ],
        );
        env.ok("openbook create_market", &[ix], &[&market]);
        Self {
            market: market.pubkey(),
            bids: bids.pubkey(),
            asks: asks.pubkey(),
            event_heap: events.pubkey(),
            authority,
            base_vault,
            quote_vault,
        }
    }

    pub fn open_orders(&self, env: &mut Env, owner: &Keypair) -> Pk {
        let owner_key = owner.pubkey();
        let indexer =
            Pk::find_program_address(&[b"OpenOrdersIndexer", owner_key.as_ref()], &eros_dex::ID).0;
        let index = match env.svm.get_account(&indexer) {
            Some(a) => u32::from_le_bytes(a.data[9..13].try_into().unwrap())
                .checked_add(1)
                .unwrap(),
            None => {
                let ix = instruction(
                    "create_open_orders_indexer",
                    &[],
                    vec![
                        Meta::new(env.payer.pubkey(), true),
                        Meta::new_readonly(owner_key, true),
                        Meta::new(indexer, false),
                        Meta::new_readonly(solana_sdk_ids::system_program::id(), false),
                    ],
                );
                env.ok("openbook create_open_orders_indexer", &[ix], &[owner]);
                1
            }
        };
        let orders = Pk::find_program_address(
            &[b"OpenOrders", owner_key.as_ref(), &index.to_le_bytes()],
            &eros_dex::ID,
        )
        .0;
        let ix = instruction(
            "create_open_orders_account",
            &string("CP08 trader"),
            vec![
                Meta::new(env.payer.pubkey(), true),
                Meta::new_readonly(owner_key, true),
                Meta::new_readonly(eros_dex::ID, false),
                Meta::new(indexer, false),
                Meta::new(orders, false),
                Meta::new_readonly(self.market, false),
                Meta::new_readonly(solana_sdk_ids::system_program::id(), false),
            ],
        );
        env.ok("openbook create_open_orders_account", &[ix], &[owner]);
        orders
    }

    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &self,
        env: &mut Env,
        owner: &Keypair,
        orders: Pk,
        user_token: Pk,
        bid: bool,
        price: i64,
        lots: i64,
        client_id: u64,
        post_only: bool,
    ) {
        let mut args = vec![u8::from(!bid)];
        for value in [price, lots, i64::MAX] {
            args.extend_from_slice(&value.to_le_bytes());
        }
        args.extend_from_slice(&client_id.to_le_bytes());
        args.push(if post_only { 2 } else { 0 }); // PostOnly / Limit
        args.extend_from_slice(&0u64.to_le_bytes()); // no expiry
        args.push(2); // AbortTransaction on self trade
        args.push(u8::MAX); // DEX wire maximum; no additional Eros matching cap
        let ix = instruction(
            "place_order",
            &args,
            vec![
                Meta::new_readonly(owner.pubkey(), true),
                Meta::new(orders, false),
                Meta::new_readonly(eros_dex::ID, false),
                Meta::new(user_token, false),
                Meta::new(self.market, false),
                Meta::new(self.bids, false),
                Meta::new(self.asks, false),
                Meta::new(self.event_heap, false),
                Meta::new(
                    if bid {
                        self.quote_vault
                    } else {
                        self.base_vault
                    },
                    false,
                ),
                Meta::new_readonly(eros_dex::ID, false),
                Meta::new_readonly(eros_dex::ID, false),
                Meta::new_readonly(spl_token::ID, false),
            ],
        );
        env.ok("openbook place_order", &[ix], &[owner]);
    }

    pub fn cancel(&self, env: &mut Env, owner: &Keypair, orders: Pk) {
        let ix = instruction(
            "cancel_all_orders",
            &[0, u8::MAX],
            vec![
                Meta::new_readonly(owner.pubkey(), true),
                Meta::new(orders, false),
                Meta::new_readonly(self.market, false),
                Meta::new(self.bids, false),
                Meta::new(self.asks, false),
            ],
        );
        env.ok("openbook cancel_all_orders", &[ix], &[owner]);
    }

    pub fn consume(&self, env: &mut Env, orders: &[Pk]) {
        let mut accounts = vec![
            Meta::new_readonly(eros_dex::ID, false),
            Meta::new(self.market, false),
            Meta::new(self.event_heap, false),
        ];
        accounts.extend(orders.iter().map(|k| Meta::new(*k, false)));
        let ix = instruction("consume_events", &u64::MAX.to_le_bytes(), accounts);
        env.ok("openbook consume_events", &[ix], &[]);
    }

    pub fn settle(&self, env: &mut Env, owner: &Keypair, orders: Pk, base: Pk, quote: Pk) {
        let ix = instruction(
            "settle_funds",
            &[],
            vec![
                Meta::new(owner.pubkey(), true),
                Meta::new(env.payer.pubkey(), true),
                Meta::new(orders, false),
                Meta::new(self.market, false),
                Meta::new_readonly(self.authority, false),
                Meta::new(self.base_vault, false),
                Meta::new(self.quote_vault, false),
                Meta::new(base, false),
                Meta::new(quote, false),
                Meta::new_readonly(eros_dex::ID, false),
                Meta::new_readonly(spl_token::ID, false),
                Meta::new_readonly(solana_sdk_ids::system_program::id(), false),
            ],
        );
        env.ok("openbook settle_funds", &[ix], &[owner]);
    }
}
