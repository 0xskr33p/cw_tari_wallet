//! Overflow-checked fees from the kernels of a signed transaction.

use anyhow::{ensure, Result};
use tari_transaction_components::transaction_components::Transaction;

pub(crate) fn kernel_fee(transaction: &Transaction) -> Result<u64> {
    ensure!(
        !transaction.body().kernels().is_empty(),
        "Signed transaction has no kernels"
    );
    transaction
        .body()
        .kernels()
        .iter()
        .try_fold(0_u64, |sum, kernel| {
            sum.checked_add(kernel.fee.0)
                .ok_or_else(|| anyhow::anyhow!("Signed transaction fee overflow"))
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;
    use tari_transaction_components::transaction_components::TransactionKernel;
    use tari_transaction_components::MicroMinotari;

    fn signed_transaction(fees: &[u64]) -> Transaction {
        Transaction::new(
            vec![],
            vec![],
            fees.iter()
                .map(|fee| {
                    TransactionKernel::new_current_version(
                        Default::default(),
                        MicroMinotari(*fee),
                        0,
                        Default::default(),
                        Default::default(),
                        None,
                    )
                })
                .collect(),
            Default::default(),
            Default::default(),
        )
    }

    #[test]
    fn signed_kernel_fee_is_summed_and_invalid_totals_are_rejected() {
        assert_eq!(kernel_fee(&signed_transaction(&[700])).unwrap(), 700);
        assert_eq!(kernel_fee(&signed_transaction(&[300, 400])).unwrap(), 700);
        assert!(kernel_fee(&signed_transaction(&[])).is_err());
        assert!(kernel_fee(&signed_transaction(&[u64::MAX, 1])).is_err());
    }
}
