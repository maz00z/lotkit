#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use chrono::NaiveDate;
use lotkit_adapters::{
    blake3_hex, load_amma_csv, load_events_csv, load_events_jsonl, load_fx_json, load_stake_csv,
    render_status_markdown, render_tax_report_markdown, render_what_if_markdown,
};
use lotkit_core::types::{
    EngineConfig, FxTable, InvestmentEvent, Jurisdiction, ParcelMethod, PortfolioState,
    WhatIfSellComparison, WhatIfSellRequest,
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use wasm_bindgen::prelude::*;

const SAMPLE_AU_ETF_AMIT: &str = include_str!("../../../examples/au_etf_amit_5yr.jsonl");
const SAMPLE_USD_MIN_CGT: &str = include_str!("../../../examples/stake_usd_min_cgt.jsonl");
const SAMPLE_FX_AUD: &str = include_str!("../../../examples/fx_aud.json");

struct Redactor {
    symbols: BTreeMap<String, String>,
    platforms: BTreeMap<String, String>,
    parcels: BTreeMap<String, String>,
    events: BTreeMap<String, String>,
}

impl Redactor {
    fn new() -> Self {
        Self {
            symbols: BTreeMap::new(),
            platforms: BTreeMap::new(),
            parcels: BTreeMap::new(),
            events: BTreeMap::new(),
        }
    }

    fn alias_symbol(&mut self, raw: &str) -> String {
        let key = raw.to_ascii_uppercase();
        let next = self.symbols.len() + 1;
        self.symbols
            .entry(key)
            .or_insert_with(|| format!("ASSET_{next:02}"))
            .clone()
    }

    fn alias_platform(&mut self, raw: &str) -> String {
        let next = self.platforms.len() + 1;
        self.platforms
            .entry(raw.to_string())
            .or_insert_with(|| format!("PLATFORM_{next:02}"))
            .clone()
    }

    fn alias_parcel(&mut self, raw: &str) -> String {
        let next = self.parcels.len() + 1;
        self.parcels
            .entry(raw.to_string())
            .or_insert_with(|| format!("LOT_{next:03}"))
            .clone()
    }

    fn alias_event(&mut self, raw: &str) -> String {
        let next = self.events.len() + 1;
        self.events
            .entry(raw.to_string())
            .or_insert_with(|| format!("EVT_{next:03}"))
            .clone()
    }

    fn redact_state(&mut self, state: &PortfolioState) -> PortfolioState {
        let mut out = state.clone();
        for p in &mut out.open_parcels {
            p.symbol = self.alias_symbol(&p.symbol);
            p.platform = self.alias_platform(&p.platform);
            p.parcel_id = self.alias_parcel(&p.parcel_id);
            p.source_event_id = self.alias_event(&p.source_event_id);
        }
        for p in &mut out.closed_parcels {
            p.symbol = self.alias_symbol(&p.symbol);
            p.platform = self.alias_platform(&p.platform);
            p.parcel_id = self.alias_parcel(&p.parcel_id);
            p.source_event_id = self.alias_event(&p.source_event_id);
        }
        for ev in &mut out.realised_events {
            ev.symbol = self.alias_symbol(&ev.symbol);
            ev.parcel_id = self.alias_parcel(&ev.parcel_id);
            ev.event_id = self.alias_event(&ev.event_id);
        }
        let mut drp = BTreeMap::new();
        for (sym, val) in &state.drp_residual_cash_base {
            let alias = self.alias_symbol(sym);
            drp.insert(alias, *val);
        }
        out.drp_residual_cash_base = drp;
        out
    }

    fn redact_what_if(&mut self, cmp: &WhatIfSellComparison) -> WhatIfSellComparison {
        let mut out = cmp.clone();
        out.symbol = self.alias_symbol(&out.symbol);
        for m in &mut out.comparisons {
            for pick in &mut m.picks {
                pick.parcel_id = self.alias_parcel(&pick.parcel_id);
            }
        }
        out
    }
}

#[derive(Debug, Serialize)]
struct ReplayPayload {
    state: PortfolioState,
    status_markdown: String,
    tax_report_markdown: String,
    redacted_ai_summary: String,
    blake3_digest: String,
    event_count: usize,
    symbols: Vec<String>,
}

#[derive(Debug, Serialize)]
struct WhatIfPayload {
    comparison: WhatIfSellComparison,
    markdown: String,
    redacted_ai_summary: String,
}

#[derive(Debug, Serialize)]
struct SampleBundle {
    name: &'static str,
    label: &'static str,
    format: &'static str,
    events_text: &'static str,
    fx_json: &'static str,
    default_symbol: &'static str,
    default_date: &'static str,
    default_price: &'static str,
    default_units: &'static str,
    default_fee: &'static str,
    default_marginal_rate: &'static str,
}

fn to_js_err(msg: impl ToString) -> JsValue {
    JsValue::from_str(&msg.to_string())
}

fn parse_method(raw: &str) -> ParcelMethod {
    match raw.trim().to_ascii_lowercase().as_str() {
        "lifo" => ParcelMethod::Lifo,
        "hifo" => ParcelMethod::Hifo,
        "min-cgt" | "min_cgt" | "mincgt" => ParcelMethod::MinCgt,
        _ => ParcelMethod::Fifo,
    }
}

fn detect_format_from_content(raw_format: &str, content: &str) -> &'static str {
    match raw_format.trim().to_ascii_lowercase().as_str() {
        "jsonl" | "ndjson" => "jsonl",
        "csv" => "csv",
        "stake" => "stake",
        _ => {
            let first = content
                .lines()
                .find(|l| {
                    let t = l.trim();
                    !t.is_empty() && !t.starts_with('#')
                })
                .unwrap_or("");
            if first.trim_start().starts_with('{') {
                "jsonl"
            } else {
                let lower = first.to_ascii_lowercase();
                if (lower.contains("effective price")
                    || lower.contains("settlement date")
                    || lower.contains("side"))
                    && !lower.contains("unit_price")
                {
                    "stake"
                } else {
                    "csv"
                }
            }
        }
    }
}

fn infer_single_currency(events: &[InvestmentEvent]) -> Option<String> {
    let mut currencies = BTreeSet::new();
    for ev in events {
        match ev {
            InvestmentEvent::Open {
                unit_price, fee, ..
            }
            | InvestmentEvent::Buy {
                unit_price, fee, ..
            }
            | InvestmentEvent::Sell {
                unit_price, fee, ..
            } => {
                currencies.insert(unit_price.currency.to_ascii_uppercase());
                currencies.insert(fee.currency.to_ascii_uppercase());
            }
            InvestmentEvent::Drp { unit_price, .. } => {
                currencies.insert(unit_price.currency.to_ascii_uppercase());
            }
            InvestmentEvent::Split { .. }
            | InvestmentEvent::AmitCostBaseAdj { .. }
            | InvestmentEvent::ReturnOfCapital { .. }
            | InvestmentEvent::MergerDelist { .. }
            | InvestmentEvent::Demerger { .. } => {}
        }
    }
    if currencies.len() == 1 {
        currencies.into_iter().next()
    } else {
        None
    }
}

fn replay_internal(
    events_text: &str,
    format: &str,
    fx_json: &str,
    amma_csv: &str,
    method: &str,
    carry_forward_loss: &str,
) -> Result<(PortfolioState, EngineConfig, String, usize), String> {
    if events_text.trim().is_empty() {
        return Err(
            "No trade events provided. Drop a broker CSV or click Try sample portfolio."
                .to_string(),
        );
    }

    let resolved_fmt = detect_format_from_content(format, events_text);
    let mut events = match resolved_fmt {
        "jsonl" => load_events_jsonl(events_text).map_err(|e| e.to_string())?,
        "stake" => load_stake_csv(events_text).map_err(|e| e.to_string())?,
        _ => load_events_csv(events_text).map_err(|e| e.to_string())?,
    };

    if !amma_csv.trim().is_empty() {
        let amma = load_amma_csv(amma_csv).map_err(|e| e.to_string())?;
        events.extend(amma);
    }

    let mut fx = FxTable::aud_default();
    let has_explicit_fx = if !fx_json.trim().is_empty() {
        let loaded = load_fx_json(fx_json).map_err(|e| e.to_string())?;
        fx.base_currency = loaded.base_currency;
        for ((d, c), r) in loaded.rates {
            fx.insert(d, c, r);
        }
        true
    } else {
        false
    };

    if !has_explicit_fx && let Some(single) = infer_single_currency(&events) {
        fx.base_currency = single;
    }

    let cfl = if carry_forward_loss.trim().is_empty() {
        Decimal::ZERO
    } else {
        Decimal::from_str(carry_forward_loss.trim())
            .map_err(|e| format!("Invalid carry-forward loss '{carry_forward_loss}': {e}"))?
    };

    let jurisdiction = if fx.base_currency.eq_ignore_ascii_case("AUD") {
        Jurisdiction::AuAto
    } else {
        Jurisdiction::GlobalRoc
    };

    let config = EngineConfig {
        jurisdiction,
        default_method: parse_method(method),
        base_currency: fx.base_currency.clone(),
        carry_forward_loss_base: cfl,
        ..EngineConfig::default()
    };

    let state = lotkit_core::replay(&events, &fx, &config).map_err(|e| e.to_string())?;
    let mut digest_input = String::new();
    digest_input.push_str(events_text);
    digest_input.push('\n');
    digest_input.push_str(fx_json);
    digest_input.push('\n');
    digest_input.push_str(amma_csv);
    let digest = blake3_hex(digest_input.as_bytes());
    Ok((state, config, digest, events.len()))
}

fn build_ai_summary(state: &PortfolioState, digest: &str) -> String {
    let mut redactor = Redactor::new();
    let redacted = redactor.redact_state(state);
    let mut out = String::new();
    out.push_str("Here is my anonymized parcel summary computed locally by lotkit (tickers, brokers, and lot IDs redacted).\n");
    out.push_str(&format!(
        "Base currency: {} | Source BLAKE3: {}\n\n",
        redacted.base_currency,
        &digest[..12.min(digest.len())]
    ));
    out.push_str(&render_status_markdown(&redacted));
    out.push('\n');
    out.push_str(&render_tax_report_markdown(&redacted, None));
    out.push_str("\nPlease double-check the FY CGT summary, highlight any upcoming 12-month discount cliffs, and suggest questions to ask my accountant. (Informational only, not tax advice.)\n");
    out
}

fn build_what_if_ai_summary(cmp: &WhatIfSellComparison) -> String {
    let mut redactor = Redactor::new();
    let redacted = redactor.redact_what_if(cmp);
    let mut out = String::new();
    out.push_str("Here is my anonymized what-if disposal simulation computed locally by lotkit (tickers and lot IDs redacted).\n\n");
    out.push_str(&render_what_if_markdown(&redacted));
    out.push_str("\nPlease explain why the winning parcel selection saves tax compared to FIFO and note any record-keeping steps for specific parcel identification. (Informational only, not tax advice.)\n");
    out
}

#[wasm_bindgen]
pub fn sample_au_etf_amit() -> String {
    let bundle = SampleBundle {
        name: "au_etf_amit",
        label: "5-Year AU ETF (AMIT + E10)",
        format: "jsonl",
        events_text: SAMPLE_AU_ETF_AMIT,
        fx_json: "",
        default_symbol: "VAS",
        default_date: "2026-06-20",
        default_price: "106.50",
        default_units: "50",
        default_fee: "3.00",
        default_marginal_rate: "0.37",
    };
    serde_json::to_string(&bundle).unwrap_or_else(|_| "{}".to_string())
}

#[wasm_bindgen]
pub fn sample_usd_min_cgt() -> String {
    let bundle = SampleBundle {
        name: "usd_min_cgt",
        label: "USD Multi-Lot (Min-CGT)",
        format: "jsonl",
        events_text: SAMPLE_USD_MIN_CGT,
        fx_json: SAMPLE_FX_AUD,
        default_symbol: "NVDA",
        default_date: "2026-04-15",
        default_price: "260.00",
        default_units: "50",
        default_fee: "10.00",
        default_marginal_rate: "0.37",
    };
    serde_json::to_string(&bundle).unwrap_or_else(|_| "{}".to_string())
}

#[wasm_bindgen]
pub fn replay_ledger(
    events_text: &str,
    format: &str,
    fx_json: &str,
    amma_csv: &str,
    method: &str,
    carry_forward_loss: &str,
    redact: bool,
) -> Result<String, JsValue> {
    let (state, _config, digest, event_count) = replay_internal(
        events_text,
        format,
        fx_json,
        amma_csv,
        method,
        carry_forward_loss,
    )
    .map_err(to_js_err)?;

    let mut syms: BTreeSet<String> = BTreeSet::new();
    for p in &state.open_parcels {
        syms.insert(p.symbol.clone());
    }
    let ai_summary = build_ai_summary(&state, &digest);

    let out_state = if redact {
        let mut r = Redactor::new();
        r.redact_state(&state)
    } else {
        state
    };

    let payload = ReplayPayload {
        status_markdown: render_status_markdown(&out_state),
        tax_report_markdown: render_tax_report_markdown(&out_state, None),
        redacted_ai_summary: ai_summary,
        blake3_digest: digest,
        event_count,
        symbols: if redact {
            let mut s: BTreeSet<String> = BTreeSet::new();
            for p in &out_state.open_parcels {
                s.insert(p.symbol.clone());
            }
            s.into_iter().collect()
        } else {
            syms.into_iter().collect()
        },
        state: out_state,
    };

    serde_json::to_string(&payload).map_err(to_js_err)
}

#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub fn what_if_sell(
    events_text: &str,
    format: &str,
    fx_json: &str,
    amma_csv: &str,
    symbol: &str,
    sell_date: &str,
    price: &str,
    units: &str,
    raise_amount: &str,
    fee: &str,
    marginal_rate: &str,
    redact: bool,
) -> Result<String, JsValue> {
    let (state, config, _digest, _count) =
        replay_internal(events_text, format, fx_json, amma_csv, "fifo", "0").map_err(to_js_err)?;

    let sym = symbol.trim().to_string();
    if sym.is_empty() {
        return Err(to_js_err("Select a holding ticker to simulate a sale."));
    }
    let parsed_date = NaiveDate::parse_from_str(sell_date.trim(), "%Y-%m-%d")
        .map_err(|e| to_js_err(format!("Enter a sale date in YYYY-MM-DD format ({e}).")))?;
    let unit_price_base = Decimal::from_str(price.trim())
        .map_err(|e| to_js_err(format!("Enter a valid sale price per unit ({e}).")))?;
    let target_units = if units.trim().is_empty() {
        None
    } else {
        Some(
            Decimal::from_str(units.trim())
                .map_err(|e| to_js_err(format!("Enter valid units to sell ({e}).")))?,
        )
    };
    let target_net_proceeds_base = if raise_amount.trim().is_empty() {
        None
    } else {
        Some(
            Decimal::from_str(raise_amount.trim())
                .map_err(|e| to_js_err(format!("Enter a valid target cash amount ({e}).")))?,
        )
    };
    match (target_units, target_net_proceeds_base) {
        (None, None) => {
            return Err(to_js_err(
                "Enter either units to sell or target cash to raise.",
            ));
        }
        (Some(_), Some(_)) => {
            return Err(to_js_err(
                "Fill either units to sell or target cash to raise, not both.",
            ));
        }
        _ => {}
    }
    let fee_base = if fee.trim().is_empty() {
        Decimal::ZERO
    } else {
        Decimal::from_str(fee.trim())
            .map_err(|e| to_js_err(format!("Enter a valid brokerage fee ({e}).")))?
    };
    let marginal_tax_rate = if marginal_rate.trim().is_empty() {
        Decimal::new(37, 2)
    } else {
        Decimal::from_str(marginal_rate.trim())
            .map_err(|e| to_js_err(format!("Enter a valid marginal tax rate like 0.37 ({e}).")))?
    };

    let req = WhatIfSellRequest {
        symbol: sym,
        sell_date: parsed_date,
        unit_price_base,
        fee_base,
        target_units,
        target_net_proceeds_base,
        marginal_tax_rate,
    };

    let cmp = lotkit_core::simulate_what_if_sell(&state, &req, &config).map_err(to_js_err)?;
    let ai_summary = build_what_if_ai_summary(&cmp);
    let out_cmp = if redact {
        let mut r = Redactor::new();
        r.redact_what_if(&cmp)
    } else {
        cmp
    };

    let payload = WhatIfPayload {
        markdown: render_what_if_markdown(&out_cmp),
        redacted_ai_summary: ai_summary,
        comparison: out_cmp,
    };

    serde_json::to_string(&payload).map_err(to_js_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replays_sample_au_etf_and_redacts_cleanly() {
        let (state, _cfg, digest, count) =
            replay_internal(SAMPLE_AU_ETF_AMIT, "jsonl", "", "", "fifo", "0").expect("replay");
        assert_eq!(count, 28);
        assert!(!digest.is_empty());
        assert!(state.fy_summaries.contains_key("FY2023-24"));
        let summary = build_ai_summary(&state, &digest);
        assert!(!summary.contains("VAS"));
        assert!(!summary.contains("VGS"));
        assert!(summary.contains("ASSET_01"));
    }

    #[test]
    fn simulates_usd_min_cgt_savings_and_redacts_symbols() {
        let (state, cfg, _digest, _count) =
            replay_internal(SAMPLE_USD_MIN_CGT, "jsonl", SAMPLE_FX_AUD, "", "fifo", "0")
                .expect("replay");
        let req = WhatIfSellRequest {
            symbol: "NVDA".to_string(),
            sell_date: NaiveDate::from_ymd_opt(2026, 4, 15).expect("date"),
            unit_price_base: Decimal::from(260),
            fee_base: Decimal::from(10),
            target_units: Some(Decimal::from(50)),
            target_net_proceeds_base: None,
            marginal_tax_rate: Decimal::new(37, 2),
        };
        let cmp = lotkit_core::simulate_what_if_sell(&state, &req, &cfg).expect("sim");
        assert_eq!(cmp.best_method, ParcelMethod::MinCgt);
        let summary = build_what_if_ai_summary(&cmp);
        assert!(!summary.contains("NVDA"));
        assert!(summary.contains("ASSET_01"));
        assert!(cmp.tax_saved_vs_fifo_base > Decimal::ZERO);
    }

    #[test]
    fn detects_csv_and_rejects_empty_input() {
        assert_eq!(
            detect_format_from_content("auto", "Side,Symbol,Quantity,Effective Price\n"),
            "stake"
        );
        assert_eq!(
            detect_format_from_content("auto", "id,date,type,symbol,unit_price\n"),
            "csv"
        );
        assert_eq!(
            detect_format_from_content("auto", "{\"type\":\"buy\"}\n"),
            "jsonl"
        );
        assert!(replay_internal("  \n ", "auto", "", "", "fifo", "0").is_err());
    }
}
