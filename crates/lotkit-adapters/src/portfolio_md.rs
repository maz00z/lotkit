use crate::error::AdapterError;
use crate::{parse_decimal_clean, parse_flexible_date};
use lotkit_core::types::{FxTable, InvestmentEvent, Money};
use rust_decimal::Decimal;
use std::collections::HashMap;

fn extract_section_lines<'a>(markdown: &'a str, heading: &str) -> Option<Vec<&'a str>> {
    let target = heading.trim().to_ascii_lowercase();
    let mut in_section = false;
    let mut out = Vec::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !in_section {
            let lower = trimmed.to_ascii_lowercase();
            if lower == target || lower.starts_with(&format!("{target} ")) {
                in_section = true;
            }
            continue;
        }
        if trimmed.starts_with('#') {
            break;
        }
        out.push(line);
    }
    if in_section { Some(out) } else { None }
}

fn split_pipe_row(line: &str) -> Vec<String> {
    let mut trimmed = line.trim();
    if let Some(stripped) = trimmed.strip_prefix('|') {
        trimmed = stripped;
    }
    if let Some(stripped) = trimmed.strip_suffix('|') {
        trimmed = stripped;
    }
    trimmed.split('|').map(|c| c.trim().to_string()).collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|c| {
            let t = c.trim();
            !t.is_empty() && t.chars().all(|ch| ch == '-' || ch == ':' || ch == ' ')
        })
        && cells.iter().any(|c| c.contains('-'))
}

fn parse_gfm_table(
    lines: &[&str],
    section_name: &str,
) -> Result<(Vec<String>, Vec<Vec<String>>), AdapterError> {
    let mut header: Option<Vec<String>> = None;
    let mut seen_separator = false;
    let mut rows = Vec::new();

    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if header.is_some() && seen_separator {
                break;
            }
            continue;
        }
        if !trimmed.contains('|') {
            if header.is_some() && seen_separator {
                break;
            }
            continue;
        }
        let cells = split_pipe_row(trimmed);
        if header.is_none() {
            header = Some(cells);
            continue;
        }
        if !seen_separator {
            if is_separator_row(&cells) {
                seen_separator = true;
                continue;
            }
            return Err(AdapterError::Parse(format!(
                "expected GFM separator row under {section_name}"
            )));
        }
        if is_separator_row(&cells) {
            continue;
        }
        rows.push(cells);
    }

    match (header, seen_separator) {
        (Some(h), true) => Ok((h, rows)),
        _ => Err(AdapterError::MissingSection(section_name.to_string())),
    }
}

fn header_index(headers: &[String]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (idx, h) in headers.iter().enumerate() {
        map.insert(h.trim().to_ascii_lowercase(), idx);
    }
    map
}

fn cell_opt<'a>(row: &'a [String], map: &HashMap<String, usize>, keys: &[&str]) -> Option<&'a str> {
    for k in keys {
        if let Some(&idx) = map.get(&k.to_ascii_lowercase())
            && let Some(val) = row.get(idx)
        {
            return Some(val.trim());
        }
    }
    None
}

fn cell_req<'a>(
    row: &'a [String],
    map: &HashMap<String, usize>,
    keys: &[&str],
    label: &str,
    row_num: usize,
) -> Result<&'a str, AdapterError> {
    cell_opt(row, map, keys).ok_or_else(|| {
        AdapterError::Parse(format!(
            "missing column '{label}' at markdown row {row_num}"
        ))
    })
}

fn is_currency_code(s: &str) -> bool {
    let t = s.trim();
    t.len() == 3 && t.chars().all(|c| c.is_ascii_alphabetic())
}

fn parse_money_cell(
    raw: &str,
    allow_empty_zero: bool,
    context: &str,
) -> Result<Money, AdapterError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-" {
        if allow_empty_zero {
            return Ok(Money::aud(Decimal::ZERO));
        }
        return Err(AdapterError::Parse(format!(
            "empty money cell for {context}"
        )));
    }

    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    match tokens.as_slice() {
        [single] => {
            if let Some(rest) = single.strip_prefix("US$") {
                let amount = parse_decimal_clean(rest, context)?;
                return Ok(Money::new(amount, "USD"));
            }
            if let Some(rest) = single
                .strip_prefix("AU$")
                .or_else(|| single.strip_prefix("A$"))
            {
                let amount = parse_decimal_clean(rest, context)?;
                return Ok(Money::aud(amount));
            }
            let amount = parse_decimal_clean(single, context)?;
            Ok(Money::aud(amount))
        }
        [a, b] => {
            if is_currency_code(b) {
                let amount = parse_decimal_clean(a, context)?;
                Ok(Money::new(amount, *b))
            } else if is_currency_code(a) {
                let amount = parse_decimal_clean(b, context)?;
                Ok(Money::new(amount, *a))
            } else {
                Err(AdapterError::Parse(format!(
                    "invalid money cell '{raw}' for {context}"
                )))
            }
        }
        _ => Err(AdapterError::Parse(format!(
            "invalid money cell '{raw}' for {context}"
        ))),
    }
}

pub fn load_portfolio_markdown(
    ledger_md: &str,
    config_md: &str,
) -> Result<(Vec<InvestmentEvent>, FxTable), AdapterError> {
    let trades_lines = extract_section_lines(ledger_md, "## Trades")
        .ok_or_else(|| AdapterError::MissingSection("## Trades".to_string()))?;
    let (trade_headers, trade_rows) = parse_gfm_table(&trades_lines, "## Trades")?;
    let trade_map = header_index(&trade_headers);

    let mut events = Vec::with_capacity(trade_rows.len());
    for (idx, row) in trade_rows.iter().enumerate() {
        let row_num = idx + 1;
        let date_str = cell_req(row, &trade_map, &["date"], "Date", row_num)?;
        let date = parse_flexible_date(date_str, &format!("Trades row {row_num} Date"))?;
        let platform = cell_req(row, &trade_map, &["platform"], "Platform", row_num)?.to_string();
        let symbol = cell_req(row, &trade_map, &["asset", "symbol"], "Asset", row_num)?.to_string();
        let action = cell_req(row, &trade_map, &["action"], "Action", row_num)?;
        let units_str = cell_req(row, &trade_map, &["units"], "Units", row_num)?;
        let units = parse_decimal_clean(units_str, &format!("Trades row {row_num} Units"))?;
        let price_str = cell_req(
            row,
            &trade_map,
            &["price (aud)", "price"],
            "Price (AUD)",
            row_num,
        )?;
        let unit_price =
            parse_money_cell(price_str, false, &format!("Trades row {row_num} Price"))?;
        let fee_str = cell_opt(row, &trade_map, &["fee (aud)", "fee"]).unwrap_or("");
        let fee = parse_money_cell(fee_str, true, &format!("Trades row {row_num} Fee"))?;
        let notes = cell_opt(row, &trade_map, &["notes"])
            .unwrap_or("")
            .to_string();
        let id = format!("md-trade-{row_num}");

        let event = match action.trim().to_ascii_lowercase().as_str() {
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
            "buy" => InvestmentEvent::Buy {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                notes,
            },
            "sell" => InvestmentEvent::Sell {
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
            "drp" => InvestmentEvent::Drp {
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
                    "unsupported action '{other}' at Trades row {row_num}"
                )));
            }
        };
        events.push(event);
    }

    let fx_lines = extract_section_lines(config_md, "## FX")
        .ok_or_else(|| AdapterError::MissingSection("## FX".to_string()))?;
    let (fx_headers, fx_rows) = parse_gfm_table(&fx_lines, "## FX")?;
    let fx_map = header_index(&fx_headers);

    let mut fx = FxTable::aud_default();
    let (rate_col_key, quote_currency) = fx_headers
        .iter()
        .find_map(|h| {
            let lower = h.trim().to_ascii_lowercase();
            lower
                .strip_prefix("aud/")
                .filter(|q| is_currency_code(q))
                .map(|q| (lower.clone(), q.to_ascii_uppercase()))
        })
        .unwrap_or_else(|| ("aud/usd".to_string(), "USD".to_string()));

    for (idx, row) in fx_rows.iter().enumerate() {
        let row_num = idx + 1;
        let date_str = cell_req(row, &fx_map, &["date"], "Date", row_num)?;
        let date = parse_flexible_date(date_str, &format!("FX row {row_num} Date"))?;
        let rate_str = cell_req(
            row,
            &fx_map,
            &[rate_col_key.as_str(), "aud/usd", "rate"],
            "AUD/USD",
            row_num,
        )?;
        let rate = parse_decimal_clean(rate_str, &format!("FX row {row_num} rate"))?;
        fx.insert(date, quote_currency.as_str(), rate);
    }

    Ok((events, fx))
}
