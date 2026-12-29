use crate::ato::{
    au_financial_year, compute_ato_net_taxable_gain, effective_discount_rate,
    is_au_cgt_discount_eligible, summarize_financial_years,
};
use crate::error::LotkitError;
use crate::types::{
    EngineConfig, FxTable, InvestmentEvent, Jurisdiction, Parcel, ParcelMethod, PortfolioState,
    RealisedGainEvent, RealisedGainKind, SpecificParcelAllocation,
};
use chrono::NaiveDate;
use rust_decimal::Decimal;
use std::cmp::Reverse;
use std::collections::BTreeMap;

pub(crate) fn validate_config(config: &EngineConfig) -> Result<(), LotkitError> {
    if config.discount_rate < Decimal::ZERO || config.discount_rate > Decimal::ONE {
        return Err(LotkitError::InvalidConfig(format!(
            "discount_rate {} must be within [0, 1]",
            config.discount_rate
        )));
    }
    if config.carry_forward_loss_base < Decimal::ZERO {
        return Err(LotkitError::InvalidConfig(format!(
            "carry_forward_loss_base {} must be non-negative",
            config.carry_forward_loss_base
        )));
    }
    Ok(())
}

pub(crate) fn is_parcel_discount_eligible(
    acquired_date: NaiveDate,
    disposal_date: NaiveDate,
    config: &EngineConfig,
) -> bool {
    matches!(config.jurisdiction, Jurisdiction::AuAto)
        && is_au_cgt_discount_eligible(acquired_date, disposal_date)
}

fn greedy_take(
    order: &[usize],
    parcels: &[&Parcel],
    total_units: Decimal,
) -> Vec<(usize, Decimal)> {
    let mut remaining = total_units;
    let mut picks = Vec::new();
    for &idx in order {
        if remaining <= Decimal::ZERO {
            break;
        }
        let avail = parcels[idx].remaining_units;
        if avail <= Decimal::ZERO {
            continue;
        }
        let take = remaining.min(avail);
        picks.push((idx, take));
        remaining -= take;
    }
    picks
}

pub(crate) fn allocate_fees(
    items: &[(&str, Decimal)],
    total_units: Decimal,
    fee_base: Decimal,
) -> Vec<Decimal> {
    if items.is_empty() {
        return Vec::new();
    }
    if fee_base.is_zero() || total_units.is_zero() {
        return vec![Decimal::ZERO; items.len()];
    }
    let mut fees: Vec<Decimal> = items
        .iter()
        .map(|(_, units)| ((fee_base * *units) / total_units).round_dp(12))
        .collect();
    let allocated_sum: Decimal = fees.iter().copied().sum();
    let remainder = fee_base - allocated_sum;
    if !remainder.is_zero()
        && let Some((rem_pos, _)) = items
            .iter()
            .enumerate()
            .max_by_key(|(_, (parcel_id, units))| (*units, *parcel_id))
    {
        fees[rem_pos] += remainder;
    }
    fees
}

fn evaluate_allocations(
    allocs: &[(usize, Decimal)],
    parcels: &[&Parcel],
    total_units: Decimal,
    sell_date: NaiveDate,
    unit_price_base: Decimal,
    fee_base: Decimal,
    config: &EngineConfig,
) -> Decimal {
    let fee_items: Vec<(&str, Decimal)> = allocs
        .iter()
        .map(|&(idx, units)| (parcels[idx].parcel_id.as_str(), units))
        .collect();
    let fees = allocate_fees(&fee_items, total_units, fee_base);

    let mut disc_gains = Decimal::ZERO;
    let mut non_disc_gains = Decimal::ZERO;
    let mut losses = Decimal::ZERO;

    for (pos, &(idx, units)) in allocs.iter().enumerate() {
        let parcel = parcels[idx];
        let allocated_cost = if units == parcel.remaining_units {
            parcel.cost_base_base
        } else {
            ((parcel.cost_base_base * units) / parcel.remaining_units).round_dp(12)
        };
        let allocated_fee = fees[pos];
        let proceeds = (units * unit_price_base) - allocated_fee;
        let gain = proceeds - allocated_cost;
        let disc = is_parcel_discount_eligible(parcel.acquired_date, sell_date, config);
        if gain > Decimal::ZERO {
            if disc {
                disc_gains += gain;
            } else {
                non_disc_gains += gain;
            }
        } else if gain < Decimal::ZERO {
            losses += -gain;
        }
    }

    let discount_rate = effective_discount_rate(config);
    compute_ato_net_taxable_gain(disc_gains, non_disc_gains, losses, discount_rate)
}

fn score_key(net_taxable_gain: Decimal) -> (Decimal, Decimal) {
    (net_taxable_gain.max(Decimal::ZERO), net_taxable_gain)
}

fn select_min_cgt(
    parcels: &[&Parcel],
    total_units: Decimal,
    sell_date: NaiveDate,
    unit_price_base: Decimal,
    fee_base: Decimal,
    config: &EngineConfig,
) -> Vec<(usize, Decimal)> {
    let discount_rate = effective_discount_rate(config);
    let alpha = Decimal::ONE - discount_rate;
    let net_unit_price = (total_units * unit_price_base - fee_base) / total_units;

    let metrics: Vec<(Decimal, bool, Decimal)> = parcels
        .iter()
        .map(|p| {
            let unit_gain = net_unit_price - p.unit_cost_base();
            let disc = is_parcel_discount_eligible(p.acquired_date, sell_date, config);
            let standalone = if unit_gain > Decimal::ZERO && disc {
                unit_gain * alpha
            } else {
                unit_gain
            };
            (unit_gain, disc, standalone)
        })
        .collect();

    let mut order_f1: Vec<usize> = (0..parcels.len()).collect();
    order_f1.sort_by_key(|&i| (metrics[i].2, parcels[i].acquired_date, i));
    let x1 = greedy_take(&order_f1, parcels, total_units);
    let s1 = evaluate_allocations(
        &x1,
        parcels,
        total_units,
        sell_date,
        unit_price_base,
        fee_base,
        config,
    );

    let mut order_f2: Vec<usize> = (0..parcels.len()).collect();
    order_f2.sort_by_key(|&i| (metrics[i].0, parcels[i].acquired_date, i));
    let x2 = greedy_take(&order_f2, parcels, total_units);
    let s2 = evaluate_allocations(
        &x2,
        parcels,
        total_units,
        sell_date,
        unit_price_base,
        fee_base,
        config,
    );

    let (mut best_allocs, mut best_score) = if score_key(s2) < score_key(s1) {
        (x2, s2)
    } else {
        (x1.clone(), s1)
    };

    if discount_rate > Decimal::ZERO && discount_rate < Decimal::ONE && best_score > Decimal::ZERO {
        let mut alloc_map = vec![Decimal::ZERO; parcels.len()];
        for &(idx, units) in &x1 {
            alloc_map[idx] = units;
        }

        let mut current_loss = Decimal::ZERO;
        let mut current_non_disc = Decimal::ZERO;
        for (idx, &units) in alloc_map.iter().enumerate() {
            if units <= Decimal::ZERO {
                continue;
            }
            let (unit_gain, disc, _) = metrics[idx];
            if unit_gain < Decimal::ZERO {
                current_loss += (-unit_gain) * units;
            } else if unit_gain > Decimal::ZERO && !disc {
                current_non_disc += unit_gain * units;
            }
        }

        if current_loss > current_non_disc {
            let mut non_disc_indices: Vec<usize> = (0..parcels.len())
                .filter(|&i| metrics[i].0 > Decimal::ZERO && !metrics[i].1)
                .collect();
            non_disc_indices.sort_by_key(|&i| (metrics[i].0, parcels[i].acquired_date, i));

            let mut disc_indices: Vec<usize> = (0..parcels.len())
                .filter(|&i| metrics[i].0 > Decimal::ZERO && metrics[i].1)
                .collect();
            disc_indices.sort_by_key(|&i| (Reverse(metrics[i].0), Reverse(i)));

            let mut ni = 0usize;
            let mut dj = 0usize;
            while current_non_disc < current_loss
                && ni < non_disc_indices.len()
                && dj < disc_indices.len()
            {
                let i = non_disc_indices[ni];
                let avail_i = parcels[i].remaining_units - alloc_map[i];
                if avail_i <= Decimal::ZERO {
                    ni += 1;
                    continue;
                }
                let j = disc_indices[dj];
                let used_j = alloc_map[j];
                if used_j <= Decimal::ZERO {
                    dj += 1;
                    continue;
                }
                let gain_i = metrics[i].0;
                let gain_j = metrics[j].0;
                if gain_i >= gain_j || gain_i <= Decimal::ZERO {
                    break;
                }
                let needed = ((current_loss - current_non_disc) / gain_i).round_dp(12);
                let delta = avail_i.min(used_j).min(needed);
                if delta <= Decimal::ZERO {
                    break;
                }
                alloc_map[i] += delta;
                alloc_map[j] -= delta;
                current_non_disc += delta * gain_i;
            }

            let x_swap: Vec<(usize, Decimal)> = alloc_map
                .into_iter()
                .enumerate()
                .filter(|(_, u)| *u > Decimal::ZERO)
                .collect();
            let sum_ok = x_swap.iter().map(|(_, u)| *u).sum::<Decimal>() == total_units
                && x_swap
                    .iter()
                    .all(|&(idx, u)| u > Decimal::ZERO && u <= parcels[idx].remaining_units);
            if sum_ok {
                let s_swap = evaluate_allocations(
                    &x_swap,
                    parcels,
                    total_units,
                    sell_date,
                    unit_price_base,
                    fee_base,
                    config,
                );
                if score_key(s_swap) < score_key(best_score) {
                    best_allocs = x_swap;
                    best_score = s_swap;
                }
            }
        }
    }

    let _ = best_score;
    best_allocs
}

pub(crate) fn select_parcel_allocations(
    parcels: &[&Parcel],
    total_units: Decimal,
    sell_date: NaiveDate,
    unit_price_base: Decimal,
    fee_base: Decimal,
    method: ParcelMethod,
    config: &EngineConfig,
) -> Vec<(usize, Decimal)> {
    match method {
        ParcelMethod::Fifo => {
            let mut order: Vec<usize> = (0..parcels.len()).collect();
            order.sort_by_key(|&i| (parcels[i].acquired_date, i));
            greedy_take(&order, parcels, total_units)
        }
        ParcelMethod::Lifo => {
            let mut order: Vec<usize> = (0..parcels.len()).collect();
            order.sort_by_key(|&i| (Reverse(parcels[i].acquired_date), Reverse(i)));
            greedy_take(&order, parcels, total_units)
        }
        ParcelMethod::Hifo => {
            let mut order: Vec<usize> = (0..parcels.len()).collect();
            order.sort_by_key(|&i| {
                (
                    Reverse(parcels[i].unit_cost_base()),
                    parcels[i].acquired_date,
                    i,
                )
            });
            greedy_take(&order, parcels, total_units)
        }
        ParcelMethod::MinCgt => select_min_cgt(
            parcels,
            total_units,
            sell_date,
            unit_price_base,
            fee_base,
            config,
        ),
    }
}

fn resolve_specific_lots(
    open_parcels: &[Parcel],
    symbol: &str,
    sell_date: NaiveDate,
    total_units: Decimal,
    specific_lots: &[SpecificParcelAllocation],
) -> Result<Vec<(usize, Decimal)>, LotkitError> {
    let mut remaining_by_idx: BTreeMap<usize, Decimal> = BTreeMap::new();
    let mut plan = Vec::with_capacity(specific_lots.len());
    let mut total_requested = Decimal::ZERO;

    for alloc in specific_lots {
        if alloc.units <= Decimal::ZERO {
            return Err(LotkitError::NonPositiveQuantity {
                symbol: symbol.to_string(),
                date: sell_date,
                qty: alloc.units,
            });
        }
        let parcel_idx = open_parcels
            .iter()
            .position(|p| p.parcel_id == alloc.parcel_id && p.symbol == symbol)
            .ok_or_else(|| LotkitError::UnknownParcel {
                parcel_id: alloc.parcel_id.clone(),
                date: sell_date,
            })?;
        let parcel = &open_parcels[parcel_idx];
        if sell_date < parcel.acquired_date {
            return Err(LotkitError::DisposalBeforeAcquisition {
                parcel_id: parcel.parcel_id.clone(),
                acq_date: parcel.acquired_date,
                sell_date,
            });
        }
        let avail = *remaining_by_idx
            .entry(parcel_idx)
            .or_insert(parcel.remaining_units);
        if alloc.units > avail {
            return Err(LotkitError::InsufficientUnits {
                symbol: symbol.to_string(),
                date: sell_date,
                requested: alloc.units,
                available: avail,
            });
        }
        if let Some(entry) = remaining_by_idx.get_mut(&parcel_idx) {
            *entry -= alloc.units;
        }
        total_requested += alloc.units;
        plan.push((parcel_idx, alloc.units));
    }

    if total_requested < total_units {
        return Err(LotkitError::InsufficientUnits {
            symbol: symbol.to_string(),
            date: sell_date,
            requested: total_units,
            available: total_requested,
        });
    }
    if total_requested > total_units {
        return Err(LotkitError::InvalidConfig(format!(
            "specific_lots total {total_requested} exceeds sell units {total_units} for {symbol} on {sell_date}"
        )));
    }

    Ok(plan)
}

pub fn replay(
    events: &[InvestmentEvent],
    fx: &FxTable,
    config: &EngineConfig,
) -> Result<PortfolioState, LotkitError> {
    validate_config(config)?;

    let mut indexed: Vec<(usize, &InvestmentEvent)> = events.iter().enumerate().collect();
    indexed.sort_by_key(|(idx, ev)| (ev.date(), ev.sort_rank(), *idx));

    let mut open_parcels: Vec<Parcel> = Vec::new();
    let mut closed_parcels: Vec<Parcel> = Vec::new();
    let mut realised_events: Vec<RealisedGainEvent> = Vec::new();
    let mut drp_residual_cash_base: BTreeMap<String, Decimal> = BTreeMap::new();

    for (_, event) in indexed {
        match event {
            InvestmentEvent::Open {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                ..
            }
            | InvestmentEvent::Buy {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                fee,
                ..
            } => {
                if *units <= Decimal::ZERO {
                    return Err(LotkitError::NonPositiveQuantity {
                        symbol: symbol.clone(),
                        date: *date,
                        qty: *units,
                    });
                }
                if unit_price.amount < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "unit_price",
                        amount: unit_price.amount,
                    });
                }
                if fee.amount < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "fee",
                        amount: fee.amount,
                    });
                }
                let price_base = fx.to_base(unit_price, *date)?;
                let fee_base = fx.to_base(fee, *date)?;
                let cost_base_base = (*units * price_base) + fee_base;
                open_parcels.push(Parcel {
                    parcel_id: format!("{symbol}-{date}-{id}"),
                    symbol: symbol.clone(),
                    platform: platform.clone(),
                    acquired_date: *date,
                    original_units: *units,
                    remaining_units: *units,
                    cost_base_base,
                    cumulative_amit_adj_base: Decimal::ZERO,
                    cumulative_roc_base: Decimal::ZERO,
                    source_event_id: id.clone(),
                });
            }
            InvestmentEvent::Drp {
                id,
                date,
                symbol,
                platform,
                units,
                unit_price,
                residual_cash_base,
                ..
            } => {
                if *units <= Decimal::ZERO {
                    return Err(LotkitError::NonPositiveQuantity {
                        symbol: symbol.clone(),
                        date: *date,
                        qty: *units,
                    });
                }
                if unit_price.amount < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "unit_price",
                        amount: unit_price.amount,
                    });
                }
                let price_base = fx.to_base(unit_price, *date)?;
                let cost_base_base = *units * price_base;
                open_parcels.push(Parcel {
                    parcel_id: format!("{symbol}-{date}-{id}"),
                    symbol: symbol.clone(),
                    platform: platform.clone(),
                    acquired_date: *date,
                    original_units: *units,
                    remaining_units: *units,
                    cost_base_base,
                    cumulative_amit_adj_base: Decimal::ZERO,
                    cumulative_roc_base: Decimal::ZERO,
                    source_event_id: id.clone(),
                });
                if !residual_cash_base.is_zero() {
                    *drp_residual_cash_base
                        .entry(symbol.clone())
                        .or_insert(Decimal::ZERO) += *residual_cash_base;
                }
            }
            InvestmentEvent::Split {
                date,
                symbol,
                numerator,
                denominator,
                ..
            } => {
                if *numerator <= Decimal::ZERO || *denominator <= Decimal::ZERO {
                    return Err(LotkitError::InvalidSplitRatio {
                        symbol: symbol.clone(),
                        date: *date,
                        numerator: *numerator,
                        denominator: *denominator,
                    });
                }
                for parcel in open_parcels.iter_mut().filter(|p| p.symbol == *symbol) {
                    parcel.remaining_units = (parcel.remaining_units * *numerator) / *denominator;
                    parcel.original_units = (parcel.original_units * *numerator) / *denominator;
                }
            }
            InvestmentEvent::AmitCostBaseAdj {
                id,
                date,
                symbol,
                per_unit_delta_base,
                tax_year,
                ..
            } => {
                let fy = tax_year
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| au_financial_year(*date));
                for parcel in open_parcels.iter_mut().filter(|p| p.symbol == *symbol) {
                    let delta = parcel.remaining_units * *per_unit_delta_base;
                    parcel.cumulative_amit_adj_base += delta;
                    let candidate = parcel.cost_base_base + delta;
                    if candidate < Decimal::ZERO {
                        let excess = -candidate;
                        parcel.cost_base_base = Decimal::ZERO;
                        realised_events.push(RealisedGainEvent {
                            event_id: id.clone(),
                            parcel_id: parcel.parcel_id.clone(),
                            symbol: parcel.symbol.clone(),
                            kind: RealisedGainKind::AmitZeroFloorE10,
                            acquired_date: parcel.acquired_date,
                            disposal_date: *date,
                            financial_year: fy.clone(),
                            units: parcel.remaining_units,
                            proceeds_base: excess,
                            cost_base_base: Decimal::ZERO,
                            capital_gain_base: excess,
                            discount_eligible: is_parcel_discount_eligible(
                                parcel.acquired_date,
                                *date,
                                config,
                            ),
                        });
                    } else {
                        parcel.cost_base_base = candidate;
                    }
                }
            }
            InvestmentEvent::ReturnOfCapital {
                id,
                date,
                symbol,
                per_unit_return_base,
                ..
            } => {
                if *per_unit_return_base < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "per_unit_return_base",
                        amount: *per_unit_return_base,
                    });
                }
                let fy = au_financial_year(*date);
                for parcel in open_parcels.iter_mut().filter(|p| p.symbol == *symbol) {
                    let reduction = parcel.remaining_units * *per_unit_return_base;
                    parcel.cumulative_roc_base += reduction;
                    let candidate = parcel.cost_base_base - reduction;
                    if candidate < Decimal::ZERO {
                        let excess = -candidate;
                        parcel.cost_base_base = Decimal::ZERO;
                        realised_events.push(RealisedGainEvent {
                            event_id: id.clone(),
                            parcel_id: parcel.parcel_id.clone(),
                            symbol: parcel.symbol.clone(),
                            kind: RealisedGainKind::ReturnOfCapitalExcess,
                            acquired_date: parcel.acquired_date,
                            disposal_date: *date,
                            financial_year: fy.clone(),
                            units: parcel.remaining_units,
                            proceeds_base: excess,
                            cost_base_base: Decimal::ZERO,
                            capital_gain_base: excess,
                            discount_eligible: is_parcel_discount_eligible(
                                parcel.acquired_date,
                                *date,
                                config,
                            ),
                        });
                    } else {
                        parcel.cost_base_base = candidate;
                    }
                }
            }
            InvestmentEvent::MergerDelist {
                id,
                date,
                old_symbol,
                new_symbol,
                ratio_new_per_old,
                tax_rollover,
                cash_boot_per_old_base,
                ..
            } => {
                if *ratio_new_per_old <= Decimal::ZERO {
                    return Err(LotkitError::NonPositiveQuantity {
                        symbol: old_symbol.clone(),
                        date: *date,
                        qty: *ratio_new_per_old,
                    });
                }
                if *cash_boot_per_old_base < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: old_symbol.clone(),
                        date: *date,
                        field: "cash_boot_per_old_base",
                        amount: *cash_boot_per_old_base,
                    });
                }
                let fy = au_financial_year(*date);
                for parcel in open_parcels.iter_mut().filter(|p| p.symbol == *old_symbol) {
                    let old_units = parcel.remaining_units;
                    let orig_acquired_date = parcel.acquired_date;
                    let cash_boot_total = old_units * *cash_boot_per_old_base;

                    parcel.symbol = new_symbol.clone();
                    parcel.remaining_units = old_units * *ratio_new_per_old;
                    parcel.original_units *= *ratio_new_per_old;

                    if *tax_rollover {
                        if cash_boot_total > Decimal::ZERO {
                            realised_events.push(RealisedGainEvent {
                                event_id: id.clone(),
                                parcel_id: parcel.parcel_id.clone(),
                                symbol: old_symbol.clone(),
                                kind: RealisedGainKind::MergerCashBoot,
                                acquired_date: orig_acquired_date,
                                disposal_date: *date,
                                financial_year: fy.clone(),
                                units: old_units,
                                proceeds_base: cash_boot_total,
                                cost_base_base: Decimal::ZERO,
                                capital_gain_base: cash_boot_total,
                                discount_eligible: is_parcel_discount_eligible(
                                    orig_acquired_date,
                                    *date,
                                    config,
                                ),
                            });
                        }
                    } else {
                        if cash_boot_total > Decimal::ZERO {
                            let consumed_cost_base = parcel.cost_base_base.min(cash_boot_total);
                            parcel.cost_base_base -= consumed_cost_base;
                            realised_events.push(RealisedGainEvent {
                                event_id: id.clone(),
                                parcel_id: parcel.parcel_id.clone(),
                                symbol: old_symbol.clone(),
                                kind: RealisedGainKind::MergerCashBoot,
                                acquired_date: orig_acquired_date,
                                disposal_date: *date,
                                financial_year: fy.clone(),
                                units: old_units,
                                proceeds_base: cash_boot_total,
                                cost_base_base: consumed_cost_base,
                                capital_gain_base: cash_boot_total - consumed_cost_base,
                                discount_eligible: is_parcel_discount_eligible(
                                    orig_acquired_date,
                                    *date,
                                    config,
                                ),
                            });
                        }
                        parcel.acquired_date = *date;
                    }
                }
            }
            InvestmentEvent::Demerger {
                id,
                date,
                parent_symbol,
                parent_cost_base_weight,
                children,
                ..
            } => {
                let mut weight_sum = *parent_cost_base_weight;
                let mut any_negative = *parent_cost_base_weight < Decimal::ZERO;
                for child in children {
                    if child.units_per_parent <= Decimal::ZERO {
                        return Err(LotkitError::NonPositiveQuantity {
                            symbol: child.symbol.clone(),
                            date: *date,
                            qty: child.units_per_parent,
                        });
                    }
                    if child.cost_base_weight < Decimal::ZERO {
                        any_negative = true;
                    }
                    weight_sum += child.cost_base_weight;
                }
                let tolerance = Decimal::new(1, 9);
                if any_negative || (weight_sum - Decimal::ONE).abs() > tolerance {
                    return Err(LotkitError::InvalidDemergerWeights {
                        symbol: parent_symbol.clone(),
                        date: *date,
                        sum: weight_sum,
                    });
                }

                let mut spawned = Vec::new();
                for parcel in open_parcels
                    .iter_mut()
                    .filter(|p| p.symbol == *parent_symbol)
                {
                    let orig_cost_base = parcel.cost_base_base;
                    let orig_units = parcel.remaining_units;
                    parcel.cost_base_base = orig_cost_base * *parent_cost_base_weight;

                    for (child_idx, child) in children.iter().enumerate() {
                        let child_units = orig_units * child.units_per_parent;
                        let child_cost_base = orig_cost_base * child.cost_base_weight;
                        spawned.push(Parcel {
                            parcel_id: format!(
                                "{}-{}-{}-{}-{}",
                                child.symbol, date, id, parcel.parcel_id, child_idx
                            ),
                            symbol: child.symbol.clone(),
                            platform: parcel.platform.clone(),
                            acquired_date: parcel.acquired_date,
                            original_units: child_units,
                            remaining_units: child_units,
                            cost_base_base: child_cost_base,
                            cumulative_amit_adj_base: Decimal::ZERO,
                            cumulative_roc_base: Decimal::ZERO,
                            source_event_id: id.clone(),
                        });
                    }
                }
                open_parcels.extend(spawned);
            }
            InvestmentEvent::Sell {
                id,
                date,
                symbol,
                units,
                unit_price,
                fee,
                method,
                specific_lots,
                ..
            } => {
                if *units <= Decimal::ZERO {
                    return Err(LotkitError::NonPositiveQuantity {
                        symbol: symbol.clone(),
                        date: *date,
                        qty: *units,
                    });
                }
                if unit_price.amount < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "unit_price",
                        amount: unit_price.amount,
                    });
                }
                if fee.amount < Decimal::ZERO {
                    return Err(LotkitError::NegativeAmount {
                        symbol: symbol.clone(),
                        date: *date,
                        field: "fee",
                        amount: fee.amount,
                    });
                }

                let unit_price_base = fx.to_base(unit_price, *date)?;
                let fee_base = fx.to_base(fee, *date)?;

                let total_available: Decimal = open_parcels
                    .iter()
                    .filter(|p| p.symbol == *symbol && p.remaining_units > Decimal::ZERO)
                    .map(|p| p.remaining_units)
                    .sum();
                if total_available < *units {
                    return Err(LotkitError::InsufficientUnits {
                        symbol: symbol.clone(),
                        date: *date,
                        requested: *units,
                        available: total_available,
                    });
                }

                let allocations: Vec<(usize, Decimal)> = if !specific_lots.is_empty() {
                    resolve_specific_lots(&open_parcels, symbol, *date, *units, specific_lots)?
                } else {
                    let candidate_indices: Vec<usize> = open_parcels
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.symbol == *symbol && p.remaining_units > Decimal::ZERO)
                        .map(|(i, _)| i)
                        .collect();
                    let candidate_refs: Vec<&Parcel> = candidate_indices
                        .iter()
                        .map(|&i| &open_parcels[i])
                        .collect();
                    let selected = select_parcel_allocations(
                        &candidate_refs,
                        *units,
                        *date,
                        unit_price_base,
                        fee_base,
                        method.unwrap_or(config.default_method),
                        config,
                    );
                    let mut mapped = Vec::with_capacity(selected.len());
                    for (local_idx, alloc_units) in selected {
                        let global_idx = candidate_indices[local_idx];
                        let parcel = &open_parcels[global_idx];
                        if *date < parcel.acquired_date {
                            return Err(LotkitError::DisposalBeforeAcquisition {
                                parcel_id: parcel.parcel_id.clone(),
                                acq_date: parcel.acquired_date,
                                sell_date: *date,
                            });
                        }
                        mapped.push((global_idx, alloc_units));
                    }
                    mapped
                };

                let fy = au_financial_year(*date);
                let fee_items: Vec<(&str, Decimal)> = allocations
                    .iter()
                    .map(|&(parcel_idx, alloc_units)| {
                        (open_parcels[parcel_idx].parcel_id.as_str(), alloc_units)
                    })
                    .collect();
                let fees = allocate_fees(&fee_items, *units, fee_base);

                for (pos, (parcel_idx, alloc_units)) in allocations.into_iter().enumerate() {
                    let parcel = &mut open_parcels[parcel_idx];
                    let allocated_cost_base = if alloc_units == parcel.remaining_units {
                        let cb = parcel.cost_base_base;
                        parcel.remaining_units = Decimal::ZERO;
                        parcel.cost_base_base = Decimal::ZERO;
                        cb
                    } else {
                        let cb = ((parcel.cost_base_base * alloc_units) / parcel.remaining_units)
                            .round_dp(12);
                        parcel.remaining_units -= alloc_units;
                        parcel.cost_base_base -= cb;
                        cb
                    };

                    let allocated_fee = fees[pos];

                    let proceeds_base = (alloc_units * unit_price_base) - allocated_fee;
                    realised_events.push(RealisedGainEvent {
                        event_id: id.clone(),
                        parcel_id: parcel.parcel_id.clone(),
                        symbol: parcel.symbol.clone(),
                        kind: RealisedGainKind::Disposal,
                        acquired_date: parcel.acquired_date,
                        disposal_date: *date,
                        financial_year: fy.clone(),
                        units: alloc_units,
                        proceeds_base,
                        cost_base_base: allocated_cost_base,
                        capital_gain_base: proceeds_base - allocated_cost_base,
                        discount_eligible: is_parcel_discount_eligible(
                            parcel.acquired_date,
                            *date,
                            config,
                        ),
                    });
                }

                let mut still_open = Vec::with_capacity(open_parcels.len());
                for parcel in open_parcels {
                    if parcel.remaining_units.is_zero() {
                        closed_parcels.push(parcel);
                    } else {
                        still_open.push(parcel);
                    }
                }
                open_parcels = still_open;
            }
        }
    }

    let fy_summaries = summarize_financial_years(&realised_events, config);
    Ok(PortfolioState {
        base_currency: config.base_currency.clone(),
        open_parcels,
        closed_parcels,
        realised_events,
        fy_summaries,
        drp_residual_cash_base,
    })
}
