#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

mod mcp;
mod redact;

use chrono::NaiveDate;
use clap::{Args, Parser, Subcommand, ValueEnum};
use lotkit_adapters::{
    AdapterError, blake3_hex, export_beancount, export_hledger, load_amma_csv, load_events_csv,
    load_events_jsonl, load_fx_json, load_portfolio_markdown, load_stake_csv,
    render_status_markdown, render_tax_report_markdown, render_what_if_markdown,
};
use lotkit_core::error::LotkitError;
use lotkit_core::types::{
    EngineConfig, FinancialYearSummary, FxTable, InvestmentEvent, Jurisdiction, ParcelMethod,
    PortfolioState, RealisedGainEvent, WhatIfSellComparison, WhatIfSellRequest,
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum CliError {
    #[error("failed to read file '{path}': {source}")]
    ReadFile { path: String, source: io::Error },
    #[error("file '{path}' is not valid UTF-8: {source}")]
    InvalidUtf8 {
        path: String,
        source: std::string::FromUtf8Error,
    },
    #[error("adapter error: {0}")]
    Adapter(#[from] AdapterError),
    #[error("engine error: {0}")]
    Engine(#[from] LotkitError),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("invalid argument: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum InputFormat {
    #[default]
    Auto,
    Jsonl,
    Csv,
    #[value(name = "portfolio-md", alias = "portfolio_md")]
    PortfolioMd,
    Stake,
}

impl InputFormat {
    pub(crate) fn parse_str(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "jsonl" | "ndjson" => Ok(Self::Jsonl),
            "csv" => Ok(Self::Csv),
            "portfolio-md" | "portfolio_md" | "markdown" | "md" => Ok(Self::PortfolioMd),
            "stake" => Ok(Self::Stake),
            other => Err(CliError::InvalidInput(format!(
                "unsupported format '{other}' (expected auto, jsonl, csv, portfolio-md, or stake)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum ParcelMethodArg {
    #[default]
    Fifo,
    Lifo,
    Hifo,
    #[value(name = "min-cgt", alias = "min_cgt")]
    MinCgt,
}

impl From<ParcelMethodArg> for ParcelMethod {
    fn from(value: ParcelMethodArg) -> Self {
        match value {
            ParcelMethodArg::Fifo => Self::Fifo,
            ParcelMethodArg::Lifo => Self::Lifo,
            ParcelMethodArg::Hifo => Self::Hifo,
            ParcelMethodArg::MinCgt => Self::MinCgt,
        }
    }
}

impl ParcelMethodArg {
    pub(crate) fn parse_str(raw: &str) -> Result<Self, CliError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "fifo" => Ok(Self::Fifo),
            "lifo" => Ok(Self::Lifo),
            "hifo" => Ok(Self::Hifo),
            "min-cgt" | "min_cgt" | "mincgt" => Ok(Self::MinCgt),
            other => Err(CliError::InvalidInput(format!(
                "unsupported parcel method '{other}' (expected fifo, lifo, hifo, or min-cgt)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ExportTarget {
    Beancount,
    Hledger,
    Json,
}

/// Deterministic cost-base, AMIT/RoC, corporate-action, and tax-optimal parcel engine.
#[derive(Debug, Parser)]
#[command(name = "lotkit", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Args)]
struct CommonSourceArgs {
    /// Path to the event ledger file (JSONL, CSV, Stake CSV, or portfolio Markdown).
    #[arg(long)]
    events: PathBuf,
    /// Optional path to FX rates JSON file.
    #[arg(long)]
    fx: Option<PathBuf>,
    /// Optional path to an annual AMMA cost-base adjustments CSV to merge into events.
    #[arg(long)]
    amma: Option<PathBuf>,
    /// Input ledger format.
    #[arg(long, value_enum, default_value_t = InputFormat::Auto)]
    format: InputFormat,
    /// Path to config Markdown file containing the ## FX table (used with portfolio-md).
    #[arg(long = "config-md")]
    config_md: Option<PathBuf>,
    /// Default parcel disposal method.
    #[arg(long, value_enum, default_value_t = ParcelMethodArg::Fifo)]
    method: ParcelMethodArg,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Show open tax parcels, adjusted cost bases, and portfolio totals.
    Status {
        #[command(flatten)]
        source: CommonSourceArgs,
        /// Anonymize tickers, platforms, and parcel IDs before output (safe for cloud AI).
        #[arg(long)]
        redact: bool,
        /// Output machine-readable JSON instead of Markdown.
        #[arg(long)]
        json: bool,
    },
    /// Generate financial-year CGT summaries and realised gain events.
    TaxReport {
        #[command(flatten)]
        source: CommonSourceArgs,
        /// Optional financial year filter (e.g. FY2024-25).
        #[arg(long)]
        fy: Option<String>,
        /// Prior-year carry-forward capital loss in base currency.
        #[arg(long = "carry-forward-loss", default_value = "0")]
        carry_forward_loss: Decimal,
        /// Anonymize tickers, platforms, and parcel IDs before output (safe for cloud AI).
        #[arg(long)]
        redact: bool,
        /// Output machine-readable JSON instead of Markdown.
        #[arg(long)]
        json: bool,
    },
    /// Simulate selling a position across FIFO, LIFO, HIFO, and MIN_CGT.
    WhatIf {
        /// Path to the event ledger file.
        #[arg(long)]
        events: PathBuf,
        /// Ticker symbol to simulate selling.
        #[arg(long)]
        symbol: String,
        /// Simulated disposal date (YYYY-MM-DD).
        #[arg(long)]
        date: NaiveDate,
        /// Simulated unit sale price in base currency.
        #[arg(long)]
        price: Decimal,
        /// Target number of units to sell (mutually exclusive with --raise).
        #[arg(long)]
        units: Option<Decimal>,
        /// Target net proceeds to raise in base currency (mutually exclusive with --units).
        #[arg(long)]
        raise: Option<Decimal>,
        /// Simulated brokerage fee in base currency.
        #[arg(long, default_value = "0")]
        fee: Decimal,
        /// Marginal tax rate as a decimal (e.g. 0.37 for 37%).
        #[arg(long = "marginal-rate", default_value = "0.37")]
        marginal_rate: Decimal,
        /// Optional path to FX rates JSON file.
        #[arg(long)]
        fx: Option<PathBuf>,
        /// Optional path to an annual AMMA cost-base adjustments CSV to merge into events.
        #[arg(long)]
        amma: Option<PathBuf>,
        /// Input ledger format.
        #[arg(long, value_enum, default_value_t = InputFormat::Auto)]
        format: InputFormat,
        /// Path to config Markdown file containing the ## FX table (used with portfolio-md).
        #[arg(long = "config-md")]
        config_md: Option<PathBuf>,
        /// Anonymize tickers and parcel IDs before output (safe for cloud AI).
        #[arg(long)]
        redact: bool,
        /// Output machine-readable JSON instead of Markdown.
        #[arg(long)]
        json: bool,
    },
    /// Export open parcels to Beancount, hledger, or JSON.
    Export {
        #[command(flatten)]
        source: CommonSourceArgs,
        /// Export target format.
        #[arg(long, value_enum)]
        to: ExportTarget,
    },
    /// Verify replay soundness and emit source BLAKE3 digests and counts as JSON.
    Verify {
        #[command(flatten)]
        source: CommonSourceArgs,
    },
    /// Run the JSON-RPC 2.0 line-delimited stdio MCP server.
    Mcp,
}

#[derive(Debug, Clone)]
pub(crate) struct ReplayParams {
    pub events_path: PathBuf,
    pub fx_path: Option<PathBuf>,
    pub amma_path: Option<PathBuf>,
    pub format: InputFormat,
    pub config_md: Option<PathBuf>,
    pub method: ParcelMethod,
    pub carry_forward_loss: Decimal,
}

#[derive(Debug)]
pub(crate) struct ReplayedLedger {
    pub state: PortfolioState,
    pub config: EngineConfig,
    pub event_count: usize,
    pub blake3: String,
    pub source_digests: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct TaxReportJson {
    pub base_currency: String,
    pub financial_year: Option<String>,
    pub fy_summaries: BTreeMap<String, FinancialYearSummary>,
    pub realised_events: Vec<RealisedGainEvent>,
}

#[derive(Debug, Serialize)]
pub(crate) struct VerifyReportJson {
    pub status: &'static str,
    pub blake3: String,
    pub source_digests: BTreeMap<String, String>,
    pub event_count: usize,
    pub open_parcel_count: usize,
    pub closed_parcel_count: usize,
    pub realised_event_count: usize,
    pub fy_count: usize,
    pub base_currency: String,
}

fn read_utf8_and_digest(
    path: &Path,
    digests: &mut BTreeMap<String, String>,
) -> Result<String, CliError> {
    let display = path.display().to_string();
    let bytes = fs::read(path).map_err(|source| CliError::ReadFile {
        path: display.clone(),
        source,
    })?;
    digests.insert(display.clone(), blake3_hex(&bytes));
    String::from_utf8(bytes).map_err(|source| CliError::InvalidUtf8 {
        path: display,
        source,
    })
}

fn detect_format(path: &Path, content: &str) -> InputFormat {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("jsonl" | "ndjson") => InputFormat::Jsonl,
        Some("md" | "markdown") => InputFormat::PortfolioMd,
        Some("csv") => {
            let first_line = content
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .to_ascii_lowercase();
            let looks_like_stake = (first_line.contains("effective price")
                || first_line.contains("settlement date")
                || first_line.contains("side"))
                && !first_line.contains("unit_price");
            if looks_like_stake {
                InputFormat::Stake
            } else {
                InputFormat::Csv
            }
        }
        _ => InputFormat::Jsonl,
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

fn combined_digest(digests: &BTreeMap<String, String>) -> String {
    if digests.len() == 1
        && let Some(only) = digests.values().next()
    {
        return only.clone();
    }
    let mut manifest = String::new();
    for (path, hex) in digests {
        manifest.push_str(path);
        manifest.push('=');
        manifest.push_str(hex);
        manifest.push('\n');
    }
    blake3_hex(manifest.as_bytes())
}

pub(crate) fn load_and_replay(params: &ReplayParams) -> Result<ReplayedLedger, CliError> {
    let mut digests = BTreeMap::new();
    let events_text = read_utf8_and_digest(&params.events_path, &mut digests)?;

    let effective_format = match params.format {
        InputFormat::Auto => detect_format(&params.events_path, &events_text),
        other => other,
    };

    let (mut events, mut fx, explicit_fx_base) = match effective_format {
        InputFormat::Jsonl => (
            load_events_jsonl(&events_text)?,
            FxTable::aud_default(),
            false,
        ),
        InputFormat::Csv => (
            load_events_csv(&events_text)?,
            FxTable::aud_default(),
            false,
        ),
        InputFormat::Stake => (load_stake_csv(&events_text)?, FxTable::aud_default(), false),
        InputFormat::PortfolioMd => {
            let config_path = params.config_md.as_ref().ok_or_else(|| {
                CliError::InvalidInput(
                    "--config-md is required when format is portfolio-md".to_string(),
                )
            })?;
            let config_text = read_utf8_and_digest(config_path, &mut digests)?;
            let (ev, md_fx) = load_portfolio_markdown(&events_text, &config_text)?;
            (ev, md_fx, true)
        }
        InputFormat::Auto => (
            load_events_jsonl(&events_text)?,
            FxTable::aud_default(),
            false,
        ),
    };

    if let Some(amma_path) = &params.amma_path {
        let amma_text = read_utf8_and_digest(amma_path, &mut digests)?;
        let amma_events = load_amma_csv(&amma_text)?;
        events.extend(amma_events);
    }

    let has_explicit_base = if let Some(fx_path) = &params.fx_path {
        let fx_text = read_utf8_and_digest(fx_path, &mut digests)?;
        let loaded_fx = load_fx_json(&fx_text)?;
        fx.base_currency = loaded_fx.base_currency;
        for ((date, ccy), rate) in loaded_fx.rates {
            fx.insert(date, ccy, rate);
        }
        true
    } else {
        explicit_fx_base
    };

    if !has_explicit_base && let Some(single_ccy) = infer_single_currency(&events) {
        fx.base_currency = single_ccy;
    }

    let jurisdiction = if fx.base_currency.eq_ignore_ascii_case("AUD") {
        Jurisdiction::AuAto
    } else {
        Jurisdiction::GlobalRoc
    };

    let config = EngineConfig {
        jurisdiction,
        default_method: params.method,
        base_currency: fx.base_currency.clone(),
        carry_forward_loss_base: params.carry_forward_loss,
        ..EngineConfig::default()
    };

    let state = lotkit_core::replay(&events, &fx, &config)?;
    let blake3 = combined_digest(&digests);

    Ok(ReplayedLedger {
        state,
        config,
        event_count: events.len(),
        blake3,
        source_digests: digests,
    })
}

pub(crate) fn build_tax_report_json(state: &PortfolioState, fy: Option<&str>) -> TaxReportJson {
    let fy_summaries = match fy {
        Some(target) => state
            .fy_summaries
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(target))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        None => state.fy_summaries.clone(),
    };
    let realised_events = match fy {
        Some(target) => state
            .realised_events
            .iter()
            .filter(|ev| ev.financial_year.eq_ignore_ascii_case(target))
            .cloned()
            .collect(),
        None => state.realised_events.clone(),
    };
    TaxReportJson {
        base_currency: state.base_currency.clone(),
        financial_year: fy.map(ToString::to_string),
        fy_summaries,
        realised_events,
    }
}

pub(crate) fn build_verify_report(replayed: &ReplayedLedger) -> VerifyReportJson {
    VerifyReportJson {
        status: "ok",
        blake3: replayed.blake3.clone(),
        source_digests: replayed.source_digests.clone(),
        event_count: replayed.event_count,
        open_parcel_count: replayed.state.open_parcels.len(),
        closed_parcel_count: replayed.state.closed_parcels.len(),
        realised_event_count: replayed.state.realised_events.len(),
        fy_count: replayed.state.fy_summaries.len(),
        base_currency: replayed.state.base_currency.clone(),
    }
}

pub(crate) fn execute_what_if(
    params: &ReplayParams,
    req: &WhatIfSellRequest,
) -> Result<WhatIfSellComparison, CliError> {
    match (req.target_units, req.target_net_proceeds_base) {
        (None, None) => {
            return Err(CliError::InvalidInput(
                "specify either --units or --raise for what-if simulation".to_string(),
            ));
        }
        (Some(_), Some(_)) => {
            return Err(CliError::InvalidInput(
                "specify only one of --units or --raise, not both".to_string(),
            ));
        }
        _ => {}
    }
    let replayed = load_and_replay(params)?;
    let comparison = lotkit_core::simulate_what_if_sell(&replayed.state, req, &replayed.config)?;
    Ok(comparison)
}

fn params_from_common(source: &CommonSourceArgs, carry_forward_loss: Decimal) -> ReplayParams {
    ReplayParams {
        events_path: source.events.clone(),
        fx_path: source.fx.clone(),
        amma_path: source.amma.clone(),
        format: source.format,
        config_md: source.config_md.clone(),
        method: source.method.into(),
        carry_forward_loss,
    }
}

fn run_cli(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Commands::Status {
            source,
            redact,
            json,
        } => {
            let params = params_from_common(&source, Decimal::ZERO);
            let replayed = load_and_replay(&params)?;
            let state = if redact {
                let mut r = redact::Redactor::new();
                r.redact_state(&replayed.state)
            } else {
                replayed.state
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&state)?);
            } else {
                print!("{}", render_status_markdown(&state));
            }
        }
        Commands::TaxReport {
            source,
            fy,
            carry_forward_loss,
            redact,
            json,
        } => {
            let params = params_from_common(&source, carry_forward_loss);
            let replayed = load_and_replay(&params)?;
            let state = if redact {
                let mut r = redact::Redactor::new();
                r.redact_state(&replayed.state)
            } else {
                replayed.state
            };
            if json {
                let report = build_tax_report_json(&state, fy.as_deref());
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", render_tax_report_markdown(&state, fy.as_deref()));
            }
        }
        Commands::WhatIf {
            events,
            symbol,
            date,
            price,
            units,
            raise,
            fee,
            marginal_rate,
            fx,
            amma,
            format,
            config_md,
            redact,
            json,
        } => {
            let params = ReplayParams {
                events_path: events,
                fx_path: fx,
                amma_path: amma,
                format,
                config_md,
                method: ParcelMethod::Fifo,
                carry_forward_loss: Decimal::ZERO,
            };
            let req = WhatIfSellRequest {
                symbol,
                sell_date: date,
                unit_price_base: price,
                fee_base: fee,
                target_units: units,
                target_net_proceeds_base: raise,
                marginal_tax_rate: marginal_rate,
            };
            let cmp = execute_what_if(&params, &req)?;
            let cmp = if redact {
                let mut r = redact::Redactor::new();
                r.redact_what_if(&cmp)
            } else {
                cmp
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&cmp)?);
            } else {
                print!("{}", render_what_if_markdown(&cmp));
            }
        }
        Commands::Export { source, to } => {
            let params = params_from_common(&source, Decimal::ZERO);
            let replayed = load_and_replay(&params)?;
            match to {
                ExportTarget::Beancount => print!("{}", export_beancount(&replayed.state)),
                ExportTarget::Hledger => print!("{}", export_hledger(&replayed.state)),
                ExportTarget::Json => {
                    println!("{}", serde_json::to_string_pretty(&replayed.state)?);
                }
            }
        }
        Commands::Verify { source } => {
            let params = params_from_common(&source, Decimal::ZERO);
            let replayed = load_and_replay(&params)?;
            let report = build_verify_report(&replayed);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Commands::Mcp => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            mcp::run_stdio_server(stdin.lock(), stdout.lock())?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run_cli(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    fn workspace_example(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("examples")
            .join(rel)
    }

    #[test]
    fn verify_all_three_golden_examples() {
        let au = load_and_replay(&ReplayParams {
            events_path: workspace_example("au_etf_amit_5yr.jsonl"),
            fx_path: None,
            amma_path: None,
            format: InputFormat::Auto,
            config_md: None,
            method: ParcelMethod::Fifo,
            carry_forward_loss: Decimal::ZERO,
        })
        .expect("au_etf_amit_5yr should replay");
        let au_report = build_verify_report(&au);
        assert_eq!(au_report.status, "ok");
        assert_eq!(au_report.blake3.len(), 64);
        assert_eq!(au_report.fy_count, 3);
        let fy24 = au.state.fy_summaries.get("FY2023-24").expect("FY2023-24");
        assert!(fy24.e10_amit_gains_base > Decimal::ZERO);

        let stake = load_and_replay(&ReplayParams {
            events_path: workspace_example("stake_usd_min_cgt.jsonl"),
            fx_path: Some(workspace_example("fx_aud.json")),
            amma_path: None,
            format: InputFormat::Auto,
            config_md: None,
            method: ParcelMethod::Fifo,
            carry_forward_loss: Decimal::ZERO,
        })
        .expect("stake_usd_min_cgt should replay");
        assert_eq!(stake.state.base_currency, "AUD");
        assert_eq!(stake.state.open_parcels.len(), 8);

        let ca = load_and_replay(&ReplayParams {
            events_path: workspace_example("ca_roc_and_merger.jsonl"),
            fx_path: None,
            amma_path: None,
            format: InputFormat::Auto,
            config_md: None,
            method: ParcelMethod::Fifo,
            carry_forward_loss: Decimal::ZERO,
        })
        .expect("ca_roc_and_merger should replay");
        assert_eq!(ca.state.base_currency, "CAD");
        assert!(ca.state.open_parcels.iter().any(|p| p.symbol == "CVE.TO"));
        assert!(ca.state.open_parcels.iter().any(|p| p.symbol == "SOBO.TO"));
        assert!(
            ca.state
                .open_parcels
                .iter()
                .any(|p| p.symbol == "SHOP.TO" && p.remaining_units == Decimal::from(80))
        );
    }

    #[test]
    fn amma_csv_merges_into_event_replay() {
        let dir = std::env::temp_dir().join(format!("lotkit_cli_amma_test_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let events_file = dir.join("events.jsonl");
        let amma_file = dir.join("amma.csv");

        fs::write(
            &events_file,
            r#"{"type":"buy","id":"b1","date":"2023-07-10","symbol":"VAS","platform":"pearler","units":"10","unit_price":{"amount":"90.00","currency":"AUD"},"fee":{"amount":"0","currency":"AUD"}}"#,
        )
        .expect("write events");
        fs::write(
            &amma_file,
            "date,symbol,per_unit_delta_aud,tax_year,notes\n2024-06-30,VAS,-2.50,FY2023-24,Annual AMMA\n",
        )
        .expect("write amma");

        let replayed = load_and_replay(&ReplayParams {
            events_path: events_file,
            fx_path: None,
            amma_path: Some(amma_file),
            format: InputFormat::Auto,
            config_md: None,
            method: ParcelMethod::Fifo,
            carry_forward_loss: Decimal::ZERO,
        })
        .expect("replay with amma");

        assert_eq!(replayed.event_count, 2);
        assert_eq!(replayed.source_digests.len(), 2);
        assert_eq!(
            replayed.state.open_parcels[0].cost_base_base,
            Decimal::from_str("875.00").expect("dec")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_if_validates_units_vs_raise() {
        let params = ReplayParams {
            events_path: workspace_example("stake_usd_min_cgt.jsonl"),
            fx_path: Some(workspace_example("fx_aud.json")),
            amma_path: None,
            format: InputFormat::Auto,
            config_md: None,
            method: ParcelMethod::Fifo,
            carry_forward_loss: Decimal::ZERO,
        };
        let date = NaiveDate::from_ymd_opt(2026, 4, 15).expect("date");
        let neither = WhatIfSellRequest {
            symbol: "NVDA".to_string(),
            sell_date: date,
            unit_price_base: Decimal::from(260),
            fee_base: Decimal::ZERO,
            target_units: None,
            target_net_proceeds_base: None,
            marginal_tax_rate: Decimal::new(37, 2),
        };
        assert!(execute_what_if(&params, &neither).is_err());

        let both = WhatIfSellRequest {
            target_units: Some(Decimal::from(10)),
            target_net_proceeds_base: Some(Decimal::from(1000)),
            ..neither
        };
        assert!(execute_what_if(&params, &both).is_err());
    }
}
