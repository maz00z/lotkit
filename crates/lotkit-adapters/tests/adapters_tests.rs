use chrono::NaiveDate;
use lotkit_adapters::{
    AdapterError, blake3_hex, export_beancount, export_hledger, load_amma_csv, load_events_csv,
    load_events_jsonl, load_fx_json, load_portfolio_markdown, load_stake_csv,
    render_status_markdown, render_tax_report_markdown, render_what_if_markdown,
};
use lotkit_core::types::{
    FinancialYearSummary, InvestmentEvent, MethodSimulation, Money, Parcel, ParcelMethod,
    ParcelPick, PortfolioState, RealisedGainEvent, RealisedGainKind, WhatIfSellComparison,
};
use rust_decimal::Decimal;
use std::collections::BTreeMap;

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
}

fn dec(s: &str) -> Decimal {
    Decimal::from_str_exact(s).expect("valid decimal")
}

#[test]
fn jsonl_skips_blanks_and_comments_and_parses_events() {
    let input = r#"
# Header comment
{"type":"open","id":"e1","date":"2025-07-01","symbol":"VAS.AX","platform":"Stake","units":"10","unit_price":{"amount":"95.50","currency":"AUD"},"fee":{"amount":"3.00","currency":"AUD"},"notes":"initial"}

   # Indented comment
{"type":"buy","id":"e2","date":"2025-08-15","symbol":"AAPL","platform":"Stake","units":"5","unit_price":{"amount":"210.00","currency":"USD"},"fee":{"amount":"0","currency":"USD"}}
"#;
    let events = load_events_jsonl(input).expect("jsonl loads");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].id(), "e1");
    assert_eq!(events[1].id(), "e2");
    assert_eq!(events[1].date(), d(2025, 8, 15));
}

#[test]
fn fx_json_supports_flat_human_format() {
    let json = r#"{
  "base_currency": "AUD",
  "rates": [
    {"date": "2026-04-14", "currency": "usd", "rate": "0.7099"},
    {"date": "2026-04-15", "currency": "USD", "rate": 0.7125}
  ]
}"#;
    let fx = load_fx_json(json).expect("fx json loads");
    assert_eq!(fx.base_currency, "AUD");
    assert_eq!(
        fx.rates.get(&(d(2026, 4, 14), "USD".to_string())),
        Some(&dec("0.7099"))
    );
    assert_eq!(
        fx.rates.get(&(d(2026, 4, 15), "USD".to_string())),
        Some(&dec("0.7125"))
    );
    let converted = fx
        .to_base(&Money::new(dec("70.99"), "USD"), d(2026, 4, 14))
        .expect("fx conversion succeeds");
    assert_eq!(converted, dec("100"));
}

#[test]
fn canonical_csv_loads_all_supported_variants() {
    let csv = "\
id,date,type,symbol,platform,units,unit_price,price_currency,fee,fee_currency,param1,param2,notes
e1,2024-01-10,open,VAS.AX,Stake,100,90.00,AUD,3.00,AUD,,,opening
e2,2024-06-01,buy,NVDA,Stake,10,100.00,USD,0,USD,,,ai buy
e3,2024-06-10,split,NVDA,Stake,,,,,,10,1,10-for-1
e4,2024-07-15,drp,VAS.AX,Stake,2,92.50,AUD,,,12.34,,drp reinvest
e5,2025-06-30,amit_cost_base_adj,VAS.AX,,,,,,, -0.15,2024-25,AMMA adj
e6,2025-09-01,return_of_capital,VAS.AX,,,,,,,0.50,,RoC
e7,2025-10-01,merger_delist,OLDCO,,,,,,,NEWCO,0.5,scrip rollover
e8,2026-01-20,sell,NVDA,Stake,25,15.00,USD,1.00,USD,hifo,,trim
";
    let events = load_events_csv(csv).expect("canonical csv loads");
    assert_eq!(events.len(), 8);

    assert!(matches!(events[0], InvestmentEvent::Open { .. }));
    assert!(matches!(events[1], InvestmentEvent::Buy { .. }));
    assert!(matches!(
        events[2],
        InvestmentEvent::Split {
            numerator,
            denominator,
            ..
        } if numerator == dec("10") && denominator == dec("1")
    ));
    assert!(matches!(
        events[3],
        InvestmentEvent::Drp {
            residual_cash_base,
            ..
        } if residual_cash_base == dec("12.34")
    ));
    assert!(matches!(
        &events[4],
        InvestmentEvent::AmitCostBaseAdj {
            per_unit_delta_base,
            tax_year: Some(fy),
            ..
        } if *per_unit_delta_base == dec("-0.15") && fy == "2024-25"
    ));
    assert!(matches!(
        events[5],
        InvestmentEvent::ReturnOfCapital {
            per_unit_return_base,
            ..
        } if per_unit_return_base == dec("0.50")
    ));
    assert!(matches!(
        &events[6],
        InvestmentEvent::MergerDelist {
            old_symbol,
            new_symbol,
            ratio_new_per_old,
            tax_rollover: true,
            ..
        } if old_symbol == "OLDCO" && new_symbol == "NEWCO" && *ratio_new_per_old == dec("0.5")
    ));
    assert!(matches!(
        events[7],
        InvestmentEvent::Sell {
            method: Some(ParcelMethod::Hifo),
            ..
        }
    ));
}

#[test]
fn portfolio_markdown_parses_trades_and_fx_with_usd_and_aud() {
    let ledger_md = r#"
# My Portfolio

## Trades
| Date | Platform | Asset | Bucket | Action | Units | Price (AUD) | Fee (AUD) | Notes |
| --- | --- | --- | --- | --- | ---: | ---: | ---: | --- |
| 2025-07-01 | Stake | VGS | Core | Open | 50 | $64.870 | 3 AUD | Initial parcel |
| 2026-04-14 | Stake | AAPL | Satellite | Buy | 10 | 50.40 USD | $1,000.00 | Note with USD |
| 2026-05-01 | Stake | VGS | Core | DRP | 1.25 | 66.10 | - | Reinvest |
| 2026-06-01 | Stake | AAPL | Satellite | Sell | 5 | 55.00 USD | 0 USD | Partial sell |
"#;
    let config_md = r#"
# Config

## FX
| Date | AUD/USD |
| --- | ---: |
| 2026-04-14 | 0.7099 |
| 2026-06-01 | 0.7150 |
"#;
    let (events, fx) = load_portfolio_markdown(ledger_md, config_md).expect("markdown loads");
    assert_eq!(events.len(), 4);

    match &events[0] {
        InvestmentEvent::Open {
            symbol,
            unit_price,
            fee,
            ..
        } => {
            assert_eq!(symbol, "VGS");
            assert_eq!(*unit_price, Money::aud(dec("64.870")));
            assert_eq!(*fee, Money::aud(dec("3")));
        }
        other => panic!("unexpected event[0]: {other:?}"),
    }

    match &events[1] {
        InvestmentEvent::Buy {
            symbol,
            unit_price,
            fee,
            ..
        } => {
            assert_eq!(symbol, "AAPL");
            assert_eq!(*unit_price, Money::new(dec("50.40"), "USD"));
            assert_eq!(*fee, Money::aud(dec("1000.00")));
        }
        other => panic!("unexpected event[1]: {other:?}"),
    }

    assert!(matches!(events[2], InvestmentEvent::Drp { .. }));
    assert!(matches!(events[3], InvestmentEvent::Sell { .. }));
    assert_eq!(
        fx.rates.get(&(d(2026, 4, 14), "USD".to_string())),
        Some(&dec("0.7099"))
    );
    assert_eq!(
        fx.rates.get(&(d(2026, 6, 1), "USD".to_string())),
        Some(&dec("0.7150"))
    );

    let err = load_portfolio_markdown("# No trades", config_md).expect_err("missing section");
    assert!(matches!(err, AdapterError::MissingSection(_)));
}

#[test]
fn stake_and_amma_csv_loaders_work() {
    let stake_csv = "\
Settlement Date,Ticker,Side,Quantity,Effective Price,Brokerage,Currency
14/04/2026,NVDA,BUY,10,$110.50,0,USD
2026-05-20,VAS.AX,SELL,-4,98.25,3.00,AUD
";
    let stake_events = load_stake_csv(stake_csv).expect("stake csv loads");
    assert_eq!(stake_events.len(), 2);
    match &stake_events[0] {
        InvestmentEvent::Buy {
            date,
            symbol,
            units,
            unit_price,
            ..
        } => {
            assert_eq!(*date, d(2026, 4, 14));
            assert_eq!(symbol, "NVDA");
            assert_eq!(*units, dec("10"));
            assert_eq!(*unit_price, Money::new(dec("110.50"), "USD"));
        }
        other => panic!("unexpected stake event[0]: {other:?}"),
    }
    match &stake_events[1] {
        InvestmentEvent::Sell {
            date,
            symbol,
            units,
            unit_price,
            fee,
            ..
        } => {
            assert_eq!(*date, d(2026, 5, 20));
            assert_eq!(symbol, "VAS.AX");
            assert_eq!(*units, dec("4"));
            assert_eq!(*unit_price, Money::aud(dec("98.25")));
            assert_eq!(*fee, Money::aud(dec("3.00")));
        }
        other => panic!("unexpected stake event[1]: {other:?}"),
    }

    let amma_csv = "\
date,symbol,per_unit_delta_aud,tax_year,notes
2025-06-30,VAS.AX,-0.2145,2024-25,AMIT decrease
2026-06-30,VGS.AX,0.1200,2025-26,AMIT increase
";
    let amma_events = load_amma_csv(amma_csv).expect("amma csv loads");
    assert_eq!(amma_events.len(), 2);
    assert!(matches!(
        &amma_events[0],
        InvestmentEvent::AmitCostBaseAdj {
            symbol,
            per_unit_delta_base,
            tax_year: Some(fy),
            ..
        } if symbol == "VAS.AX" && *per_unit_delta_base == dec("-0.2145") && fy == "2024-25"
    ));
}

#[test]
fn exports_render_beancount_hledger_and_markdown_reports() {
    let mut fy_summaries = BTreeMap::new();
    fy_summaries.insert(
        "2025-26".to_string(),
        FinancialYearSummary {
            financial_year: "2025-26".to_string(),
            gross_discountable_gains_base: dec("1000"),
            gross_non_discountable_gains_base: dec("200"),
            gross_capital_losses_base: dec("100"),
            prior_year_losses_applied_base: dec("50"),
            losses_offset_against_non_discountable_base: dec("150"),
            losses_offset_against_discountable_base: dec("0"),
            cgt_discount_amount_base: dec("500"),
            net_capital_gain_base: dec("550"),
            carry_forward_loss_out_base: dec("0"),
            e10_amit_gains_base: dec("0"),
            event_count: 1,
        },
    );

    let state = PortfolioState {
        base_currency: "AUD".to_string(),
        open_parcels: vec![
            Parcel {
                parcel_id: "p-1".to_string(),
                symbol: "VAS.AX".to_string(),
                platform: "Stake".to_string(),
                acquired_date: d(2025, 1, 10),
                original_units: dec("10"),
                remaining_units: dec("10"),
                cost_base_base: dec("950"),
                cumulative_amit_adj_base: dec("-10"),
                cumulative_roc_base: dec("0"),
                source_event_id: "e1".to_string(),
            },
            Parcel {
                parcel_id: "p-2".to_string(),
                symbol: "VGS".to_string(),
                platform: "Stake".to_string(),
                acquired_date: d(2025, 2, 20),
                original_units: dec("3"),
                remaining_units: dec("3"),
                cost_base_base: dec("100"),
                cumulative_amit_adj_base: dec("0"),
                cumulative_roc_base: dec("5"),
                source_event_id: "e2".to_string(),
            },
        ],
        closed_parcels: Vec::new(),
        realised_events: vec![RealisedGainEvent {
            event_id: "sell-1".to_string(),
            parcel_id: "p-0".to_string(),
            symbol: "VAS.AX".to_string(),
            kind: RealisedGainKind::Disposal,
            acquired_date: d(2024, 1, 1),
            disposal_date: d(2025, 8, 1),
            financial_year: "2025-26".to_string(),
            units: dec("5"),
            proceeds_base: dec("1500"),
            cost_base_base: dec("500"),
            capital_gain_base: dec("1000"),
            discount_eligible: true,
        }],
        fy_summaries,
        drp_residual_cash_base: BTreeMap::new(),
    };

    let status_md = render_status_markdown(&state);
    assert!(status_md.contains("VAS.AX"));
    assert!(status_md.contains("p-1"));
    assert!(status_md.contains("950.00"));

    let tax_md = render_tax_report_markdown(&state, Some("2025-26"));
    assert!(tax_md.contains("FY 2025-26"));
    assert!(tax_md.contains("550.00"));
    assert!(tax_md.contains("sell-1"));

    let what_if = WhatIfSellComparison {
        symbol: "VAS.AX".to_string(),
        sell_date: d(2026, 4, 15),
        unit_price_base: dec("110"),
        comparisons: vec![
            MethodSimulation {
                method: ParcelMethod::Fifo,
                units_sold: dec("5"),
                gross_proceeds_base: dec("550"),
                net_proceeds_base: dec("547"),
                total_cost_base: dec("400"),
                gross_gain_base: dec("147"),
                net_taxable_gain_base: dec("147"),
                estimated_tax_base: dec("66.15"),
                after_tax_proceeds_base: dec("480.85"),
                picks: vec![],
            },
            MethodSimulation {
                method: ParcelMethod::MinCgt,
                units_sold: dec("5"),
                gross_proceeds_base: dec("550"),
                net_proceeds_base: dec("547"),
                total_cost_base: dec("475"),
                gross_gain_base: dec("72"),
                net_taxable_gain_base: dec("36"),
                estimated_tax_base: dec("16.20"),
                after_tax_proceeds_base: dec("530.80"),
                picks: vec![ParcelPick {
                    parcel_id: "p-1".to_string(),
                    acquired_date: d(2025, 1, 10),
                    units_to_sell: dec("5"),
                    allocated_cost_base: dec("475"),
                    allocated_proceeds_base: dec("547"),
                    gross_gain_base: dec("72"),
                    discount_eligible: true,
                    taxable_gain_base: dec("36"),
                }],
            },
        ],
        best_method: ParcelMethod::MinCgt,
        tax_saved_vs_fifo_base: dec("49.95"),
    };
    let what_if_md = render_what_if_markdown(&what_if);
    assert!(what_if_md.contains("MIN_CGT"));
    assert!(what_if_md.contains("49.95"));
    assert!(what_if_md.contains("p-1"));

    let beancount = export_beancount(&state);
    assert!(beancount.contains("option \"operating_currency\" \"AUD\""));
    assert!(beancount.contains("2025-01-10 open Assets:Investments:Stake:VAS-AX VAS.AX"));
    assert!(beancount.contains("{95 AUD, 2025-01-10, \"p-1\"}"));
    assert!(beancount.contains("Equity:Opening-Balances  -950 AUD"));

    let hledger = export_hledger(&state);
    assert!(hledger.contains("account Assets:Investments:Stake:VAS-AX"));
    assert!(hledger.contains("10 \"VAS.AX\" @ 95 AUD"));
    assert!(hledger.contains("3 VGS @@ 100 AUD"));

    let hash = blake3_hex(b"lotkit");
    assert_eq!(hash.len(), 64);
}
