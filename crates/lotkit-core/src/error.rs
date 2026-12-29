use chrono::NaiveDate;
use rust_decimal::Decimal;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum LotkitError {
    #[error("invalid positive quantity {qty} for symbol {symbol} on {date}")]
    NonPositiveQuantity {
        symbol: String,
        date: NaiveDate,
        qty: Decimal,
    },
    #[error("negative monetary amount {amount} in {field} for {symbol} on {date}")]
    NegativeAmount {
        symbol: String,
        date: NaiveDate,
        field: &'static str,
        amount: Decimal,
    },
    #[error(
        "insufficient units for {symbol} on {date}: requested {requested}, available {available}"
    )]
    InsufficientUnits {
        symbol: String,
        date: NaiveDate,
        requested: Decimal,
        available: Decimal,
    },
    #[error("missing FX rate for currency {currency} -> {base_currency} on {date}")]
    MissingFxRate {
        currency: String,
        base_currency: String,
        date: NaiveDate,
    },
    #[error("invalid split ratio {numerator}:{denominator} for {symbol} on {date}")]
    InvalidSplitRatio {
        symbol: String,
        date: NaiveDate,
        numerator: Decimal,
        denominator: Decimal,
    },
    #[error(
        "invalid demerger allocation weights summing to {sum} (expected 1) for {symbol} on {date}"
    )]
    InvalidDemergerWeights {
        symbol: String,
        date: NaiveDate,
        sum: Decimal,
    },
    #[error("unknown parcel id {parcel_id} referenced in specific disposal on {date}")]
    UnknownParcel { parcel_id: String, date: NaiveDate },
    #[error(
        "disposal date {sell_date} precedes acquisition date {acq_date} for parcel {parcel_id}"
    )]
    DisposalBeforeAcquisition {
        parcel_id: String,
        acq_date: NaiveDate,
        sell_date: NaiveDate,
    },
    #[error("missing price for what-if sell simulation on symbol {symbol}")]
    MissingSimulationPrice { symbol: String },
    #[error("invalid rulepack configuration: {0}")]
    InvalidConfig(String),
}
