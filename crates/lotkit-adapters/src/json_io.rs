use crate::error::AdapterError;
use crate::{build_header_map, find_col, parse_decimal_clean, parse_flexible_date, require_col};
use chrono::NaiveDate;
use lotkit_core::types::{FxTable, InvestmentEvent, Money, ParcelMethod};
use rust_decimal::Decimal;
use serde::Deserialize;
use std::collections::BTreeMap;

pub fn load_events_jsonl(content: &str) -> Result<Vec<InvestmentEvent>, AdapterError> {
    let mut events = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let ev: InvestmentEvent = serde_json::from_str(trimmed)?;
        events.push(ev);
    }
    Ok(events)
}

#[derive(Deserialize)]
struct FlatFxRate {
    date: NaiveDate,
    currency: String,
    rate: Decimal,
}

#[derive(Deserialize)]
struct FlatFxJson {
    #[serde(default = "default_aud")]
    base_currency: String,
    rates: Vec<FlatFxRate>,
}

fn default_aud() -> String {
    "AUD".to_string()
}

pub fn load_fx_json(content: &str) -> Result<FxTable, AdapterError> {
    if let Ok(table) = serde_json::from_str::<FxTable>(content) {
        return Ok(table);
    }
    let flat: FlatFxJson = serde_json::from_str(content)?;
    let mut table = FxTable {
        base_currency: flat.base_currency.to_uppercase(),
        rates: BTreeMap::new(),
    };
    for entry in flat.rates {
        table.insert(entry.date, entry.currency, entry.rate);
    }
    Ok(table)
}

fn parse_method_opt(raw: &str) -> Result<Option<ParcelMethod>, AdapterError> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    match t.to_ascii_lowercase().as_str() {
        "fifo" => Ok(Some(ParcelMethod::Fifo)),
        "lifo" => Ok(Some(ParcelMethod::Lifo)),
        "hifo" => Ok(Some(ParcelMethod::Hifo)),
        "min_cgt" | "mincgt" => Ok(Some(ParcelMethod::MinCgt)),
        _ => Err(AdapterError::Parse(format!(
            "unknown parcel method '{raw}'"
        ))),
    }
}

pub fn load_events_csv(content: &str) -> Result<Vec<InvestmentEvent>, AdapterError> {
    if content.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(content.as_bytes());
    let headers = reader.headers()?.clone();
    if headers.is_empty() {
        return Ok(Vec::new());
    }
    let header_map = build_header_map(&headers);

    let mut events = Vec::new();
    for (idx, result) in reader.records().enumerate() {
        let row_num = idx + 2;
        let record = result?;
        if record.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        let id_raw = find_col(&record, &header_map, &["id"]).unwrap_or("");
        let id = if id_raw.is_empty() {
            format!("csv-{}", idx + 1)
        } else {
            id_raw.to_string()
        };
        let date_str = require_col(&record, &header_map, &["date"], "date", row_num)?;
        let date = parse_flexible_date(date_str, &format!("row {row_num} date"))?;
        let kind =
            require_col(&record, &header_map, &["type"], "type", row_num)?.to_ascii_lowercase();
        let symbol = require_col(&record, &header_map, &["symbol"], "symbol", row_num)?.to_string();
        let platform = find_col(&record, &header_map, &["platform"])
            .unwrap_or("")
            .to_string();
        let notes = find_col(&record, &header_map, &["notes"])
            .unwrap_or("")
            .to_string();

        let price_ccy = find_col(&record, &header_map, &["price_currency"])
            .filter(|s| !s.is_empty())
            .unwrap_or("AUD");
        let fee_ccy = find_col(&record, &header_map, &["fee_currency"])
            .filter(|s| !s.is_empty())
            .unwrap_or(price_ccy);

        let parse_trade_fields = || -> Result<(Decimal, Money, Money), AdapterError> {
            let units_str = require_col(&record, &header_map, &["units"], "units", row_num)?;
            let units = parse_decimal_clean(units_str, &format!("row {row_num} units"))?;
            let price_str =
                require_col(&record, &header_map, &["unit_price"], "unit_price", row_num)?;
            let price = parse_decimal_clean(price_str, &format!("row {row_num} unit_price"))?;
            let fee_str = find_col(&record, &header_map, &["fee"]).unwrap_or("");
            let fee_amt = if fee_str.is_empty() {
                Decimal::ZERO
            } else {
                parse_decimal_clean(fee_str, &format!("row {row_num} fee"))?
            };
            Ok((
                units,
                Money::new(price, price_ccy),
                Money::new(fee_amt, fee_ccy),
            ))
        };

        let param1 = find_col(&record, &header_map, &["param1"]).unwrap_or("");
        let param2 = find_col(&record, &header_map, &["param2"]).unwrap_or("");

        let event = match kind.as_str() {
            "open" => {
                let (units, unit_price, fee) = parse_trade_fields()?;
                InvestmentEvent::Open {
                    id,
                    date,
                    symbol,
                    platform,
                    units,
                    unit_price,
                    fee,
                    notes,
                }
            }
            "buy" => {
                let (units, unit_price, fee) = parse_trade_fields()?;
                InvestmentEvent::Buy {
                    id,
                    date,
                    symbol,
                    platform,
                    units,
                    unit_price,
                    fee,
                    notes,
                }
            }
            "drp" => {
                let (units, unit_price, _) = parse_trade_fields()?;
                let residual_cash_base = if param1.is_empty() {
                    Decimal::ZERO
                } else {
                    parse_decimal_clean(
                        param1,
                        &format!("row {row_num} param1 residual_cash_base"),
                    )?
                };
                InvestmentEvent::Drp {
                    id,
                    date,
                    symbol,
                    platform,
                    units,
                    unit_price,
                    residual_cash_base,
                    notes,
                }
            }
            "sell" => {
                let (units, unit_price, fee) = parse_trade_fields()?;
                let method = parse_method_opt(param1)?;
                InvestmentEvent::Sell {
                    id,
                    date,
                    symbol,
                    platform,
                    units,
                    unit_price,
                    fee,
                    method,
                    specific_lots: Vec::new(),
                    notes,
                }
            }
            "split" => {
                let numerator =
                    parse_decimal_clean(param1, &format!("row {row_num} split numerator"))?;
                let denominator =
                    parse_decimal_clean(param2, &format!("row {row_num} split denominator"))?;
                InvestmentEvent::Split {
                    id,
                    date,
                    symbol,
                    numerator,
                    denominator,
                    notes,
                }
            }
            "amit_cost_base_adj" | "amit" => {
                let per_unit_delta_base = parse_decimal_clean(
                    param1,
                    &format!("row {row_num} amit per_unit_delta_base"),
                )?;
                let tax_year = if param2.is_empty() {
                    None
                } else {
                    Some(param2.to_string())
                };
                InvestmentEvent::AmitCostBaseAdj {
                    id,
                    date,
                    symbol,
                    per_unit_delta_base,
                    tax_year,
                    notes,
                }
            }
            "return_of_capital" | "roc" => {
                let per_unit_return_base = parse_decimal_clean(
                    param1,
                    &format!("row {row_num} return_of_capital per_unit_return_base"),
                )?;
                InvestmentEvent::ReturnOfCapital {
                    id,
                    date,
                    symbol,
                    per_unit_return_base,
                    notes,
                }
            }
            "merger_delist" | "merger" => {
                if param1.is_empty() {
                    return Err(AdapterError::Parse(format!(
                        "row {row_num} merger_delist missing param1 (new_symbol)"
                    )));
                }
                let ratio_new_per_old = parse_decimal_clean(
                    param2,
                    &format!("row {row_num} merger_delist ratio_new_per_old"),
                )?;
                InvestmentEvent::MergerDelist {
                    id,
                    date,
                    old_symbol: symbol,
                    new_symbol: param1.to_string(),
                    ratio_new_per_old,
                    tax_rollover: true,
                    cash_boot_per_old_base: Decimal::ZERO,
                    notes,
                }
            }
            other => {
                return Err(AdapterError::Parse(format!(
                    "unsupported CSV event type '{other}' at row {row_num}"
                )));
            }
        };
        events.push(event);
    }
    Ok(events)
}
