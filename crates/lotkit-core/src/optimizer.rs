use crate::ato::{compute_ato_net_taxable_gain, effective_discount_rate};
use crate::engine::{
    allocate_fees, is_parcel_discount_eligible, select_parcel_allocations, validate_config,
};
use crate::error::LotkitError;
use crate::types::{
    EngineConfig, MethodSimulation, Parcel, ParcelMethod, ParcelPick, PortfolioState,
    WhatIfSellComparison, WhatIfSellRequest,
};
use rust_decimal::Decimal;

fn simulate_single_method(
    candidates: &[&Parcel],
    units_to_sell: Decimal,
    req: &WhatIfSellRequest,
    method: ParcelMethod,
    config: &EngineConfig,
) -> MethodSimulation {
    let allocations = select_parcel_allocations(
        candidates,
        units_to_sell,
        req.sell_date,
        req.unit_price_base,
        req.fee_base,
        method,
        config,
    );

    let discount_rate = effective_discount_rate(config);
    let fee_items: Vec<(&str, Decimal)> = allocations
        .iter()
        .map(|&(idx, alloc_units)| (candidates[idx].parcel_id.as_str(), alloc_units))
        .collect();
    let fees = allocate_fees(&fee_items, units_to_sell, req.fee_base);

    let mut picks = Vec::with_capacity(allocations.len());
    let mut total_cost_base = Decimal::ZERO;
    let mut disc_gains = Decimal::ZERO;
    let mut non_disc_gains = Decimal::ZERO;
    let mut losses = Decimal::ZERO;

    for (pos, (idx, alloc_units)) in allocations.into_iter().enumerate() {
        let parcel = candidates[idx];
        let allocated_cost_base = if alloc_units == parcel.remaining_units {
            parcel.cost_base_base
        } else {
            ((parcel.cost_base_base * alloc_units) / parcel.remaining_units).round_dp(12)
        };
        let allocated_fee = fees[pos];
        let allocated_proceeds_base = (alloc_units * req.unit_price_base) - allocated_fee;
        let gross_gain_base = allocated_proceeds_base - allocated_cost_base;
        let discount_eligible =
            is_parcel_discount_eligible(parcel.acquired_date, req.sell_date, config);

        let taxable_gain_base = if gross_gain_base > Decimal::ZERO && discount_eligible {
            gross_gain_base * (Decimal::ONE - discount_rate)
        } else {
            gross_gain_base
        };

        if gross_gain_base > Decimal::ZERO {
            if discount_eligible {
                disc_gains += gross_gain_base;
            } else {
                non_disc_gains += gross_gain_base;
            }
        } else if gross_gain_base < Decimal::ZERO {
            losses += -gross_gain_base;
        }

        total_cost_base += allocated_cost_base;
        picks.push(ParcelPick {
            parcel_id: parcel.parcel_id.clone(),
            acquired_date: parcel.acquired_date,
            units_to_sell: alloc_units,
            allocated_cost_base,
            allocated_proceeds_base,
            gross_gain_base,
            discount_eligible,
            taxable_gain_base,
        });
    }

    let gross_proceeds_base = units_to_sell * req.unit_price_base;
    let net_proceeds_base = gross_proceeds_base - req.fee_base;
    let gross_gain_base = net_proceeds_base - total_cost_base;
    let net_taxable_gain_base =
        compute_ato_net_taxable_gain(disc_gains, non_disc_gains, losses, discount_rate);
    let estimated_tax_base = net_taxable_gain_base.max(Decimal::ZERO) * req.marginal_tax_rate;
    let after_tax_proceeds_base = net_proceeds_base - estimated_tax_base;

    MethodSimulation {
        method,
        units_sold: units_to_sell,
        gross_proceeds_base,
        net_proceeds_base,
        total_cost_base,
        gross_gain_base,
        net_taxable_gain_base,
        estimated_tax_base,
        after_tax_proceeds_base,
        picks,
    }
}

pub fn simulate_what_if_sell(
    state: &PortfolioState,
    req: &WhatIfSellRequest,
    config: &EngineConfig,
) -> Result<WhatIfSellComparison, LotkitError> {
    validate_config(config)?;

    if req.marginal_tax_rate < Decimal::ZERO || req.marginal_tax_rate > Decimal::ONE {
        return Err(LotkitError::InvalidConfig(format!(
            "marginal_tax_rate {} must be within [0, 1]",
            req.marginal_tax_rate
        )));
    }
    if req.unit_price_base <= Decimal::ZERO {
        return Err(LotkitError::MissingSimulationPrice {
            symbol: req.symbol.clone(),
        });
    }
    if req.fee_base < Decimal::ZERO {
        return Err(LotkitError::NegativeAmount {
            symbol: req.symbol.clone(),
            date: req.sell_date,
            field: "fee_base",
            amount: req.fee_base,
        });
    }

    let units_to_sell = match (req.target_units, req.target_net_proceeds_base) {
        (Some(units), None) => {
            if units <= Decimal::ZERO {
                return Err(LotkitError::NonPositiveQuantity {
                    symbol: req.symbol.clone(),
                    date: req.sell_date,
                    qty: units,
                });
            }
            units
        }
        (None, Some(target_net)) => {
            if target_net <= Decimal::ZERO {
                return Err(LotkitError::NonPositiveQuantity {
                    symbol: req.symbol.clone(),
                    date: req.sell_date,
                    qty: target_net,
                });
            }
            (target_net + req.fee_base) / req.unit_price_base
        }
        (Some(_), Some(_)) => {
            return Err(LotkitError::InvalidConfig(
                "specify only one of target_units or target_net_proceeds_base".to_string(),
            ));
        }
        (None, None) => {
            return Err(LotkitError::InvalidConfig(
                "either target_units or target_net_proceeds_base must be provided".to_string(),
            ));
        }
    };

    let all_symbol_parcels: Vec<&Parcel> = state
        .open_parcels
        .iter()
        .filter(|p| p.symbol == req.symbol && p.remaining_units > Decimal::ZERO)
        .collect();

    let candidates: Vec<&Parcel> = all_symbol_parcels
        .iter()
        .copied()
        .filter(|p| p.acquired_date <= req.sell_date)
        .collect();

    if candidates.is_empty()
        && let Some(earliest_future) = all_symbol_parcels.iter().min_by_key(|p| p.acquired_date)
    {
        return Err(LotkitError::DisposalBeforeAcquisition {
            parcel_id: earliest_future.parcel_id.clone(),
            acq_date: earliest_future.acquired_date,
            sell_date: req.sell_date,
        });
    }

    let total_available: Decimal = candidates.iter().map(|p| p.remaining_units).sum();
    if total_available < units_to_sell {
        return Err(LotkitError::InsufficientUnits {
            symbol: req.symbol.clone(),
            date: req.sell_date,
            requested: units_to_sell,
            available: total_available,
        });
    }

    let methods = [
        ParcelMethod::Fifo,
        ParcelMethod::Lifo,
        ParcelMethod::Hifo,
        ParcelMethod::MinCgt,
    ];
    let comparisons: Vec<MethodSimulation> = methods
        .into_iter()
        .map(|m| simulate_single_method(&candidates, units_to_sell, req, m, config))
        .collect();

    let fifo_tax = comparisons
        .first()
        .map(|c| c.estimated_tax_base)
        .unwrap_or(Decimal::ZERO);

    let (best_method, best_tax) = comparisons
        .iter()
        .min_by_key(|c| (c.estimated_tax_base, c.net_taxable_gain_base))
        .map(|c| (c.method, c.estimated_tax_base))
        .unwrap_or((ParcelMethod::Fifo, fifo_tax));

    Ok(WhatIfSellComparison {
        symbol: req.symbol.clone(),
        sell_date: req.sell_date,
        unit_price_base: req.unit_price_base,
        comparisons,
        best_method,
        tax_saved_vs_fifo_base: fifo_tax - best_tax,
    })
}
