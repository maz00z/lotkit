# Contributing to `lotkit`

Bug reports with anonymized real-world broker/AMMA edge cases are the highest-value contribution you can make.

## Before Opening a PR

1. Run the full verification suite:
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
2. Keep production crates panic-free (`deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)`).
3. Use `rust_decimal::Decimal` for all quantities, prices, FX rates, and tax math—never `f64`.
4. Add a minimal unit test or `proptest` invariant for every bug fix or new jurisdiction rule.
5. Never commit real personal financial data; use synthetic fixtures only.
