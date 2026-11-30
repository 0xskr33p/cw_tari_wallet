use crate::api::{db::get_db_connection, error::WalletError, utils::format_micro_tari};
use crate::domain::history::kernel_fee;
use crate::domain::text::strip_format_chars;
use anyhow::{Context, Result};
use flutter_rust_bridge::frb;
use minotari_wallet::{
    db::get_displayed_transactions_paginated, get_accounts, utils::timestamp::format_timestamp,
};
use r2d2_sqlite::rusqlite::{Connection, OptionalExtension};
use tari_common_types::{payment_reference::generate_payment_reference, types::FixedHash};
use tari_transaction_components::transaction_components::Transaction;
use tari_utilities::ByteArray;
/// Fee charged on a transaction: `amount` in **microTari** plus a pre-formatted
/// `amount_display` string for the UI.
#[frb]
#[derive(Debug, Clone)]
pub struct FeeInfoDto {
    pub amount: u64,
    pub amount_display: String,
}

impl From<minotari_wallet::transactions::FeeInfo> for FeeInfoDto {
    fn from(f: minotari_wallet::transactions::FeeInfo) -> Self {
        Self {
            amount: f.amount.0,
            amount_display: format_micro_tari(f.amount.0),
        }
    }
}

/// Where a transaction sits on chain: `block_height`, a formatted `timestamp`
/// string, and the number of `confirmations` (blocks) on top of it.
#[frb]
#[derive(Debug, Clone)]
pub struct BlockchainInfoDto {
    pub block_height: u64,
    pub timestamp: String,
    pub confirmations: u64,
}

impl From<minotari_wallet::transactions::BlockchainInfo> for BlockchainInfoDto {
    fn from(i: minotari_wallet::transactions::BlockchainInfo) -> Self {
        Self {
            block_height: i.block_height,
            timestamp: format_timestamp(i.timestamp),
            confirmations: i.confirmations,
        }
    }
}

/// The other party to a transaction: their base58 `address` and the same
/// address rendered as an `address_emoji` string.
#[frb]
#[derive(Debug, Clone)]
pub struct CounterpartyInfoDto {
    pub address: String,
    pub address_emoji: String,
}

impl From<tari_common_types::tari_address::TariAddress> for CounterpartyInfoDto {
    fn from(addr: tari_common_types::tari_address::TariAddress) -> Self {
        Self {
            address: addr.to_base58(),
            address_emoji: addr.to_emoji_string(),
        }
    }
}

/// Whether a transaction credited (`Incoming`) or debited (`Outgoing`) the wallet.
#[frb]
#[derive(Debug, Clone)]
pub enum DisplayedTransactionDirection {
    Incoming,
    Outgoing,
}

impl From<minotari_wallet::transactions::TransactionDirection> for DisplayedTransactionDirection {
    fn from(d: minotari_wallet::transactions::TransactionDirection) -> Self {
        match d {
            minotari_wallet::transactions::TransactionDirection::Incoming => Self::Incoming,
            minotari_wallet::transactions::TransactionDirection::Outgoing => Self::Outgoing,
        }
    }
}

/// How a transaction originated: a regular `Transfer`, mining `Coinbase`,
/// `OneSided` payment, or `Unknown`.
#[frb]
#[derive(Debug, Clone)]
pub enum DisplayedTransactionSource {
    Transfer,
    Coinbase,
    OneSided,
    Unknown,
}

impl From<minotari_wallet::transactions::TransactionSource> for DisplayedTransactionSource {
    fn from(s: minotari_wallet::transactions::TransactionSource) -> Self {
        match s {
            minotari_wallet::transactions::TransactionSource::Transfer => Self::Transfer,
            minotari_wallet::transactions::TransactionSource::Coinbase => Self::Coinbase,
            minotari_wallet::transactions::TransactionSource::OneSided => Self::OneSided,
            minotari_wallet::transactions::TransactionSource::Unknown => Self::Unknown,
        }
    }
}

/// The display status of a transaction as shown in the wallet UI.
#[frb]
#[derive(Debug, Clone)]
pub enum DisplayedTransactionStatus {
    Pending,
    Unconfirmed,
    Confirmed,
    Cancelled,
    Reorganized,
    Rejected,
    Locked,
}

impl From<minotari_wallet::transactions::TransactionDisplayStatus> for DisplayedTransactionStatus {
    fn from(s: minotari_wallet::transactions::TransactionDisplayStatus) -> Self {
        match s {
            minotari_wallet::transactions::TransactionDisplayStatus::Pending => Self::Pending,
            minotari_wallet::transactions::TransactionDisplayStatus::Unconfirmed => {
                Self::Unconfirmed
            }
            minotari_wallet::transactions::TransactionDisplayStatus::Confirmed => Self::Confirmed,
            minotari_wallet::transactions::TransactionDisplayStatus::Cancelled => Self::Cancelled,
            minotari_wallet::transactions::TransactionDisplayStatus::Reorganized => {
                Self::Reorganized
            }
            minotari_wallet::transactions::TransactionDisplayStatus::Rejected => Self::Rejected,
            minotari_wallet::transactions::TransactionDisplayStatus::Locked => Self::Locked,
        }
    }
}

/// A transaction as displayed in the wallet UI.
///
/// `amount` is in **microTari** with a pre-formatted `amount_display`. `counterparty`
/// and `fee` are absent for some kinds. `payrefs` are hex payment-reference hashes.
#[frb]
#[derive(Debug, Clone)]
pub struct DisplayedTransactionDto {
    pub id: String,
    pub direction: DisplayedTransactionDirection,
    pub source: DisplayedTransactionSource,
    pub status: DisplayedTransactionStatus,
    pub amount: u64,
    pub amount_display: String,
    /// Payer-controlled memo text, passed through unaltered (it can double as a
    /// payment ID). Render it as plain, bidi-isolated text.
    pub message: Option<String>,
    pub counterparty: Option<CounterpartyInfoDto>,
    pub blockchain: BlockchainInfoDto,
    pub fee: Option<FeeInfoDto>,
    pub payrefs: Vec<String>,
}

impl From<minotari_wallet::DisplayedTransaction> for DisplayedTransactionDto {
    fn from(t: minotari_wallet::DisplayedTransaction) -> Self {
        Self {
            id: t.id.to_string(),
            direction: t.direction.into(),
            source: t.source.into(),
            status: t.status.into(),
            amount: t.amount.0,
            amount_display: format_micro_tari(t.amount.0),
            message: t.message,
            counterparty: t.counterparty.map(CounterpartyInfoDto::from),
            blockchain: t.blockchain.into(),
            fee: t.fee.map(FeeInfoDto::from),
            payrefs: t
                .details
                .sent_payrefs
                .iter()
                .map(|fixed_hash| fixed_hash.to_string())
                .collect(),
        }
    }
}

fn display_transaction(t: minotari_wallet::DisplayedTransaction) -> DisplayedTransactionDto {
    // Incoming receipts need references for our received outputs, even when
    // the sender's optional memo contains no sent_output_hashes.
    let mut payrefs = Vec::new();
    let is_mined = t.blockchain.block_height > 0
        && t.blockchain.block_hash != FixedHash::zero()
        && !matches!(
            t.status,
            minotari_wallet::transactions::TransactionDisplayStatus::Reorganized
                | minotari_wallet::transactions::TransactionDisplayStatus::Cancelled
                | minotari_wallet::transactions::TransactionDisplayStatus::Rejected
        );
    if is_mined {
        if matches!(
            t.direction,
            minotari_wallet::transactions::TransactionDirection::Incoming
        ) {
            for output in &t.details.outputs {
                if !output.is_change
                    && output.mined_in_block_height == t.blockchain.block_height
                    && output.mined_in_block_hash == t.blockchain.block_hash
                    && output.hash != FixedHash::zero()
                {
                    let reference =
                        generate_payment_reference(&output.mined_in_block_hash, &output.hash)
                            .to_string();
                    if !payrefs.contains(&reference) {
                        payrefs.push(reference);
                    }
                }
            }
        }
        // Pending sends were built with a zero block hash, so their stored
        // references are provisional. Rebuild from the actual mined block
        // and the recipient output hashes, never from our change outputs.
        if matches!(
            t.direction,
            minotari_wallet::transactions::TransactionDirection::Outgoing
        ) {
            payrefs = t
                .details
                .sent_output_hashes
                .iter()
                .filter(|hash| **hash != FixedHash::zero())
                .map(|hash| generate_payment_reference(&t.blockchain.block_hash, hash).to_string())
                .collect();
        }
        // Retain references for entries that have no sent output hashes.
        if payrefs.is_empty()
            && t.direction == minotari_wallet::transactions::TransactionDirection::Outgoing
        {
            payrefs = t
                .details
                .sent_payrefs
                .iter()
                .filter(|reference| **reference != FixedHash::zero())
                .map(ToString::to_string)
                .collect();
        }
    }
    DisplayedTransactionDto {
        id: t.id.to_string(),
        direction: t.direction.into(),
        source: t.source.into(),
        status: t.status.into(),
        amount: t.amount.0,
        amount_display: format_micro_tari(t.amount.0),
        message: t.message,
        counterparty: t.counterparty.map(CounterpartyInfoDto::from),
        blockchain: t.blockchain.into(),
        fee: t.fee.map(FeeInfoDto::from),
        payrefs,
    }
}
/// List a page of the wallet's transactions, most recent first.
///
/// `limit`/`offset` paginate the result. Requires
/// a database path (`set_database_path` or `unlock_wallet`) first.
/// Synchronous; errors if the account does not exist.
#[frb]
pub fn get_transactions(
    wallet_name: String,
    limit: i64,
    offset: i64,
) -> Result<Vec<DisplayedTransactionDto>> {
    let mut conn = get_db_connection()?;
    let accounts = &get_accounts(&mut conn, Some(&wallet_name))?;
    let account = accounts.first().ok_or(WalletError::NoAccounts)?;

    let transactions = get_displayed_transactions_paginated(&conn, account.id, limit, offset)?;

    Ok(transactions.into_iter().map(Into::into).collect())
}

fn restore_mined_block_hash(
    conn: &Connection,
    tx: &mut minotari_wallet::DisplayedTransaction,
) -> Result<bool> {
    use minotari_wallet::transactions::TransactionDisplayStatus as Status;
    if tx.blockchain.block_height == 0
        || matches!(
            tx.status,
            Status::Reorganized | Status::Cancelled | Status::Rejected
        )
    {
        return Ok(false);
    }
    let Ok(height) = i64::try_from(tx.blockchain.block_height) else {
        return Ok(false);
    };
    let mut hash: Option<Vec<u8>> = None;
    for output in &tx.details.outputs {
        let candidate: Option<Vec<u8>> = conn
            .query_row(
                "SELECT mined_in_block_hash FROM outputs WHERE account_id = ?1
             AND output_hash = ?2 AND mined_in_block_height = ?3 AND deleted_at IS NULL LIMIT 1",
                (tx.details.account_id, output.hash.as_bytes(), height),
                |row| row.get(0),
            )
            .optional()?;
        if candidate
            .as_ref()
            .is_some_and(|h| h.len() == 32 && h.iter().any(|b| *b != 0))
        {
            hash = candidate;
            break;
        }
    }
    if hash.is_none() {
        hash = conn
            .query_row(
                "SELECT hash FROM scanned_tip_blocks WHERE account_id = ?1 AND height = ?2 LIMIT 1",
                (tx.details.account_id, height),
                |row| row.get(0),
            )
            .optional()?;
    }
    if let Some(hash) = hash {
        let hash =
            FixedHash::try_from(hash).context("Invalid mined block hash in wallet history")?;
        if hash != FixedHash::zero() {
            tx.blockchain.block_hash = hash;
            return Ok(true);
        }
    }
    Ok(false)
}

/// An opt-in presentation of a history row. The embedded transaction retains the
/// legacy values. Monetary values are integer microTari. A missing recipient
/// amount or verified fee stays unknown. Confirmed references require chain data.
#[frb]
#[derive(Debug, Clone)]
pub struct TransactionHistoryDto {
    pub transaction: DisplayedTransactionDto,
    /// Account inputs minus its credits, including fees. Unknown on invalid arithmetic.
    pub net_debit: Option<u64>,
    pub recipient_amount: Option<u64>,
    pub verified_fee: Option<FeeInfoDto>,
    pub confirmed_payrefs: Vec<String>,
    pub recipient_verified: bool,
}

/// Read history with independently verified display metadata. Optional enrichment
/// failures affect only their own fields. Mandatory page/database errors propagate.
#[frb]
pub fn get_transaction_history(
    wallet_name: String,
    limit: i64,
    offset: i64,
) -> Result<Vec<TransactionHistoryDto>> {
    let mut conn = get_db_connection()?;
    let snapshot = conn.transaction()?;
    let accounts = get_accounts(&snapshot, Some(&wallet_name))?;
    let account = accounts.first().ok_or(WalletError::NoAccounts)?;
    let rows = get_displayed_transactions_paginated(&snapshot, account.id, limit, offset)?;
    let page = rows
        .into_iter()
        .map(|tx| history_details(&snapshot, tx))
        .collect();
    snapshot.commit()?;
    Ok(page)
}

// Only metadata carried by an output of our saved signed transaction can
// authenticate a restored counterparty. A matching display row alone cannot.
fn signed_recipient_matches(
    conn: &Connection,
    tx: &minotari_wallet::DisplayedTransaction,
    signed_outputs: &[FixedHash],
    amount: u64,
) -> Result<bool> {
    let Some(counterparty) = tx.counterparty.as_ref() else {
        return Ok(false);
    };
    let recipients = signed_outputs
        .iter()
        .filter(|hash| {
            !tx.details
                .outputs
                .iter()
                .any(|output| output.is_change && output.hash == **hash)
        })
        .count();
    if recipients != 1 {
        return Ok(false);
    }
    for output in tx.details.outputs.iter().filter(|output| output.is_change) {
        if !signed_outputs.contains(&output.hash) {
            continue;
        }
        if let Some((_, _, change)) = minotari_wallet::db::get_output_info_by_hash_for_account(
            conn,
            tx.details.account_id,
            &output.hash,
        )? {
            // Pending change rows have a sentinel transaction id. The output
            // hash binds the decoded memo to this exact signed transaction.
            if change.output_hash() != output.hash {
                continue;
            }
            if let Some((address, recorded_amount, _, _)) =
                change.payment_id().get_transaction_info_details()
            {
                return Ok(address == *counterparty && recorded_amount.0 == amount);
            }
        }
    }
    Ok(false)
}

fn history_details(
    conn: &Connection,
    mut tx: minotari_wallet::DisplayedTransaction,
) -> TransactionHistoryDto {
    let legacy = tx.clone().into();
    let mut net_debit =
        if tx.direction == minotari_wallet::transactions::TransactionDirection::Outgoing {
            tx.details
                .total_debit
                .0
                .checked_sub(tx.details.total_credit.0)
        } else {
            None
        };
    let mut recipient_amount = None;
    let mut verified_fee = None;
    let mut recipient_verified = false;
    // Block recovery and signed fee recovery are independent optional reads.
    if let Err(error) = restore_mined_block_hash(conn, &mut tx) {
        log::warn!(
            "History block metadata unavailable: {}",
            strip_format_chars(&error.to_string())
        );
    }
    if tx.direction == minotari_wallet::transactions::TransactionDirection::Outgoing {
        let recovered = (|| -> Result<Option<(Option<u64>, u64, bool)>> {
            let Some(completed) =
                minotari_wallet::db::get_completed_transaction_by_id(conn, tx.id)?
            else {
                return Ok(None);
            };
            anyhow::ensure!(
                completed.account_id == tx.details.account_id,
                "History account mismatch"
            );
            let signed: Transaction = serde_json::from_slice(&completed.serialized_transaction)
                .context("Unreadable signed history transaction")?;
            let signed_outputs: Vec<_> = signed
                .body()
                .outputs()
                .iter()
                .map(|output| output.hash())
                .collect();
            tx.details.sent_output_hashes.retain(|hash| {
                signed_outputs.contains(hash)
                    && !tx
                        .details
                        .outputs
                        .iter()
                        .any(|owned| owned.is_change && owned.hash == *hash)
            });
            // Stored provisional references have no independent block binding.
            tx.details.sent_payrefs.clear();
            let fee = kernel_fee(&signed)?;
            if net_debit.is_some_and(|debit| debit < fee) {
                net_debit = None;
            }
            let recipient = net_debit
                .and_then(|net| net.checked_sub(fee))
                .filter(|amount| *amount > 0);
            // Upstream only retains the first counterparty for a batch. The total
            // recipient amount must never prefill a payment to just that address.
            let single_recipient = match recipient {
                Some(amount) => signed_recipient_matches(conn, &tx, &signed_outputs, amount)
                    .unwrap_or_else(|error| {
                        log::warn!(
                            "History recipient unavailable: {}",
                            strip_format_chars(&error.to_string())
                        );
                        false
                    }),
                None => false,
            };
            Ok(Some((recipient, fee, single_recipient)))
        })();
        match recovered {
            Ok(Some((amount, fee, single))) => {
                recipient_amount = amount;
                verified_fee = Some(FeeInfoDto {
                    amount: fee,
                    amount_display: format_micro_tari(fee),
                });
                recipient_verified = single;
            }
            Ok(None) => {}
            Err(error) => log::warn!(
                "History fee unavailable: {}",
                strip_format_chars(&error.to_string())
            ),
        }
        // A restored memo supplies display hints, not independent evidence of the
        // recipient or the payment output. Only a local signed send can expose it.
        if verified_fee.is_none() {
            tx.details.sent_output_hashes.clear();
            tx.details.sent_payrefs.clear();
        }
    }
    let display = display_transaction(tx);
    TransactionHistoryDto {
        transaction: legacy,
        net_debit,
        recipient_amount,
        verified_fee,
        confirmed_payrefs: display.payrefs,
        recipient_verified,
    }
}

#[cfg(test)]
mod tests {
    //! Enum-mapping tests. Pure conversions, no I/O. These are upstream-drift
    //! tripwires: if `minotari`'s transaction enums add/rename a variant, the
    //! `From` impls (and these exhaustive assertions) must be revisited.
    //!
    //! The DTO enums derive only `Debug`/`Clone` (no `PartialEq`), so equality is
    //! asserted with `matches!` against the expected variant.
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use minotari_wallet::transactions::{
        TransactionDirection, TransactionDisplayStatus, TransactionSource,
    };
    use minotari_wallet::{
        models::OutputStatus,
        transactions::{BlockchainInfo, TransactionDetails, TransactionOutput},
    };
    use tari_transaction_components::{transaction_components::OutputType, MicroMinotari};
    use tari_utilities::hex::Hex;

    const RECEIVED_PAYREF: &str =
        "9cb2bb582664d051387c2d40ed638be2d7d98226b64ced71f90827a8e73f5a1a";

    #[test]
    fn an_outgoing_without_signed_or_reconstructed_fee_keeps_its_debit_and_unknown_fee() {
        let dir = tempfile::tempdir().unwrap();
        let pool = minotari_wallet::init_db(dir.path().join("wallet.db")).unwrap();
        let conn = pool.get().unwrap();
        let mut tx = received_transaction();
        tx.direction = TransactionDirection::Outgoing;
        tx.amount = MicroMinotari(25_000_700);
        tx.fee = Some(minotari_wallet::transactions::FeeInfo {
            amount: MicroMinotari(0),
        });
        let dto = history_details(&conn, tx);
        assert_eq!(dto.transaction.amount, 25_000_700);
        assert!(
            dto.verified_fee.is_none(),
            "unknown must not be displayed as zero"
        );
        let mut restored = received_transaction();
        restored.direction = TransactionDirection::Outgoing;
        restored.amount = MicroMinotari(123); // Legacy memo-derived display value.
        restored.details.total_debit = MicroMinotari(1020);
        restored.details.total_credit = MicroMinotari(0);
        let restored = history_details(&conn, restored);
        assert_eq!(
            restored.transaction.amount, 123,
            "legacy value is preserved"
        );
        assert_eq!(
            restored.net_debit,
            Some(1020),
            "ledger debit is independent of memo"
        );
        assert!(restored.recipient_amount.is_none());
        let incoming = history_details(&conn, received_transaction());
        assert_eq!(incoming.transaction.amount, 100_000_000);
        assert!(incoming.verified_fee.is_none());
    }

    fn received_transaction() -> minotari_wallet::DisplayedTransaction {
        // Public output/block hashes from the funded integration wallet, also
        // checked against the explorer. No wallet keys or seed are required.
        let block_hash =
            FixedHash::from_hex("35222fd500aae8c471b37885dcded36767afde6ea7609daaedbbe9e01a47b442")
                .unwrap();
        let output_hash =
            FixedHash::from_hex("d672aebab31aa1cf521ddc1f85ba93587e6393acc1fca0a810f01c38211c3683")
                .unwrap();
        minotari_wallet::DisplayedTransaction {
            id: 42_u64.into(),
            direction: TransactionDirection::Incoming,
            source: TransactionSource::Transfer,
            status: TransactionDisplayStatus::Unconfirmed,
            amount: MicroMinotari(100_000_000),
            message: None,
            counterparty: None,
            blockchain: BlockchainInfo {
                block_height: 363574,
                timestamp: chrono::DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                confirmations: 0,
                block_hash,
            },
            fee: None,
            details: TransactionDetails {
                account_id: 1,
                total_credit: MicroMinotari(100_000_000),
                total_debit: MicroMinotari(0),
                inputs: vec![],
                outputs: vec![TransactionOutput {
                    hash: output_hash,
                    amount: MicroMinotari(100_000_000),
                    status: OutputStatus::Unspent,
                    mined_in_block_height: 363574,
                    mined_in_block_hash: block_hash,
                    output_type: OutputType::Standard,
                    is_change: false,
                }],
                output_type: None,
                coinbase_extra: None,
                memo_hex: None,
                sent_output_hashes: vec![],
                sent_payrefs: vec![],
            },
            lock_height: 0,
        }
    }

    #[test]
    fn incoming_without_sent_payrefs_exports_the_explorer_reference() {
        let dto = display_transaction(received_transaction());
        assert_eq!(dto.payrefs, vec![RECEIVED_PAYREF]);
        assert_eq!(dto.id, "42");
        assert!(matches!(
            dto.status,
            DisplayedTransactionStatus::Unconfirmed
        ));
    }

    #[test]
    fn incoming_exports_all_received_outputs_without_change_or_duplicates() {
        let mut tx = received_transaction();
        let first = tx.details.outputs[0].clone();
        let mut second = first.clone();
        second.hash = FixedHash::from([2_u8; 32]);
        let second_reference =
            generate_payment_reference(&second.mined_in_block_hash, &second.hash).to_string();
        let mut change = first.clone();
        change.hash = FixedHash::from([3_u8; 32]);
        change.is_change = true;
        tx.details.outputs.extend([first, second, change]);
        tx.details.sent_payrefs.push(FixedHash::from([7_u8; 32]));
        assert_eq!(
            display_transaction(tx).payrefs,
            vec![RECEIVED_PAYREF.to_string(), second_reference]
        );
    }

    #[test]
    fn unmined_or_removed_transactions_have_no_current_payrefs() {
        let mut unmined = received_transaction();
        unmined.blockchain.block_height = 0;
        assert!(display_transaction(unmined).payrefs.is_empty());

        let mut unknown_block = received_transaction();
        unknown_block.blockchain.block_hash = FixedHash::zero();
        assert!(display_transaction(unknown_block).payrefs.is_empty());

        for status in [
            TransactionDisplayStatus::Reorganized,
            TransactionDisplayStatus::Cancelled,
            TransactionDisplayStatus::Rejected,
        ] {
            let mut tx = received_transaction();
            tx.status = status;
            tx.details.sent_payrefs.push(FixedHash::from([8_u8; 32]));
            assert!(display_transaction(tx).payrefs.is_empty());
        }

        let mut stale_output = received_transaction();
        stale_output.details.outputs[0].mined_in_block_hash = FixedHash::from([9_u8; 32]);
        assert!(display_transaction(stale_output).payrefs.is_empty());
    }

    #[test]
    fn outgoing_preserves_sent_references_instead_of_our_received_outputs() {
        let mut tx = received_transaction();
        tx.direction = TransactionDirection::Outgoing;
        let reference = FixedHash::from([8_u8; 32]);
        tx.details.sent_payrefs = vec![reference];
        assert_eq!(display_transaction(tx).payrefs, vec![reference.to_string()]);
    }

    #[test]
    fn mined_send_replaces_provisional_payref_with_recipient_reference() {
        let mut tx = received_transaction();
        tx.direction = TransactionDirection::Outgoing;
        let sent_hash = FixedHash::from([8_u8; 32]);
        tx.details.sent_output_hashes = vec![sent_hash];
        let provisional = generate_payment_reference(&FixedHash::zero(), &sent_hash);
        tx.details.sent_payrefs = vec![provisional];
        let mined = generate_payment_reference(&tx.blockchain.block_hash, &sent_hash).to_string();
        assert_ne!(mined, provisional.to_string());
        assert_eq!(display_transaction(tx).payrefs, vec![mined]);
    }

    #[test]
    fn direction_maps_exhaustively() {
        assert!(matches!(
            DisplayedTransactionDirection::from(TransactionDirection::Incoming),
            DisplayedTransactionDirection::Incoming
        ));
        assert!(matches!(
            DisplayedTransactionDirection::from(TransactionDirection::Outgoing),
            DisplayedTransactionDirection::Outgoing
        ));
    }

    #[test]
    fn source_maps_exhaustively() {
        assert!(matches!(
            DisplayedTransactionSource::from(TransactionSource::Transfer),
            DisplayedTransactionSource::Transfer
        ));
        assert!(matches!(
            DisplayedTransactionSource::from(TransactionSource::Coinbase),
            DisplayedTransactionSource::Coinbase
        ));
        assert!(matches!(
            DisplayedTransactionSource::from(TransactionSource::OneSided),
            DisplayedTransactionSource::OneSided
        ));
        assert!(matches!(
            DisplayedTransactionSource::from(TransactionSource::Unknown),
            DisplayedTransactionSource::Unknown
        ));
    }

    #[test]
    fn status_maps_exhaustively() {
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Pending),
            DisplayedTransactionStatus::Pending
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Unconfirmed),
            DisplayedTransactionStatus::Unconfirmed
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Confirmed),
            DisplayedTransactionStatus::Confirmed
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Cancelled),
            DisplayedTransactionStatus::Cancelled
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Reorganized),
            DisplayedTransactionStatus::Reorganized
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Rejected),
            DisplayedTransactionStatus::Rejected
        ));
        assert!(matches!(
            DisplayedTransactionStatus::from(TransactionDisplayStatus::Locked),
            DisplayedTransactionStatus::Locked
        ));
    }
}
