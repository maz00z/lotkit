#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod ato;
pub mod engine;
pub mod error;
pub mod optimizer;
pub mod types;

pub use ato::{au_financial_year, is_au_cgt_discount_eligible, summarize_financial_years};
pub use engine::replay;
pub use error::LotkitError;
pub use optimizer::simulate_what_if_sell;
pub use types::*;
