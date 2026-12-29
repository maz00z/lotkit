use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Jurisdiction {
    #[default]
    AuAto,
    GlobalRoc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ParcelMethod {
    #[default]
    Fifo,
    Lifo,
    Hifo,
    MinCgt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Open,
    Buy,
    Drp,
    Sell,
    Split,
    AmitCostBaseAdj,
    ReturnOfCapital,
    MergerDelist,
    Demerger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    pub amount: Decimal,
    pub currency: String,
}

impl Money {
    pub fn aud(amount: Decimal) -> Self {
        Self {
            amount,
            currency: "AUD".to_string(),
        }
    }

    pub fn new(amount: Decimal, currency: impl Into<String>) -> Self {
        Self {
            amount,
            currency: currency.into().to_uppercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecificParcelAllocation {
    pub parcel_id: String,
    pub units: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemergerChild {
    pub symbol: String,
    pub units_per_parent: Decimal,
    pub cost_base_weight: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InvestmentEvent {
    Open {
        id: String,
        date: NaiveDate,
        symbol: String,
        platform: String,
        units: Decimal,
        unit_price: Money,
        fee: Money,
        #[serde(default)]
        notes: String,
    },
    Buy {
        id: String,
        date: NaiveDate,
        symbol: String,
        platform: String,
        units: Decimal,
        unit_price: Money,
        fee: Money,
        #[serde(default)]
        notes: String,
    },
    Drp {
        id: String,
        date: NaiveDate,
        symbol: String,
        platform: String,
        units: Decimal,
        unit_price: Money,
        #[serde(default)]
        residual_cash_base: Decimal,
        #[serde(default)]
        notes: String,
    },
    Sell {
        id: String,
        date: NaiveDate,
        symbol: String,
        platform: String,
        units: Decimal,
        unit_price: Money,
        fee: Money,
        #[serde(default)]
        method: Option<ParcelMethod>,
        #[serde(default)]
        specific_lots: Vec<SpecificParcelAllocation>,
        #[serde(default)]
        notes: String,
    },
    Split {
        id: String,
        date: NaiveDate,
        symbol: String,
        numerator: Decimal,
        denominator: Decimal,
        #[serde(default)]
        notes: String,
    },
    AmitCostBaseAdj {
        id: String,
        date: NaiveDate,
        symbol: String,
        /// Signed adjustment in base currency per held unit (negative = cost-base decrease, positive = increase).
        per_unit_delta_base: Decimal,
        #[serde(default)]
        tax_year: Option<String>,
        #[serde(default)]
        notes: String,
    },
    ReturnOfCapital {
        id: String,
        date: NaiveDate,
        symbol: String,
        /// Positive per-unit capital return in base currency reducing cost base (excess over zero triggers CGT gain).
        per_unit_return_base: Decimal,
        #[serde(default)]
        notes: String,
    },
    MergerDelist {
        id: String,
        date: NaiveDate,
        old_symbol: String,
        new_symbol: String,
        ratio_new_per_old: Decimal,
        /// True when scrip-for-scrip tax rollover preserves original acquisition dates and cost base.
        tax_rollover: bool,
        #[serde(default)]
        cash_boot_per_old_base: Decimal,
        #[serde(default)]
        notes: String,
    },
    Demerger {
        id: String,
        date: NaiveDate,
        parent_symbol: String,
        parent_cost_base_weight: Decimal,
        children: Vec<DemergerChild>,
        #[serde(default)]
        notes: String,
    },
}

impl InvestmentEvent {
    pub fn date(&self) -> NaiveDate {
        match self {
            Self::Open { date, .. }
            | Self::Buy { date, .. }
            | Self::Drp { date, .. }
            | Self::Sell { date, .. }
            | Self::Split { date, .. }
            | Self::AmitCostBaseAdj { date, .. }
            | Self::ReturnOfCapital { date, .. }
            | Self::MergerDelist { date, .. }
            | Self::Demerger { date, .. } => *date,
        }
    }

    pub fn id(&self) -> &str {
        match self {
            Self::Open { id, .. }
            | Self::Buy { id, .. }
            | Self::Drp { id, .. }
            | Self::Sell { id, .. }
            | Self::Split { id, .. }
            | Self::AmitCostBaseAdj { id, .. }
            | Self::ReturnOfCapital { id, .. }
            | Self::MergerDelist { id, .. }
            | Self::Demerger { id, .. } => id,
        }
    }

    pub fn sort_rank(&self) -> u8 {
        match self {
            Self::Open { .. } => 0,
            Self::Buy { .. } => 1,
            Self::Drp { .. } => 2,
            Self::Split { .. } => 3,
            Self::Demerger { .. } => 4,
            Self::MergerDelist { .. } => 5,
            Self::AmitCostBaseAdj { .. } => 6,
            Self::ReturnOfCapital { .. } => 7,
            Self::Sell { .. } => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FxTable {
    pub base_currency: String,
    /// Map of (date, quote_currency) -> quote_units_per_1_base (e.g. AUD/USD = 0.6580 means 1 AUD = 0.6580 USD, so AUD = USD / 0.6580).
    pub rates: BTreeMap<(NaiveDate, String), Decimal>,
}

impl FxTable {
    pub fn aud_default() -> Self {
        Self {
            base_currency: "AUD".to_string(),
            rates: BTreeMap::new(),
        }
    }

    pub fn insert(
        &mut self,
        date: NaiveDate,
        currency: impl Into<String>,
        quote_per_base: Decimal,
    ) {
        self.rates
            .insert((date, currency.into().to_uppercase()), quote_per_base);
    }

    pub fn to_base(
        &self,
        money: &Money,
        date: NaiveDate,
    ) -> Result<Decimal, crate::error::LotkitError> {
        if money.currency.eq_ignore_ascii_case(&self.base_currency) {
            return Ok(money.amount);
        }
        let key = (date, money.currency.to_uppercase());
        let rate = self.rates.get(&key).copied().ok_or_else(|| {
            crate::error::LotkitError::MissingFxRate {
                currency: money.currency.clone(),
                base_currency: self.base_currency.clone(),
                date,
            }
        })?;
        if rate <= Decimal::ZERO {
            return Err(crate::error::LotkitError::MissingFxRate {
                currency: money.currency.clone(),
                base_currency: self.base_currency.clone(),
                date,
            });
        }
        Ok(money.amount / rate)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parcel {
    pub parcel_id: String,
    pub symbol: String,
    pub platform: String,
    pub acquired_date: NaiveDate,
    pub original_units: Decimal,
    pub remaining_units: Decimal,
    pub cost_base_base: Decimal,
    pub cumulative_amit_adj_base: Decimal,
    pub cumulative_roc_base: Decimal,
    pub source_event_id: String,
}

impl Parcel {
    pub fn unit_cost_base(&self) -> Decimal {
        if self.remaining_units.is_zero() {
            Decimal::ZERO
        } else {
            self.cost_base_base / self.remaining_units
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RealisedGainKind {
    Disposal,
    AmitZeroFloorE10,
    ReturnOfCapitalExcess,
    MergerCashBoot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealisedGainEvent {
    pub event_id: String,
    pub parcel_id: String,
    pub symbol: String,
    pub kind: RealisedGainKind,
    pub acquired_date: NaiveDate,
    pub disposal_date: NaiveDate,
    pub financial_year: String,
    pub units: Decimal,
    pub proceeds_base: Decimal,
    pub cost_base_base: Decimal,
    pub capital_gain_base: Decimal,
    pub discount_eligible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineConfig {
    pub jurisdiction: Jurisdiction,
    pub default_method: ParcelMethod,
    pub base_currency: String,
    pub discount_rate: Decimal,
    pub carry_forward_loss_base: Decimal,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            jurisdiction: Jurisdiction::AuAto,
            default_method: ParcelMethod::Fifo,
            base_currency: "AUD".to_string(),
            discount_rate: Decimal::new(50, 2),
            carry_forward_loss_base: Decimal::ZERO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FinancialYearSummary {
    pub financial_year: String,
    pub gross_discountable_gains_base: Decimal,
    pub gross_non_discountable_gains_base: Decimal,
    pub gross_capital_losses_base: Decimal,
    pub prior_year_losses_applied_base: Decimal,
    pub losses_offset_against_non_discountable_base: Decimal,
    pub losses_offset_against_discountable_base: Decimal,
    pub cgt_discount_amount_base: Decimal,
    pub net_capital_gain_base: Decimal,
    pub carry_forward_loss_out_base: Decimal,
    pub e10_amit_gains_base: Decimal,
    pub event_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortfolioState {
    pub base_currency: String,
    pub open_parcels: Vec<Parcel>,
    pub closed_parcels: Vec<Parcel>,
    pub realised_events: Vec<RealisedGainEvent>,
    pub fy_summaries: BTreeMap<String, FinancialYearSummary>,
    pub drp_residual_cash_base: BTreeMap<String, Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatIfSellRequest {
    pub symbol: String,
    pub sell_date: NaiveDate,
    pub unit_price_base: Decimal,
    pub fee_base: Decimal,
    pub target_units: Option<Decimal>,
    pub target_net_proceeds_base: Option<Decimal>,
    pub marginal_tax_rate: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParcelPick {
    pub parcel_id: String,
    pub acquired_date: NaiveDate,
    pub units_to_sell: Decimal,
    pub allocated_cost_base: Decimal,
    pub allocated_proceeds_base: Decimal,
    pub gross_gain_base: Decimal,
    pub discount_eligible: bool,
    pub taxable_gain_base: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodSimulation {
    pub method: ParcelMethod,
    pub units_sold: Decimal,
    pub gross_proceeds_base: Decimal,
    pub net_proceeds_base: Decimal,
    pub total_cost_base: Decimal,
    pub gross_gain_base: Decimal,
    pub net_taxable_gain_base: Decimal,
    pub estimated_tax_base: Decimal,
    pub after_tax_proceeds_base: Decimal,
    pub picks: Vec<ParcelPick>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatIfSellComparison {
    pub symbol: String,
    pub sell_date: NaiveDate,
    pub unit_price_base: Decimal,
    pub comparisons: Vec<MethodSimulation>,
    pub best_method: ParcelMethod,
    pub tax_saved_vs_fifo_base: Decimal,
}
