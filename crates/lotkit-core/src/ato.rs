use crate::types::{
    EngineConfig, FinancialYearSummary, Jurisdiction, RealisedGainEvent, RealisedGainKind,
};
use chrono::{Datelike, NaiveDate};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

/// Maps a date to its Australian financial year label (`Jul 1..Jun 30`, e.g. `FY2025-26`).
pub fn au_financial_year(date: NaiveDate) -> String {
    let start_year = if date.month() >= 7 {
        date.year()
    } else {
        date.year() - 1
    };
    let end_suffix = (start_year + 1).rem_euclid(100);
    format!("FY{start_year}-{end_suffix:02}")
}

/// ATO ITAA 1997 s 115-25 / TD 2002/10: asset must be held strictly > 12 calendar months
/// excluding both acquisition and disposal dates (Feb 29 anniversary maps to Feb 28).
pub fn is_au_cgt_discount_eligible(acquired_date: NaiveDate, disposal_date: NaiveDate) -> bool {
    let Some(next_year) = acquired_date.year().checked_add(1) else {
        return false;
    };
    let anniversary =
        NaiveDate::from_ymd_opt(next_year, acquired_date.month(), acquired_date.day()).or_else(
            || {
                if acquired_date.month() == 2 && acquired_date.day() == 29 {
                    NaiveDate::from_ymd_opt(next_year, 2, 28)
                } else {
                    None
                }
            },
        );
    match anniversary {
        Some(anniv) => disposal_date > anniv,
        None => false,
    }
}

pub(crate) fn effective_discount_rate(config: &EngineConfig) -> Decimal {
    match config.jurisdiction {
        Jurisdiction::AuAto => config.discount_rate.clamp(Decimal::ZERO, Decimal::ONE),
        Jurisdiction::GlobalRoc => Decimal::ZERO,
    }
}

pub(crate) fn compute_ato_net_taxable_gain(
    disc_gains: Decimal,
    non_disc_gains: Decimal,
    losses: Decimal,
    discount_rate: Decimal,
) -> Decimal {
    let offset_non_disc = losses.min(non_disc_gains);
    let rem_non_disc = non_disc_gains - offset_non_disc;
    let rem_losses = losses - offset_non_disc;

    let offset_disc = rem_losses.min(disc_gains);
    let rem_disc = disc_gains - offset_disc;
    let unused_losses = rem_losses - offset_disc;

    if unused_losses > Decimal::ZERO {
        return -unused_losses;
    }

    let discount_amount = rem_disc * discount_rate;
    rem_non_disc + (rem_disc - discount_amount)
}

/// Aggregates realised CGT events by financial year using ATO ITAA 1997 s 102-5 ordering:
/// current-year losses then prior-year carry-forward losses offset non-discountable gains first,
/// then discountable gains, before applying `config.discount_rate` to remaining discountable gains.
pub fn summarize_financial_years(
    events: &[RealisedGainEvent],
    config: &EngineConfig,
) -> BTreeMap<String, FinancialYearSummary> {
    let mut grouped: BTreeMap<String, Vec<&RealisedGainEvent>> = BTreeMap::new();
    for event in events {
        grouped
            .entry(event.financial_year.clone())
            .or_default()
            .push(event);
    }

    let discount_rate = effective_discount_rate(config);
    let mut carry_forward_in = config.carry_forward_loss_base.max(Decimal::ZERO);
    let mut summaries = BTreeMap::new();

    for (fy, fy_events) in grouped {
        let mut gross_discountable = Decimal::ZERO;
        let mut gross_non_discountable = Decimal::ZERO;
        let mut gross_losses = Decimal::ZERO;
        let mut e10_amit_gains = Decimal::ZERO;

        for event in &fy_events {
            if event.kind == RealisedGainKind::AmitZeroFloorE10
                && event.capital_gain_base > Decimal::ZERO
            {
                e10_amit_gains += event.capital_gain_base;
            }
            if event.capital_gain_base > Decimal::ZERO {
                if event.discount_eligible {
                    gross_discountable += event.capital_gain_base;
                } else {
                    gross_non_discountable += event.capital_gain_base;
                }
            } else if event.capital_gain_base < Decimal::ZERO {
                gross_losses += -event.capital_gain_base;
            }
        }

        let cy_on_non_disc = gross_losses.min(gross_non_discountable);
        let rem_non_disc_after_cy = gross_non_discountable - cy_on_non_disc;
        let cy_rem = gross_losses - cy_on_non_disc;

        let cy_on_disc = cy_rem.min(gross_discountable);
        let rem_disc_after_cy = gross_discountable - cy_on_disc;
        let cy_unused = cy_rem - cy_on_disc;

        let py_on_non_disc = carry_forward_in.min(rem_non_disc_after_cy);
        let rem_non_disc = rem_non_disc_after_cy - py_on_non_disc;
        let py_rem = carry_forward_in - py_on_non_disc;

        let py_on_disc = py_rem.min(rem_disc_after_cy);
        let rem_disc = rem_disc_after_cy - py_on_disc;
        let py_unused = py_rem - py_on_disc;

        let prior_year_losses_applied = py_on_non_disc + py_on_disc;
        let losses_offset_non_disc = cy_on_non_disc + py_on_non_disc;
        let losses_offset_disc = cy_on_disc + py_on_disc;
        let carry_forward_out = cy_unused + py_unused;

        let cgt_discount_amount = rem_disc * discount_rate;
        let net_capital_gain = rem_non_disc + (rem_disc - cgt_discount_amount);

        carry_forward_in = carry_forward_out;

        summaries.insert(
            fy.clone(),
            FinancialYearSummary {
                financial_year: fy,
                gross_discountable_gains_base: gross_discountable,
                gross_non_discountable_gains_base: gross_non_discountable,
                gross_capital_losses_base: gross_losses,
                prior_year_losses_applied_base: prior_year_losses_applied,
                losses_offset_against_non_discountable_base: losses_offset_non_disc,
                losses_offset_against_discountable_base: losses_offset_disc,
                cgt_discount_amount_base: cgt_discount_amount,
                net_capital_gain_base: net_capital_gain,
                carry_forward_loss_out_base: carry_forward_out,
                e10_amit_gains_base: e10_amit_gains,
                event_count: fy_events.len(),
            },
        );
    }

    summaries
}
