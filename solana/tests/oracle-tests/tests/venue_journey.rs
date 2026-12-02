//! CP07 piece 6: the eros-venue assertion venue on its SBF build (SD-11, OOv3 semantics with the
//! Eros arbiter). Bonds in USDC atoms; the burned share is OOv3's 50%.
#![allow(clippy::arithmetic_side_effects)]
mod support;

use anchor_lang::{InstructionData, ToAccountMetas};
use eros_venue::instruction as vix;
use solana_instruction::Instruction;
use solana_keypair::Keypair;
use solana_program_pack::Pack;
use solana_signer::Signer;
use support::*;

const BOND: u64 = 2_000_000;
const LIVENESS: u64 = 120;
const MARKET: [u8; 32] = [5; 32];

fn v(seeds: &[&[u8]]) -> Pk {
    Pk::find_program_address(seeds, &eros_venue::ID).0
}

fn vix_(accounts: impl ToAccountMetas, data: impl InstructionData) -> Instruction {
    Instruction {
        program_id: eros_venue::ID,
        accounts: accounts.to_account_metas(None),
        data: data.data(),
    }
}

fn ev() -> Pk {
    v(&[b"__event_authority"])
}

struct V {
    env: Env,
    arbiter: Keypair,
}

impl V {
    fn new() -> Self {
        let mut env = Env::new();
        let arbiter = kp();
        env.svm.airdrop(&arbiter.pubkey(), 10_000_000_000).unwrap();
        let usdc = env.usdc;
        env.init_venue(&usdc, &arbiter.pubkey(), 1_000_000);
        V { env, arbiter }
    }

    /// A funded party: (key, token account holding 10 USDC).
    fn party(&mut self) -> (Keypair, Pk) {
        let k = kp();
        self.env.svm.airdrop(&k.pubkey(), 10_000_000_000).unwrap();
        let usdc = self.env.usdc;
        let t = self.env.token_account(&usdc, &k.pubkey(), 10_000_000);
        (k, t)
    }

    fn balance(&self, t: &Pk) -> u64 {
        let d = self.env.data(t);
        u64::from_le_bytes(d[64..72].try_into().unwrap())
    }

    /// Assert `MARKET` by `who` with `bond`; returns the assertion id.
    fn assert(&mut self, who: &Keypair, token: &Pk, bond: u64) -> Result<[u8; 32], String> {
        let n = self
            .env
            .anchor::<eros_venue::VenueConfig>(&v(&[eros_venue::VENUE_SEED]))
            .assertion_count;
        let id = eros_venue::assertion_id(&MARKET, n);
        let i = vix_(
            eros_venue::accounts::AssertOutcome {
                rent_payer: who.pubkey(),
                payer: who.pubkey(),
                payer_token: *token,
                venue: v(&[eros_venue::VENUE_SEED]),
                escrow: v(&[eros_venue::ESCROW_SEED]),
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                token_program: anchor_spl::token::ID,
                system_program: solana_sdk_ids::system_program::id(),
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::AssertOutcome {
                market_id: MARKET,
                claim: b"the home team scored at least two runs".to_vec(),
                asserter: who.pubkey(),
                liveness: LIVENESS,
                bond,
            },
        );
        match self.env.send(&[i], &[who]) {
            Ok(m) => {
                assert_eq!(m.return_data.data, id, "the id is returned");
                Ok(id)
            }
            Err(e) => Err(err_name(&e)),
        }
    }

    fn dispute(&mut self, id: [u8; 32], who: &Keypair, token: &Pk) -> Instruction {
        vix_(
            eros_venue::accounts::Dispute {
                payer: who.pubkey(),
                payer_token: *token,
                venue: v(&[eros_venue::VENUE_SEED]),
                escrow: v(&[eros_venue::ESCROW_SEED]),
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                token_program: anchor_spl::token::ID,
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::Dispute {
                disputer: who.pubkey(),
            },
        )
    }

    fn resolve(&self, id: [u8; 32], arbiter: &Pk, truthful: bool) -> Instruction {
        vix_(
            eros_venue::accounts::ArbiterResolve {
                arbiter: *arbiter,
                venue: v(&[eros_venue::VENUE_SEED]),
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::ArbiterResolve { truthful },
        )
    }

    /// `try_settle` paying `winner_token`; its return value.
    fn settle(&mut self, id: [u8; 32], winner_token: &Pk) -> u8 {
        let i = vix_(
            eros_venue::accounts::Settle {
                venue: v(&[eros_venue::VENUE_SEED]),
                escrow: v(&[eros_venue::ESCROW_SEED]),
                bond_mint: self.env.usdc,
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                winner_token: *winner_token,
                token_program: anchor_spl::token::ID,
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::TrySettle {},
        );
        let m = self.env.ok("try_settle", &[i], &[]);
        m.return_data.data[0]
    }
}

#[test]
fn undisputed_assertion_settles_after_liveness() {
    let mut w = V::new();
    let (a, at) = w.party();
    assert_eq!(
        w.assert(&a, &at, 999_999),
        Err("BadArgument".into()),
        "below the minimum bond"
    );
    let id = w.assert(&a, &at, BOND).unwrap();
    assert_eq!(w.balance(&at), 10_000_000 - BOND);
    w.env.set_time(T0 + LIVENESS as i64 - 1);
    assert_eq!(w.settle(id, &at), 0, "liveness running");
    w.env.set_time(T0 + LIVENESS as i64);
    assert_eq!(w.settle(id, &at), 1);
    assert_eq!(w.balance(&at), 10_000_000, "the bond back to the asserter");
    let s: eros_venue::Assertion = w.env.anchor(&v(&[eros_venue::ASSERTION_SEED, &id]));
    assert!(s.settled && s.truthful);
    assert_eq!(w.settle(id, &at), 0, "settled once");
}

#[test]
fn disputed_assertion_resolved_by_arbiter_moves_bonds() {
    let mut w = V::new();
    let (a, at) = w.party();
    let (d, dt) = w.party();
    let id = w.assert(&a, &at, BOND).unwrap();
    let i = w.dispute(id, &d, &dt);
    w.env.ok("dispute", &[i], &[&d]);
    assert_eq!(w.balance(&dt), 10_000_000 - BOND, "a matching bond");
    let i = w.dispute(id, &a, &at);
    w.env.fails("dispute (again)", &[i], &[&a], "NotDisputable");
    // Past liveness, a disputed assertion waits for the arbiter.
    w.env.set_time(T0 + LIVENESS as i64);
    assert_eq!(w.settle(id, &dt), 0, "unanswered");
    let arb = w.arbiter.insecure_clone();
    let i = w.resolve(id, &arb.pubkey(), false);
    w.env.ok("arbiter_resolve", &[i], &[&arb]);
    // The disputer wins both bonds less half the asserter's: 2,000,000 x 2 - 1,000,000.
    let supply = anchor_spl::token::spl_token::state::Mint::unpack(&w.env.data(&w.env.usdc))
        .unwrap()
        .supply;
    assert_eq!(w.settle(id, &dt), 1);
    assert_eq!(w.balance(&dt), 10_000_000 + BOND - BOND / 2);
    assert_eq!(
        anchor_spl::token::spl_token::state::Mint::unpack(&w.env.data(&w.env.usdc))
            .unwrap()
            .supply,
        supply - BOND / 2,
        "the losing bond's half is burned from the mint supply"
    );
    assert_eq!(w.balance(&v(&[eros_venue::ESCROW_SEED])), 0);
    assert_eq!(w.settle(id, &dt), 0, "the burn and payout happen once");
    assert_eq!(w.balance(&at), 10_000_000 - BOND);

    // A dispute after liveness is refused.
    let id2 = w.assert(&a, &at, BOND).unwrap();
    w.env.set_time(T0 + 2 * LIVENESS as i64);
    let i = w.dispute(id2, &d, &dt);
    w.env
        .fails("dispute (after liveness)", &[i], &[&d], "NotDisputable");
}

#[test]
fn non_arbiter_cannot_resolve_dispute() {
    let mut w = V::new();
    let (a, at) = w.party();
    let (d, dt) = w.party();
    let id = w.assert(&a, &at, BOND).unwrap();
    let arb = w.arbiter.insecure_clone();
    let i = w.resolve(id, &arb.pubkey(), true);
    w.env
        .fails("resolve (undisputed)", &[i], &[&arb], "NotResolvable");
    let i = w.dispute(id, &d, &dt);
    w.env.ok("dispute", &[i], &[&d]);
    let i = w.resolve(id, &d.pubkey(), false);
    w.env
        .fails("resolve (not the arbiter)", &[i], &[&d], "Unauthorized");
}
