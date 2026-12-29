#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod brokers;
pub mod error;
pub mod export;
pub mod json_io;
pub mod portfolio_md;

pub use brokers::{load_amma_csv, load_stake_csv};
pub use error::AdapterError;
pub use export::{
    export_beancount, export_hledger, render_status_markdown, render_tax_report_markdown,
    render_what_if_markdown,
};
pub use json_io::{load_events_csv, load_events_jsonl, load_fx_json};
pub use portfolio_md::load_portfolio_markdown;

use chrono::NaiveDate;
use csv::StringRecord;
use rust_decimal::Decimal;
use std::collections::HashMap;
use std::str::FromStr;

pub fn blake3_hex(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub(crate) fn parse_decimal_clean(raw: &str, context: &str) -> Result<Decimal, AdapterError> {
    let cleaned = raw.trim().replace(['$', ','], "");
    if cleaned.is_empty() {
        return Err(AdapterError::Parse(format!(
            "empty numeric value for {context}"
        )));
    }
    Decimal::from_str(&cleaned)
        .map_err(|e| AdapterError::Parse(format!("invalid decimal '{raw}' for {context}: {e}")))
}

pub(crate) fn parse_flexible_date(raw: &str, context: &str) -> Result<NaiveDate, AdapterError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AdapterError::Parse(format!("empty date for {context}")));
    }
    let formats = ["%Y-%m-%d", "%d/%m/%Y", "%d-%m-%Y", "%Y/%m/%d"];
    for fmt in formats {
        if let Ok(d) = NaiveDate::parse_from_str(trimmed, fmt) {
            return Ok(d);
        }
    }
    if trimmed.len() >= 10
        && let Ok(d) = NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d")
    {
        return Ok(d);
    }
    Err(AdapterError::Parse(format!(
        "invalid date '{raw}' for {context}"
    )))
}

pub(crate) fn build_header_map(headers: &StringRecord) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        map.insert(h.trim().to_ascii_lowercase(), idx);
    }
    map
}

pub(crate) fn find_col<'a>(
    record: &'a StringRecord,
    headers: &HashMap<String, usize>,
    candidates: &[&str],
) -> Option<&'a str> {
    for name in candidates {
        if let Some(&idx) = headers.get(&name.to_ascii_lowercase())
            && let Some(val) = record.get(idx)
        {
            return Some(val.trim());
        }
    }
    None
}

pub(crate) fn require_col<'a>(
    record: &'a StringRecord,
    headers: &HashMap<String, usize>,
    candidates: &[&str],
    label: &str,
    row_num: usize,
) -> Result<&'a str, AdapterError> {
    find_col(record, headers, candidates)
        .ok_or_else(|| AdapterError::Parse(format!("missing column '{label}' at row {row_num}")))
}
