use crate::error::AdapterError;
use crate::{build_header_map, find_col, parse_decimal_clean, parse_flexible_date, require_col};
use lotkit_core::types::{InvestmentEvent, Money};
use rust_decimal::Decimal;

pub fn load_stake_csv(content: &str) -> Result<Vec<InvestmentEvent>, AdapterError> {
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

        let date_str = require_col(
            &record,
            &header_map,
            &["settlement date", "trade date", "date"],
            "Settlement Date / Trade Date / Date",
            row_num,
        )?;
        let date = parse_flexible_date(date_str, &format!("Stake row {row_num} date"))?;
        let symbol = require_col(
            &record,
            &header_map,
            &["symbol", "ticker", "code", "instrument"],
            "Symbol / Ticker",
            row_num,
        )?
        .to_string();
        let side = require_col(
            &record,
            &header_map,
            &["side", "action", "type", "transaction type"],
            "Side / Action",
            row_num,
        )?;
        let units_str = require_col(
            &record,
            &header_map,
            &["units", "quantity", "qty", "shares"],
            "Units / Quantity",
            row_num,
        )?;
        let units = parse_decimal_clean(units_str, &format!("Stake row {row_num} units"))?.abs();
        let price_str = require_col(
            &record,
            &header_map,
            &[
                "effective price",
                "price",
                "avg price",
                "execution price",
                "unit price",
            ],
            "Effective Price / Price",
            row_num,
        )?;
        let unit_price_amt =
            parse_decimal_clean(price_str, &format!("Stake row {row_num} price"))?.abs();

        let fee_str =
            find_col(&record, &header_map, &["brokerage", "fee", "commission"]).unwrap_or("");
        let fee_amt = if fee_str.is_empty() || fee_str == "-" {
            Decimal::ZERO
        } else {
            parse_decimal_clean(fee_str, &format!("Stake row {row_num} brokerage"))?.abs()
        };

        let currency = find_col(&record, &header_map, &["currency", "ccy"])
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|| {
                if symbol.to_ascii_uppercase().ends_with(".AX") {
                    "AUD".to_string()
                } else {
                    "USD".to_string()
                }
            });

        let platform = find_col(&record, &header_map, &["platform", "account"])
            .filter(|s| !s.is_empty())
            .unwrap_or("Stake")
            .to_string();

        let id = find_col(
            &record,
            &header_map,
            &["id", "order id", "transaction id", "reference"],
        )
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("stake-{}", idx + 1));

        let notes = find_col(&record, &header_map, &["notes", "note", "description"])
            .unwrap_or("")
            .to_string();

        let unit_price = Money::new(unit_price_amt, currency.as_str());
        let fee = Money::new(fee_amt, currency.as_str());

        let event = match side.trim().to_ascii_lowercase().as_str() {
            "buy" | "b" | "purchase" => InvestmentEvent::Buy {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                notes,
            },
            "sell" | "s" | "sale" => InvestmentEvent::Sell {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                method: None,
                specific_lots: Vec::new(),
                notes,
            },
            "open" => InvestmentEvent::Open {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                notes,
            },
            "drp" | "dividend reinvestment" => InvestmentEvent::Drp {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                residual_cash_base: Decimal::ZERO,
                notes,
            },
            other => {
                return Err(AdapterError::Parse(format!(
                    "unsupported Stake side '{other}' at row {row_num}"
                )));
            }
        };
        events.push(event);
    }
    Ok(events)
}

pub fn load_amma_csv(content: &str) -> Result<Vec<InvestmentEvent>, AdapterError> {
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
        let date_str = require_col(&record, &header_map, &["date"], "date", row_num)?;
        let date = parse_flexible_date(date_str, &format!("AMMA row {row_num} date"))?;
        let symbol = require_col(
            &record,
            &header_map,
            &["symbol", "ticker"],
            "symbol",
            row_num,
        )?
        .to_string();
        let delta_str = require_col(
            &record,
            &header_map,
            &["per_unit_delta_aud", "per_unit_delta_base", "delta"],
            "per_unit_delta_aud",
            row_num,
        )?;
        let per_unit_delta_base =
            parse_decimal_clean(delta_str, &format!("AMMA row {row_num} per_unit_delta_aud"))?;
        let tax_year = find_col(&record, &header_map, &["tax_year", "fy"])
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let notes = find_col(&record, &header_map, &["notes", "note"])
            .unwrap_or("")
            .to_string();
        let id = find_col(&record, &header_map, &["id"])
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("amma-{}-{}", symbol, idx + 1));

        events.push(InvestmentEvent::AmitCostBaseAdj {
            id,
            date,
            symbol,
            per_unit_delta_base,
            tax_year,
            notes,
        });
    }
    Ok(events)
}
