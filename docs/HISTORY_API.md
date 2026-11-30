# History presentation API

`get_transactions`, send results and scanner events retain the v0.4.0 contract.
For outgoing payments, their `amount` is the legacy debit, including fees.
Their existing fee and provisional-reference values are preserved.

Consumers that need verified presentation data should use
`get_transaction_history(wallet_name, limit, offset)`. Cake treats scanner events
as refresh notifications and reloads this API after sends and scan updates.

| Field in `TransactionHistoryDto` | Source and meaning |
| --- | --- |
| `transaction` | Original `DisplayedTransactionDto`, with legacy values. |
| `net_debit` | Outgoing ledger inputs minus account credits, including fees; integer microTari. Absent for incoming rows, subtraction underflow, or a debit smaller than a verified fee. |
| `recipient_amount` | Net debit minus the sum of saved signed kernel fees; integer microTari. Absent when either value is unavailable or the result is not positive. For a batch, this is the combined amount, not the amount for its first address. |
| `verified_fee` | Sum of fees in the saved signed transaction's kernels; integer microTari. Absent if that transaction is unavailable, unreadable, has no kernels, or the sum overflows. A missing fee is not zero. |
| `confirmed_payrefs` | References built from mined chain data. Incoming references require matching received outputs. Outgoing references use recipient outputs present in the saved signed transaction, excluding change. Restored memo hints alone do not produce confirmed references. |
| `recipient_verified` | True only when a single recipient's address and amount agree with the change output bound to the saved signed transaction. Batches, restored sends without that evidence and send-all without change cannot prefill a payment. |

Block recovery prefers the account's output at the transaction height over a
stored row hash or the scanned-height lookup. Removed and reorganized rows do
not acquire confirmed references. Block, signed fee and recipient reads are
independent: an optional metadata failure leaves the legacy row and all other
available fields intact. Mandatory account and page reads still return errors.
Enrichment uses the connection already held for the page; it does not acquire an
additional pool or connection, and scanner event conversion performs no enrichment.

`history_optional_read_failures_and_malformed_blobs_preserve_legacy_rows` covers
an unavailable signed-transaction table, a generated corpus of malformed signed
blobs, a mandatory page-read failure and recovery after restoring valid data.
`concrete_quote_cleanup_failure_preserves_locks_and_allows_recovery` checks that
a refused expiry update preserves locked inputs and that a later quote recovers
after the database refusal is removed. These are hermetic Tier A tests in
`verify/tests/tier_a_fixture_replay.rs`.

The older send methods remain supported. Their behavior has no absolute fee
ceiling; `max_fee` applies only to `send_transaction_at_fee_limit`. Cake's
confirmed sends use that method, which checks the actual signed fee before
broadcast. Closing a send stream does not cancel an already-started payment.
