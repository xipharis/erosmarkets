//! Best-effort keeper batches. Each callback builds, signs, sends and confirms one transaction.
//! Return a confirmed program failure as `Receipt::Reverted`; return an RPC, account-resolution
//! or unknown confirmation error as `Err`. Results preserve input order, including duplicates.
use anchor_lang::{prelude::Pubkey, InstructionData};
use eros_oracle::instruction;
use solana_instruction::{AccountMeta, Instruction};

pub type MarketId = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Finalize,
    Assert,
    Halt,
    Request,
}

impl Step {
    pub fn instruction(self, accounts: Vec<AccountMeta>) -> Instruction {
        let data = match self {
            Self::Finalize => instruction::FinalizeMarket {}.data(),
            Self::Assert => instruction::AssertProposal {}.data(),
            Self::Halt => instruction::HaltScheduled {}.data(),
            Self::Request => instruction::RequestResolution {}.data(),
        };
        Instruction {
            program_id: eros_oracle::ID,
            accounts,
            data,
        }
    }
}

pub enum Receipt {
    Returned { program: Pubkey, data: Vec<u8> },
    Reverted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ItemError<E> {
    Transport(E),
    InvalidReturn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalizeStatus {
    NotReady,
    Final,
    Rejected,
    Disputed,
}

fn returned<E>(receipt: Result<Receipt, E>) -> Result<Option<u8>, ItemError<E>> {
    match receipt.map_err(ItemError::Transport)? {
        Receipt::Reverted => Ok(None),
        Receipt::Returned { program, data } => match data.as_slice() {
            [value] if program == eros_oracle::ID => Ok(Some(*value)),
            _ => Err(ItemError::InvalidReturn),
        },
    }
}

pub fn finalize_many<E>(
    ids: &[MarketId],
    mut send: impl FnMut(MarketId, Step) -> Result<Receipt, E>,
) -> Vec<Result<(FinalizeStatus, bool), ItemError<E>>> {
    ids.iter()
        .map(|id| {
            Ok(match returned(send(*id, Step::Finalize))? {
                None => (FinalizeStatus::NotReady, true),
                Some(0) => (FinalizeStatus::NotReady, false),
                Some(1) => (FinalizeStatus::Final, false),
                Some(2) => (FinalizeStatus::Rejected, false),
                Some(3) => (FinalizeStatus::Disputed, false),
                _ => return Err(ItemError::InvalidReturn),
            })
        })
        .collect()
}

fn changed<E>(receipt: Result<Receipt, E>) -> Result<bool, ItemError<E>> {
    match returned(receipt)? {
        None | Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(ItemError::InvalidReturn),
    }
}

pub fn assert_many<E>(
    ids: &[MarketId],
    mut send: impl FnMut(MarketId, Step) -> Result<Receipt, E>,
) -> Vec<Result<bool, ItemError<E>>> {
    ids.iter()
        .map(|id| changed(send(*id, Step::Assert)))
        .collect()
}

pub fn halt_and_request<E>(
    id: MarketId,
    mut send: impl FnMut(MarketId, Step) -> Result<Receipt, E>,
) -> (Result<bool, ItemError<E>>, Result<bool, ItemError<E>>) {
    let halted = changed(send(id, Step::Halt));
    let requested = changed(send(id, Step::Request));
    (halted, requested)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_submission_and_foreign_return_data_keep_their_own_results() {
        let results = assert_many(&[[1; 32], [2; 32], [3; 32]], |id, _| match id[0] {
            1 => Err("confirmation unavailable"),
            2 => Ok(Receipt::Returned {
                program: Pubkey::default(),
                data: vec![1],
            }),
            _ => Ok(Receipt::Reverted),
        });
        assert_eq!(
            results,
            [
                Err(ItemError::Transport("confirmation unavailable")),
                Err(ItemError::InvalidReturn),
                Ok(false),
            ]
        );
    }
}
