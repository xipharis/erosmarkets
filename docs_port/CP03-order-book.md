# CP03: Order book crate (`eros-book`)

## Goal
Port the fully on-chain price-time CLOB in `contracts/src/Book.sol` to a pure Rust crate with a zero-copy memory layout. It drives risk only through a hook trait, the same seam as `IBookRiskHooks`.

## Prerequisites
CP02 done.

## Inputs
- `contracts/src/Book.sol`, `contracts/src/interfaces/IBookRiskHooks.sol`, `contracts/src/math/RiskTypes.sol`
- `docs/spec/book_interface.md`, and `docs/spec/risk_spec.md` "Risk & Clearing ↔ Order Book integration contract" (hook contract, transaction pseudocode, failure and rollback matrix, required book records and events)
- Tests: `contracts/test/Book*.t.sol`, `contracts/test/BookHarness.sol`, `contracts/snapshots/BookGas.json`

## Tasks
1. **Layout.** One `#[repr(C)]` + `bytemuck::Pod` struct for the book account, so it can be mapped zero-copy:
   - bitmaps `[ASK|BID]` over ticks 1..999. Keep 250 ticks per word if that maps cleanly, or use u64 words; the best-price lookup must stay O(words).
   - `levels[1000][2]` with head, tail and size;
   - a fixed-capacity order slab with a free-list head and per-slot `gen`.
   The order id is `gen << 24 | slot`. A slot whose generation reaches max is retired, never reused.
2. **Behaviour parity.**
   - Order kinds: LIMIT (match, then rest the remainder), IOC and POST_ONLY.
   - `reduceOnly`.
   - Cancel reasons: USER, SELF_TRADE, FAILED_CHECK, CLIPPED and EXPIRED.
   - The `maxFills` bound counts self-trades and failed makers.
   - Orders expire by **slot** (SD delta from CP01); an order can execute while `slot <= expiry_slot`.
   - Cancel-all uses epochs: old orders stay in the book but can never fill.
3. **`BookRiskHooks` trait.** Port these with the same call order and the same "one call per examined maker" discipline: `begin_action`, `touch_account`, `prepare_taker`, `try_matched_fill`, `admit_rest`, `convert_permit_to_rest`, `on_unrest`, `cancel_all` and `finish_taker`. The book never touches accounts, and risk never touches the book.
4. **Events.** Each operation returns a list of `BookEvent`s (OrderPlaced, OrderCancelled, OrderRejected, AllOrdersCancelled, fills). The program emits them in CP05.
5. **Mock risk** for tests: a scripted double of the hook interface. It must not re-implement risk economics.
6. Capacity: set the slab size from `CAPACITY.md`. Return a typed `BookFull` error, never a panic.

## Deliverables
`solana/crates/eros-book`, a port of `BookHarness`, test suites, and a "work units per match" counter (maker examinations) used later for the CU budget.

## Workflow tests
- **Price-time priority journey.** Several makers rest at the same and at different ticks. A large taker sweeps them. Fills must come in strict price, then FIFO, order. Level sizes, bitmaps and the free list must be consistent after every step, and every leftover lot must be accounted for.
- **Mixed-kind session.** A scripted session mixes LIMIT, IOC, POST_ONLY, reduce-only clipping, self-trade cancel, expiry by slot and cancel-all epochs. Replay it on the Solidity harness (`BookDifferential.t.sol` style, writing JSON) and on the Rust crate. The event streams and final books must be identical.
- **Bounded work under adversarial books.** A book full of dead orders, stale epochs, self-orders and failing makers in front of live liquidity. The examinations the taker makes must never exceed `maxFills`, and the taker must stop cleanly without corrupting state.
- **Slot reuse and stale-id safety.** Exhaust and recycle slots until a generation retires. A stale cancel or a stale id must never hit a newer order.
- **Stateful property test** (proptest state machine, seed recorded): random place/cancel/match/expire sequences. Book invariants hold after every step: bitmap bit ⇔ level size > 0; the sum of order sizes = level size; the doubly linked lists are consistent; free slots are disjoint from live ones.

## Exit criteria
- `cd solana && cargo test -p eros-book` → 0, with property-test seeds recorded
- Differential run vs `Book.sol` → identical outputs (command and artifact path recorded)
- `cargo build-sbf -p eros-book` builds
- Standing suite R1–R6 and R12 Journey A pass

## Don't-break rules
`contracts/` is read-only except for new test harness files that export JSON. If you add those, put them under `contracts/test/port/` and say so in the turn log.

## Human inputs needed
Approval of the order-slab capacity if it is lower than what the EVM book supports in practice.

## Risks / notes
`Level[2][1000]` alone is about 32 KB. Keep the book in its own account. Make sure scanning cost is bounded by `maxFills`, not by book depth.
