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
    fn assert(
        &mut self,
        who: &Keypair,
        token: &Pk,
        bond: u64,
        nonce: u64,
    ) -> Result<[u8; 32], String> {
        let id = keccak(&[&MARKET, who.pubkey().as_ref(), &nonce.to_le_bytes()]);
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
                nonce,
                claim: b"the home team scored at least two runs".to_vec(),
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
            vix::Dispute {},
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
        w.assert(&a, &at, 999_999, 0),
        Err("BadArgument".into()),
        "below the minimum bond"
    );
    let id = w.assert(&a, &at, BOND, 0).unwrap();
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
    let id = w.assert(&a, &at, BOND, 0).unwrap();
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
    let id2 = w.assert(&a, &at, BOND, 1).unwrap();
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
    let id = w.assert(&a, &at, BOND, 0).unwrap();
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

/// CP15 security review SR-02: the asserter funds the bond from a keypair token account, which
/// the bond pull empties, and then closes it (an empty SPL account closes, and a keypair account
/// can never be recreated at that address). After liveness the undisputed assertion must still
/// settle: the oracle's `finalize_market` and `void_market` both run `try_settle` first, so a
/// settlement that can never succeed leaves the market unable to reach Final (on EVM the bond is
/// paid to an address, which cannot disappear). The bond is held and only the asserter's own key
/// can withdraw it; no other account can stand in for the recorded one.
#[test]
fn closed_funding_account_does_not_block_settlement() {
    use anchor_spl::token::spl_token;
    let mut w = V::new();
    let a = kp();
    w.env.svm.airdrop(&a.pubkey(), 10_000_000_000).unwrap();
    let usdc = w.env.usdc;
    let at = w.env.token_account(&usdc, &a.pubkey(), BOND);
    let id = w.assert(&a, &at, BOND, 0).unwrap();
    assert_eq!(w.balance(&at), 0);
    let close =
        spl_token::instruction::close_account(&spl_token::ID, &at, &a.pubkey(), &a.pubkey(), &[])
            .unwrap();
    w.env
        .ok("close the emptied funding account", &[close], &[&a]);
    w.env.set_time(T0 + LIVENESS as i64);
    let settle = |_w: &V, winner_token: Pk| {
        vix_(
            eros_venue::accounts::Settle {
                venue: v(&[eros_venue::VENUE_SEED]),
                escrow: v(&[eros_venue::ESCROW_SEED]),
                bond_mint: usdc,
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                winner_token,
                token_program: anchor_spl::token::ID,
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::TrySettle {},
        )
    };
    let (stranger, other) = w.party();
    let i = settle(&w, other);
    w.env.fails(
        "another account for the recorded one",
        &[i],
        &[],
        "BadArgument",
    );
    let i = settle(&w, at);
    let m = w
        .env
        .ok("settle with the closed recorded account", &[i], &[]);
    assert_eq!(m.return_data.data, [1]);
    let s: eros_venue::Assertion = w.env.anchor(&v(&[eros_venue::ASSERTION_SEED, &id]));
    assert!(s.settled && s.truthful);
    assert_eq!(s.unpaid, BOND, "the bond is held");
    let claim = |who: &Pk, to: Pk| {
        vix_(
            eros_venue::accounts::ClaimUnpaid {
                winner: *who,
                venue: v(&[eros_venue::VENUE_SEED]),
                escrow: v(&[eros_venue::ESCROW_SEED]),
                assertion: v(&[eros_venue::ASSERTION_SEED, &id]),
                to,
                token_program: anchor_spl::token::ID,
                event_authority: ev(),
                program: eros_venue::ID,
            },
            vix::ClaimUnpaid {},
        )
    };
    let i = claim(&stranger.pubkey(), other);
    w.env.fails(
        "a stranger claims the held bond",
        &[i],
        &[&stranger],
        "Unauthorized",
    );
    let fresh = w.env.token_account(&usdc, &a.pubkey(), 0);
    let i = claim(&a.pubkey(), fresh);
    w.env.ok("the asserter claims", &[i], &[&a]);
    assert_eq!(
        w.balance(&fresh),
        BOND,
        "the whole bond, to the asserter's new account"
    );
    let s: eros_venue::Assertion = w.env.anchor(&v(&[eros_venue::ASSERTION_SEED, &id]));
    assert_eq!(s.unpaid, 0);
    let i = claim(&a.pubkey(), fresh);
    w.env.fails("claimed once", &[i], &[&a], "NothingHeld");
    assert_eq!(
        w.balance(&other),
        10_000_000,
        "nothing reached the stranger's account"
    );
}
