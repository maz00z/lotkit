use lotkit_core::types::{
    Parcel, ParcelMethod, PortfolioState, RealisedGainKind, WhatIfSellComparison,
};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

fn fmt_dec(d: Decimal) -> String {
    d.normalize().to_string()
}

fn fmt_money(d: Decimal) -> String {
    format!("{:.2}", d.round_dp(2))
}

fn fmt_method(m: ParcelMethod) -> &'static str {
    match m {
        ParcelMethod::Fifo => "FIFO",
        ParcelMethod::Lifo => "LIFO",
        ParcelMethod::Hifo => "HIFO",
        ParcelMethod::MinCgt => "MIN_CGT",
    }
}

fn fmt_gain_kind(k: RealisedGainKind) -> &'static str {
    match k {
        RealisedGainKind::Disposal => "Disposal",
        RealisedGainKind::AmitZeroFloorE10 => "AMIT E10 Zero-Floor",
        RealisedGainKind::ReturnOfCapitalExcess => "RoC Excess",
        RealisedGainKind::MergerCashBoot => "Merger Cash Boot",
    }
}

pub fn render_status_markdown(state: &PortfolioState) -> String {
    let mut out = String::new();
    let base = &state.base_currency;
    let _ = writeln!(out, "# Portfolio Status ({base})");
    let _ = writeln!(out);

    if state.open_parcels.is_empty() {
        let _ = writeln!(out, "No open parcels.");
        return out;
    }

    let mut by_symbol: BTreeMap<&str, Vec<&Parcel>> = BTreeMap::new();
    for parcel in &state.open_parcels {
        by_symbol.entry(&parcel.symbol).or_default().push(parcel);
    }
    for parcels in by_symbol.values_mut() {
        parcels.sort_by(|a, b| {
            a.acquired_date
                .cmp(&b.acquired_date)
                .then_with(|| a.parcel_id.cmp(&b.parcel_id))
        });
    }

    let _ = writeln!(
        out,
        "| Symbol | Parcel ID | Platform | Acquired Date | Units | Adjusted Cost Base ({base}) | Unit Cost Base ({base}) | Cumulative AMIT Adj ({base}) | Cumulative RoC Adj ({base}) |"
    );
    let _ = writeln!(
        out,
        "| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: |"
    );

    for (symbol, parcels) in &by_symbol {
        let mut sym_units = Decimal::ZERO;
        let mut sym_cost = Decimal::ZERO;
        let mut sym_amit = Decimal::ZERO;
        let mut sym_roc = Decimal::ZERO;

        for p in parcels {
            sym_units += p.remaining_units;
            sym_cost += p.cost_base_base;
            sym_amit += p.cumulative_amit_adj_base;
            sym_roc += p.cumulative_roc_base;
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                symbol,
                p.parcel_id,
                p.platform,
                p.acquired_date,
                fmt_dec(p.remaining_units),
                fmt_money(p.cost_base_base),
                fmt_dec(p.unit_cost_base().round_dp(4)),
                fmt_money(p.cumulative_amit_adj_base),
                fmt_money(p.cumulative_roc_base),
            );
        }

        let avg_unit = if sym_units.is_zero() {
            Decimal::ZERO
        } else {
            (sym_cost / sym_units).round_dp(4)
        };
        let _ = writeln!(
            out,
            "| **{} Total** | - | - | - | **{}** | **{}** | **{}** | **{}** | **{}** |",
            symbol,
            fmt_dec(sym_units),
            fmt_money(sym_cost),
            fmt_dec(avg_unit),
            fmt_money(sym_amit),
            fmt_money(sym_roc),
        );
    }

    out
}

pub fn render_tax_report_markdown(state: &PortfolioState, fy: Option<&str>) -> String {
    let mut out = String::new();
    let base = &state.base_currency;
    let _ = writeln!(
        out,
        "# ATO myTax / CGT Schedule / Section 18H Audit Report ({base})"
    );
    let _ = writeln!(out);

    let summaries: Vec<_> = state
        .fy_summaries
        .iter()
        .filter(|(k, _)| fy.is_none_or(|target| k.as_str() == target))
        .collect();

    if summaries.is_empty() {
        let _ = writeln!(out, "No financial year CGT summaries available.");
    } else {
        let _ = writeln!(out, "## Financial Year CGT Summaries");
        let _ = writeln!(out);
        for (year, s) in &summaries {
            let _ = writeln!(out, "### FY {year}");
            let _ = writeln!(out);
            let _ = writeln!(out, "| Item | Amount ({base}) |");
            let _ = writeln!(out, "| --- | ---: |");
            let _ = writeln!(
                out,
                "| Gross Discountable Gains (>=12m) | {} |",
                fmt_money(s.gross_discountable_gains_base)
            );
            let _ = writeln!(
                out,
                "| Gross Non-Discountable Gains | {} |",
                fmt_money(s.gross_non_discountable_gains_base)
            );
            let _ = writeln!(
                out,
                "| Gross Capital Losses (Current Year) | {} |",
                fmt_money(s.gross_capital_losses_base)
            );
            let _ = writeln!(
                out,
                "| Prior-Year Losses Applied | {} |",
                fmt_money(s.prior_year_losses_applied_base)
            );
            let _ = writeln!(
                out,
                "| Losses Offset Order (1st: Non-Discountable) | {} |",
                fmt_money(s.losses_offset_against_non_discountable_base)
            );
            let _ = writeln!(
                out,
                "| Losses Offset Order (2nd: Discountable) | {} |",
                fmt_money(s.losses_offset_against_discountable_base)
            );
            let _ = writeln!(
                out,
                "| 50% CGT Discount Applied | {} |",
                fmt_money(s.cgt_discount_amount_base)
            );
            let _ = writeln!(
                out,
                "| E10 AMIT Gains | {} |",
                fmt_money(s.e10_amit_gains_base)
            );
            let _ = writeln!(
                out,
                "| **Net Capital Gain** | **{}** |",
                fmt_money(s.net_capital_gain_base)
            );
            let _ = writeln!(
                out,
                "| Carry-Forward Loss Out | {} |",
                fmt_money(s.carry_forward_loss_out_base)
            );
            let _ = writeln!(out, "| Realised Events | {} |", s.event_count);
            let _ = writeln!(out);
        }
    }

    let events: Vec<_> = state
        .realised_events
        .iter()
        .filter(|e| fy.is_none_or(|target| e.financial_year.as_str() == target))
        .collect();

    if !events.is_empty() {
        let _ = writeln!(out, "## Parcel-Level CGT Audit Trail");
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| FY | Event ID | Parcel ID | Symbol | Kind | Acquired | Disposed | Units | Proceeds ({base}) | Cost Base ({base}) | Capital Gain ({base}) | Discount Eligible |"
        );
        let _ = writeln!(
            out,
            "| --- | --- | --- | --- | --- | --- | --- | ---: | ---: | ---: | ---: | --- |"
        );
        for ev in events {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                ev.financial_year,
                ev.event_id,
                ev.parcel_id,
                ev.symbol,
                fmt_gain_kind(ev.kind),
                ev.acquired_date,
                ev.disposal_date,
                fmt_dec(ev.units),
                fmt_money(ev.proceeds_base),
                fmt_money(ev.cost_base_base),
                fmt_money(ev.capital_gain_base),
                if ev.discount_eligible { "Yes" } else { "No" },
            );
        }
    }

    out
}

pub fn render_what_if_markdown(cmp: &WhatIfSellComparison) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# What-If Sell Comparison: {} on {} @ {}",
        cmp.symbol,
        cmp.sell_date,
        fmt_dec(cmp.unit_price_base)
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "| Method | Units Sold | Gross Proceeds | Net Proceeds | Cost Base | Gross Gain | Taxable Gain | Est. Tax | After-Tax Proceeds |"
    );
    let _ = writeln!(
        out,
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |"
    );

    for sim in &cmp.comparisons {
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            fmt_method(sim.method),
            fmt_dec(sim.units_sold),
            fmt_money(sim.gross_proceeds_base),
            fmt_money(sim.net_proceeds_base),
            fmt_money(sim.total_cost_base),
            fmt_money(sim.gross_gain_base),
            fmt_money(sim.net_taxable_gain_base),
            fmt_money(sim.estimated_tax_base),
            fmt_money(sim.after_tax_proceeds_base),
        );
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "- **Best Method**: {}", fmt_method(cmp.best_method));
    let _ = writeln!(
        out,
        "- **Tax Saved vs FIFO**: {}",
        fmt_money(cmp.tax_saved_vs_fifo_base)
    );

    if let Some(best_sim) = cmp.comparisons.iter().find(|s| s.method == cmp.best_method) {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "## Nominated Parcels ({})",
            fmt_method(cmp.best_method)
        );
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "| Parcel ID | Acquired Date | Units to Sell | Allocated Cost Base | Allocated Proceeds | Gross Gain | Discount Eligible | Taxable Gain |"
        );
        let _ = writeln!(
            out,
            "| --- | --- | ---: | ---: | ---: | ---: | --- | ---: |"
        );
        for pick in &best_sim.picks {
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} | {} |",
                pick.parcel_id,
                pick.acquired_date,
                fmt_dec(pick.units_to_sell),
                fmt_money(pick.allocated_cost_base),
                fmt_money(pick.allocated_proceeds_base),
                fmt_money(pick.gross_gain_base),
                if pick.discount_eligible { "Yes" } else { "No" },
                fmt_money(pick.taxable_gain_base),
            );
        }
    }

    out
}

fn sanitize_account_segment(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
        } else if (ch == '-' || ch == '_' || ch == '.' || ch == ' ') && !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) if first.is_ascii_uppercase() || first.is_ascii_digit() => trimmed.to_string(),
        Some(first) if first.is_ascii_lowercase() => {
            let mut capitalized = first.to_ascii_uppercase().to_string();
            capitalized.push_str(chars.as_str());
            capitalized
        }
        _ => format!("{fallback}-{trimmed}"),
    }
}

fn sanitize_beancount_commodity(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    let mut out = String::new();
    for ch in upper.chars() {
        if ch.is_ascii_uppercase() || ch.is_ascii_digit() || matches!(ch, '\'' | '.' | '_' | '-') {
            out.push(ch);
        }
    }
    let trimmed = out.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if trimmed.is_empty() {
        "ASSET".to_string()
    } else if trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_uppercase())
    {
        trimmed.to_string()
    } else {
        format!("A{trimmed}")
    }
}

fn format_hledger_commodity(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "\"ASSET\"".to_string();
    }
    if trimmed.chars().all(|c| c.is_ascii_alphanumeric()) {
        trimmed.to_string()
    } else {
        format!("\"{trimmed}\"")
    }
}

pub fn export_beancount(state: &PortfolioState) -> String {
    let mut out = String::new();
    let base = sanitize_beancount_commodity(&state.base_currency);
    let _ = writeln!(out, "option \"operating_currency\" \"{base}\"");
    let _ = writeln!(out);

    let mut parcels: Vec<&Parcel> = state.open_parcels.iter().collect();
    parcels.sort_by(|a, b| {
        a.acquired_date
            .cmp(&b.acquired_date)
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.parcel_id.cmp(&b.parcel_id))
    });

    if let Some(first) = parcels.first() {
        let _ = writeln!(
            out,
            "{} open Equity:Opening-Balances {base}",
            first.acquired_date
        );
    }

    let mut opened_accounts: BTreeSet<(String, String)> = BTreeSet::new();
    for p in &parcels {
        let platform = sanitize_account_segment(&p.platform, "Broker");
        let sym_seg = sanitize_account_segment(&p.symbol, "Asset");
        let account = format!("Assets:Investments:{platform}:{sym_seg}");
        let commodity = sanitize_beancount_commodity(&p.symbol);
        if opened_accounts.insert((account.clone(), commodity.clone())) {
            let _ = writeln!(out, "{} open {account} {commodity}", p.acquired_date);
        }
    }

    if !parcels.is_empty() {
        let _ = writeln!(out);
    }

    for p in parcels {
        let platform = sanitize_account_segment(&p.platform, "Broker");
        let sym_seg = sanitize_account_segment(&p.symbol, "Asset");
        let account = format!("Assets:Investments:{platform}:{sym_seg}");
        let commodity = sanitize_beancount_commodity(&p.symbol);
        let unit_cost = p.unit_cost_base().round_dp(6);
        let _ = writeln!(
            out,
            "{} * \"Lot {} ({})\"",
            p.acquired_date, p.parcel_id, p.symbol
        );
        let _ = writeln!(
            out,
            "  {account}  {} {commodity} {{{} {base}, {}, \"{}\"}}",
            fmt_dec(p.remaining_units),
            fmt_dec(unit_cost),
            p.acquired_date,
            p.parcel_id
        );
        let _ = writeln!(
            out,
            "  Equity:Opening-Balances  -{} {base}",
            fmt_dec(p.cost_base_base)
        );
        let _ = writeln!(out);
    }

    out
}

pub fn export_hledger(state: &PortfolioState) -> String {
    let mut out = String::new();
    let base = format_hledger_commodity(&state.base_currency);

    let mut parcels: Vec<&Parcel> = state.open_parcels.iter().collect();
    parcels.sort_by(|a, b| {
        a.acquired_date
            .cmp(&b.acquired_date)
            .then_with(|| a.symbol.cmp(&b.symbol))
            .then_with(|| a.parcel_id.cmp(&b.parcel_id))
    });

    let mut accounts: BTreeSet<String> = BTreeSet::new();
    for p in &parcels {
        let platform = sanitize_account_segment(&p.platform, "Broker");
        let sym_seg = sanitize_account_segment(&p.symbol, "Asset");
        accounts.insert(format!("Assets:Investments:{platform}:{sym_seg}"));
    }
    if !accounts.is_empty() {
        let _ = writeln!(out, "account Equity:Opening-Balances");
        for acc in &accounts {
            let _ = writeln!(out, "account {acc}");
        }
        let _ = writeln!(out);
    }

    for p in parcels {
        let platform = sanitize_account_segment(&p.platform, "Broker");
        let sym_seg = sanitize_account_segment(&p.symbol, "Asset");
        let account = format!("Assets:Investments:{platform}:{sym_seg}");
        let commodity = format_hledger_commodity(&p.symbol);
        let unit_cost = p.unit_cost_base();
        let exact_unit = (unit_cost.round_dp(6) * p.remaining_units) == p.cost_base_base;

        let _ = writeln!(
            out,
            "{} Lot {} ({}) ; parcel_id:{}",
            p.acquired_date, p.parcel_id, p.symbol, p.parcel_id
        );
        if exact_unit {
            let _ = writeln!(
                out,
                "    {account}    {} {commodity} @ {} {base}",
                fmt_dec(p.remaining_units),
                fmt_dec(unit_cost.round_dp(6))
            );
        } else {
            let _ = writeln!(
                out,
                "    {account}    {} {commodity} @@ {} {base}",
                fmt_dec(p.remaining_units),
                fmt_dec(p.cost_base_base)
            );
        }
        let _ = writeln!(
            out,
            "    Equity:Opening-Balances    -{} {base}",
            fmt_dec(p.cost_base_base)
        );
        let _ = writeln!(out);
    }

    out
}
