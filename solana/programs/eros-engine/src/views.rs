//! Typed views of the market accounts' data, the engine error mapping and event output.

use crate::generated::{by_name, convert, EngineError, EngineEvent};
use crate::host::ProgramHost;
use crate::state::*;
use anchor_lang::prelude::*;
use core::mem::size_of;
use eros_book::{BookHeader, Level, Order, LEVELS};
use eros_risk::collateral::{UserFundsS, VaultS};
use eros_risk::state::{ObsStore, ReserveVaultS};
use eros_risk::{Event, Market, RiskError, TraderRow};

/// The engine error as a program error with the same name; payloads go to the log.
pub fn risk(e: RiskError) -> Error {
    msg!("engine: {:?}", e);
    by_name(e.name()).into()
}

fn cast<T: bytemuck::Pod>(b: &mut [u8]) -> Result<&mut T> {
    bytemuck::try_from_bytes_mut(b).map_err(|_| EngineError::BadAccount.into())
}

fn cast_slice<T: bytemuck::Pod>(b: &mut [u8]) -> Result<&mut [T]> {
    bytemuck::try_cast_slice_mut(b).map_err(|_| EngineError::BadAccount.into())
}

/// The `eros_risk::Market` inside a `MarketAccount`.
pub fn engine_of(m: &mut MarketAccount) -> Result<&mut Market> {
    cast(&mut m.engine)
}

/// The `VaultS` inside the `CollateralVault`.
pub fn vault_of(v: &mut CollateralVault) -> &mut VaultS {
    bytemuck::cast_mut(v)
}

/// The `UserFundsS` inside a `VaultAccount`.
pub fn funds_of(v: &mut VaultAccount) -> Result<&mut UserFundsS> {
    cast(&mut bytemuck::bytes_of_mut(v)[..FUNDS_BYTES])
}

/// Book storage after the account header.
pub struct BookParts<'a> {
    pub hdr: &'a mut BookHeader,
    pub levels: &'a mut [[Level; 2]; LEVELS],
    pub orders: &'a mut [Order],
}

pub fn book_parts(data: &mut [u8]) -> Result<BookParts<'_>> {
    if data.len() < BOOK_FIXED_BYTES
        || !data
            .len()
            .saturating_sub(BOOK_FIXED_BYTES)
            .is_multiple_of(ORDER_BYTES)
    {
        return err!(EngineError::BadAccount);
    }
    let (_, rest) = data.split_at_mut(HEADER_BYTES);
    let (h, rest) = rest.split_at_mut(size_of::<BookHeader>());
    let (l, o) = rest.split_at_mut(size_of::<[[Level; 2]; LEVELS]>());
    Ok(BookParts {
        hdr: cast(h)?,
        levels: cast(l)?,
        orders: cast_slice(o)?,
    })
}

pub fn rows_of(data: &mut [u8]) -> Result<&mut [TraderRow]> {
    if data.len() < HEADER_BYTES
        || !data
            .len()
            .saturating_sub(HEADER_BYTES)
            .is_multiple_of(ROW_BYTES)
    {
        return err!(EngineError::BadAccount);
    }
    cast_slice(&mut data[HEADER_BYTES..])
}

pub fn obs_of(data: &mut [u8]) -> Result<&mut ObsStore> {
    if data.len() != OBS_BYTES {
        return err!(EngineError::BadAccount);
    }
    cast(&mut data[HEADER_BYTES..])
}

pub fn reserve_of(data: &mut [u8]) -> Result<&mut ReserveVaultS> {
    if data.len() != RESERVE_BYTES {
        return err!(EngineError::BadAccount);
    }
    cast(&mut data[HEADER_BYTES..])
}

/// Every key distinct (no account passed in two writable roles).
pub fn distinct(keys: &[Pubkey]) -> Result<()> {
    for (i, a) in keys.iter().enumerate() {
        if keys[..i].contains(a) {
            return err!(EngineError::DuplicateAccount);
        }
    }
    Ok(())
}

/// The finished engine call: the host's failure flags first (a missing account wins over the
/// engine's own error, which it caused), then the engine result.
pub fn finish<T>(host: &ProgramHost<'_, '_>, out: core::result::Result<T, RiskError>) -> Result<T> {
    if host.missing.get() {
        return err!(EngineError::MissingVaultAccount);
    }
    if host.emit_failed {
        return err!(EngineError::EventBufferFull);
    }
    if host.events.overflow {
        return err!(EngineError::EventBufferFull);
    }
    out.map_err(risk)
}

/// All events of one instruction, in order. Batched so one CPI carries many events (each CPI
/// costs ~1k CU); the market is the emitting engine (EVM `address(this)`).
#[event]
pub struct EngineEvents {
    pub market: Pubkey,
    pub events: Vec<EngineEvent>,
}

/// `MarketFactory.MarketDeployed`.
#[event]
pub struct MarketDeployed {
    pub market_id: [u8; 32],
    pub engine: Pubkey,
    pub vault: Pubkey,
    pub listing_hash: [u8; 32],
}

/// Serialized events stop at this many bytes (`EventBufferFull` beyond), so the event buffer
/// and the CPI buffer fit the 32 KiB heap together.
pub const MAX_EVENT_BYTES: usize = 20 * 1024;
/// A new batch starts once a batch holds this many bytes (the CPI data limit is 10 KiB).
pub const CHUNK_BYTES: usize = 6 * 1024;

/// One instruction's events, Borsh-serialized as they happen (an `EngineEvent` is 288 bytes in
/// memory but ~50–270 serialized; the bump heap never frees, so nothing is kept unserialized).
pub struct EventBuf {
    bytes: Vec<u8>,
    /// (start offset, event count) of each batch.
    chunks: Vec<(usize, u32)>,
    /// Reused by both mid-instruction flushes and the final emit.
    cpi: Vec<u8>,
    pub overflow: bool,
}

/// Empty and unreserved (what `mem::take` leaves behind; it must not allocate).
impl Default for EventBuf {
    fn default() -> Self {
        Self {
            bytes: Vec::new(),
            chunks: Vec::new(),
            cpi: Vec::new(),
            overflow: false,
        }
    }
}

impl EventBuf {
    pub fn new() -> Self {
        let mut chunks = Vec::with_capacity(4);
        chunks.push((0, 0));
        // Reserved once: a growing Vec would leave every old buffer on the bump heap. With an
        // emitter attached the buffer never holds more than one batch.
        Self {
            bytes: Vec::with_capacity(CHUNK_BYTES.saturating_add(320)),
            chunks,
            cpi: Vec::with_capacity(cpi_capacity()),
            overflow: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn push(&mut self, e: &Event) {
        if self.overflow {
            return;
        }
        let start = self.bytes.len();
        if convert(e).serialize(&mut self.bytes).is_err() || self.bytes.len() > MAX_EVENT_BYTES {
            self.bytes.truncate(start);
            self.overflow = true;
            return;
        }
        let (cs, n) = self.chunks.last().copied().unwrap_or((0, 0));
        if n > 0 && self.bytes.len().saturating_sub(cs) > CHUNK_BYTES {
            self.chunks.push((start, 1));
        } else if let Some(last) = self.chunks.last_mut() {
            last.1 = n.saturating_add(1);
        }
    }

    /// Emit every batch as an `EngineEvents { market, events }` event through the event-CPI
    /// mechanism.
    pub fn emit<'info>(
        &mut self,
        event_authority: &AccountInfo<'info>,
        program: &AccountInfo<'info>,
        market: Pubkey,
    ) -> Result<()> {
        check_program(program)?;
        if self.overflow {
            return err!(EngineError::EventBufferFull);
        }
        for (k, (start, n)) in self.chunks.iter().enumerate() {
            let end = self
                .chunks
                .get(k.saturating_add(1))
                .map_or(self.bytes.len(), |c| c.0);
            event_cpi(
                event_authority,
                market,
                *n,
                &self.bytes[*start..end],
                &mut self.cpi,
            )?;
        }
        Ok(())
    }

    /// Emit every complete batch (all but the one being filled) and drop its bytes, so the
    /// buffer never grows past one batch while an emitter is attached.
    pub fn flush_complete<'info>(
        &mut self,
        event_authority: &AccountInfo<'info>,
        market: Pubkey,
    ) -> Result<()> {
        if self.chunks.len() < 2 {
            return Ok(());
        }
        let last = self.chunks.len().saturating_sub(1);
        let keep_from = self.chunks[last].0;
        for k in 0..last {
            let (start, n) = self.chunks[k];
            let end = self.chunks[k.saturating_add(1)].0;
            event_cpi(
                event_authority,
                market,
                n,
                &self.bytes[start..end],
                &mut self.cpi,
            )?;
        }
        let tail = self.chunks[last].1;
        self.bytes.drain(..keep_from);
        self.chunks.clear();
        self.chunks.push((0, tail));
        Ok(())
    }
}

/// Capacity of the reused CPI data buffer.
pub const fn cpi_capacity() -> usize {
    52 + CHUNK_BYTES + 320
}

/// One `EngineEvents { market, events }` event CPI: the exact instruction `emit_cpi!` builds
/// (event tag, discriminator, Borsh body, the event authority signing), assembled in `data`,
/// which is reused across calls (the bump heap never frees).
pub fn event_cpi<'info>(
    event_authority: &AccountInfo<'info>,
    market: Pubkey,
    n: u32,
    body: &[u8],
    data: &mut Vec<u8>,
) -> Result<()> {
    if n == 0 {
        return Ok(());
    }
    data.clear();
    data.extend_from_slice(anchor_lang::event::EVENT_IX_TAG_LE);
    data.extend_from_slice(<EngineEvents as anchor_lang::Discriminator>::DISCRIMINATOR);
    data.extend_from_slice(market.as_ref());
    data.extend_from_slice(&n.to_le_bytes());
    data.extend_from_slice(body);
    let ix = anchor_lang::solana_program::instruction::Instruction {
        program_id: crate::ID,
        accounts: vec![
            anchor_lang::solana_program::instruction::AccountMeta::new_readonly(
                *event_authority.key,
                true,
            ),
        ],
        data: core::mem::take(data),
    };
    let out = anchor_lang::solana_program::program::invoke_signed(
        &ix,
        core::slice::from_ref(event_authority),
        &[&[b"__event_authority", &[crate::EVENT_AUTHORITY_AND_BUMP.1]]],
    );
    *data = ix.data;
    out.map_err(Into::into)
}

/// Emit `events` (a host's or a vault instruction's) for `market`.
pub fn emit_events<'info>(
    event_authority: &AccountInfo<'info>,
    program: &AccountInfo<'info>,
    market: Pubkey,
    events: &mut EventBuf,
) -> Result<()> {
    events.emit(event_authority, program, market)
}

/// The `#[event_cpi]` `program` account must be this program (Anchor leaves it unchecked: the
/// self-CPI always targets `crate::ID`, but deny by default).
pub fn check_program(program: &AccountInfo) -> Result<()> {
    if program.key() != crate::ID || !program.executable {
        return err!(EngineError::BadAccount);
    }
    Ok(())
}

struct EvAccounts<'b, 'info> {
    event_authority: &'b AccountInfo<'info>,
}
struct EvCtx<'b, 'info> {
    accounts: EvAccounts<'b, 'info>,
}

/// Emit one program-level event with `emit_cpi!`.
pub fn emit_one<'info, E: anchor_lang::Event>(
    event_authority: &AccountInfo<'info>,
    program: &AccountInfo<'info>,
    event: E,
) -> Result<()> {
    check_program(program)?;
    let ctx = EvCtx {
        accounts: EvAccounts { event_authority },
    };
    emit_cpi!(event);
    Ok(())
}
