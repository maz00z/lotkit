use chrono::NaiveDate;
use lotkit_core::{
    DemergerChild, EngineConfig, FxTable, InvestmentEvent, Jurisdiction, LotkitError, Money,
    ParcelMethod, RealisedGainEvent, RealisedGainKind, SpecificParcelAllocation, WhatIfSellRequest,
    au_financial_year, is_au_cgt_discount_eligible, replay, simulate_what_if_sell,
    summarize_financial_years,
};
use proptest::prelude::*;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn d(y: i32, m: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, day).expect("valid test date")
}

fn buy(
    id: &str,
    date: NaiveDate,
    symbol: &str,
    units: Decimal,
    price: Decimal,
    fee: Decimal,
) -> InvestmentEvent {
    InvestmentEvent::Buy {
        id: id.to_string(),
        date,
        symbol: symbol.to_string(),
        platform: "CHESS".to_string(),
        units,
        unit_price: Money::aud(price),
        fee: Money::aud(fee),
        notes: String::new(),
    }
}

#[test]
fn au_financial_year_boundaries() {
    assert_eq!(au_financial_year(d(2025, 7, 1)), "FY2025-26");
    assert_eq!(au_financial_year(d(2026, 6, 30)), "FY2025-26");
    assert_eq!(au_financial_year(d(2025, 6, 30)), "FY2024-25");
    assert_eq!(au_financial_year(d(2025, 1, 1)), "FY2024-25");
    assert_eq!(au_financial_year(d(1999, 7, 1)), "FY1999-00");
    assert_eq!(au_financial_year(d(2000, 6, 30)), "FY1999-00");
}

#[test]
fn ato_12_month_discount_boundaries_and_leap_day() {
    assert!(!is_au_cgt_discount_eligible(d(2024, 3, 15), d(2025, 3, 15)));
    assert!(is_au_cgt_discount_eligible(d(2024, 3, 15), d(2025, 3, 16)));
    assert!(!is_au_cgt_discount_eligible(d(2024, 3, 15), d(2024, 3, 15)));
    assert!(!is_au_cgt_discount_eligible(d(2024, 3, 15), d(2024, 3, 14)));

    assert!(!is_au_cgt_discount_eligible(d(2024, 2, 29), d(2025, 2, 28)));
    assert!(is_au_cgt_discount_eligible(d(2024, 2, 29), d(2025, 3, 1)));

    assert!(!is_au_cgt_discount_eligible(d(2023, 2, 28), d(2024, 2, 28)));
    assert!(is_au_cgt_discount_eligible(d(2023, 2, 28), d(2024, 2, 29)));
}

#[test]
fn ato_loss_offset_ordering_and_carry_forward() {
    let events = vec![
        RealisedGainEvent {
            event_id: "e1".into(),
            parcel_id: "p1".into(),
            symbol: "VAS".into(),
            kind: RealisedGainKind::Disposal,
            acquired_date: d(2023, 1, 1),
            disposal_date: d(2024, 8, 1),
            financial_year: "FY2024-25".into(),
            units: dec!(10),
            proceeds_base: dec!(3000),
            cost_base_base: dec!(1000),
            capital_gain_base: dec!(2000),
            discount_eligible: true,
        },
        RealisedGainEvent {
            event_id: "e2".into(),
            parcel_id: "p2".into(),
            symbol: "VAS".into(),
            kind: RealisedGainKind::Disposal,
            acquired_date: d(2024, 5, 1),
            disposal_date: d(2024, 9, 1),
            financial_year: "FY2024-25".into(),
            units: dec!(10),
            proceeds_base: dec!(2000),
            cost_base_base: dec!(1000),
            capital_gain_base: dec!(1000),
            discount_eligible: false,
        },
        RealisedGainEvent {
            event_id: "e3".into(),
            parcel_id: "p3".into(),
            symbol: "BHP".into(),
            kind: RealisedGainKind::Disposal,
            acquired_date: d(2023, 1, 1),
            disposal_date: d(2024, 10, 1),
            financial_year: "FY2024-25".into(),
            units: dec!(10),
            proceeds_base: dec!(500),
            cost_base_base: dec!(2000),
            capital_gain_base: dec!(-1500),
            discount_eligible: true,
        },
        RealisedGainEvent {
            event_id: "e4".into(),
            parcel_id: "p4".into(),
            symbol: "VAS".into(),
            kind: RealisedGainKind::AmitZeroFloorE10,
            acquired_date: d(2023, 1, 1),
            disposal_date: d(2025, 8, 1),
            financial_year: "FY2025-26".into(),
            units: dec!(10),
            proceeds_base: dec!(400),
            cost_base_base: dec!(0),
            capital_gain_base: dec!(400),
            discount_eligible: true,
        },
    ];

    let config = EngineConfig {
        carry_forward_loss_base: dec!(200),
        ..EngineConfig::default()
    };
    let summaries = summarize_financial_years(&events, &config);

    let fy24 = summaries.get("FY2024-25").expect("FY2024-25 present");
    assert_eq!(fy24.gross_non_discountable_gains_base, dec!(1000));
    assert_eq!(fy24.gross_discountable_gains_base, dec!(2000));
    assert_eq!(fy24.gross_capital_losses_base, dec!(1500));
    assert_eq!(fy24.prior_year_losses_applied_base, dec!(200));
    assert_eq!(fy24.losses_offset_against_non_discountable_base, dec!(1000));
    assert_eq!(fy24.losses_offset_against_discountable_base, dec!(700));
    assert_eq!(fy24.cgt_discount_amount_base, dec!(650));
    assert_eq!(fy24.net_capital_gain_base, dec!(650));
    assert_eq!(fy24.carry_forward_loss_out_base, dec!(0));
    assert_eq!(fy24.event_count, 3);

    let fy25 = summaries.get("FY2025-26").expect("FY2025-26 present");
    assert_eq!(fy25.e10_amit_gains_base, dec!(400));
    assert_eq!(fy25.cgt_discount_amount_base, dec!(200));
    assert_eq!(fy25.net_capital_gain_base, dec!(200));
}

#[test]
fn replay_handles_fx_drp_split_amit_roc_merger_demerger_and_specific_lots() {
    let mut fx = FxTable::aud_default();
    fx.insert(d(2023, 1, 10), "USD", dec!(0.65));

    let events = vec![
        InvestmentEvent::Sell {
            id: "s1".into(),
            date: d(2024, 9, 15),
            symbol: "VAS".into(),
            platform: "CHESS".into(),
            units: dec!(5),
            unit_price: Money::aud(dec!(120)),
            fee: Money::aud(dec!(10)),
            method: None,
            specific_lots: vec![SpecificParcelAllocation {
                parcel_id: "VAS-2023-01-10-open1".into(),
                units: dec!(5),
            }],
            notes: String::new(),
        },
        InvestmentEvent::Open {
            id: "open1".into(),
            date: d(2023, 1, 10),
            symbol: "VAS".into(),
            platform: "CHESS".into(),
            units: dec!(10),
            unit_price: Money::new(dec!(65), "USD"),
            fee: Money::new(dec!(6.5), "USD"),
            notes: String::new(),
        },
        InvestmentEvent::Drp {
            id: "drp1".into(),
            date: d(2023, 7, 15),
            symbol: "VAS".into(),
            platform: "CHESS".into(),
            units: dec!(2),
            unit_price: Money::aud(dec!(95)),
            residual_cash_base: dec!(14.25),
            notes: String::new(),
        },
        InvestmentEvent::AmitCostBaseAdj {
            id: "amit1".into(),
            date: d(2024, 6, 30),
            symbol: "VAS".into(),
            per_unit_delta_base: dec!(-105),
            tax_year: Some("FY2023-24".into()),
            notes: String::new(),
        },
        InvestmentEvent::ReturnOfCapital {
            id: "roc1".into(),
            date: d(2024, 8, 1),
            symbol: "VAS".into(),
            per_unit_return_base: dec!(5),
            notes: String::new(),
        },
    ];

    let state = replay(&events, &fx, &EngineConfig::default()).expect("replay succeeds");
    assert_eq!(state.drp_residual_cash_base.get("VAS"), Some(&dec!(14.25)));

    let e10_events: Vec<&RealisedGainEvent> = state
        .realised_events
        .iter()
        .filter(|e| e.kind == RealisedGainKind::AmitZeroFloorE10)
        .collect();
    assert_eq!(e10_events.len(), 2);
    assert_eq!(e10_events[0].capital_gain_base, dec!(40));
    assert!(e10_events[0].discount_eligible);
    assert_eq!(e10_events[1].capital_gain_base, dec!(20));
    assert!(!e10_events[1].discount_eligible);

    let roc_events: Vec<&RealisedGainEvent> = state
        .realised_events
        .iter()
        .filter(|e| e.kind == RealisedGainKind::ReturnOfCapitalExcess)
        .collect();
    assert_eq!(roc_events.len(), 2);
    assert_eq!(roc_events[0].capital_gain_base, dec!(50));
    assert_eq!(roc_events[1].capital_gain_base, dec!(10));

    let disposal = state
        .realised_events
        .iter()
        .find(|e| e.kind == RealisedGainKind::Disposal)
        .expect("disposal present");
    assert_eq!(disposal.proceeds_base, dec!(590));
    assert_eq!(disposal.cost_base_base, dec!(0));
    assert_eq!(disposal.capital_gain_base, dec!(590));
    assert!(disposal.discount_eligible);
}

#[test]
fn merger_rollover_and_non_rollover_and_demerger() {
    let events = vec![
        buy("b1", d(2022, 1, 10), "OLD", dec!(100), dec!(10), dec!(0)),
        InvestmentEvent::MergerDelist {
            id: "m1".into(),
            date: d(2023, 6, 1),
            old_symbol: "OLD".into(),
            new_symbol: "NEW".into(),
            ratio_new_per_old: dec!(0.5),
            tax_rollover: true,
            cash_boot_per_old_base: dec!(2),
            notes: String::new(),
        },
        InvestmentEvent::Demerger {
            id: "dem1".into(),
            date: d(2024, 1, 15),
            parent_symbol: "NEW".into(),
            parent_cost_base_weight: dec!(0.7),
            children: vec![DemergerChild {
                symbol: "SPIN".into(),
                units_per_parent: dec!(1),
                cost_base_weight: dec!(0.3),
            }],
            notes: String::new(),
        },
    ];

    let state =
        replay(&events, &FxTable::aud_default(), &EngineConfig::default()).expect("replay ok");
    assert_eq!(state.open_parcels.len(), 2);
    let parent = state
        .open_parcels
        .iter()
        .find(|p| p.symbol == "NEW")
        .expect("parent");
    let child = state
        .open_parcels
        .iter()
        .find(|p| p.symbol == "SPIN")
        .expect("child");
    assert_eq!(parent.remaining_units, dec!(50));
    assert_eq!(parent.cost_base_base, dec!(700));
    assert_eq!(parent.acquired_date, d(2022, 1, 10));
    assert_eq!(child.remaining_units, dec!(50));
    assert_eq!(child.cost_base_base, dec!(300));
    assert_eq!(child.acquired_date, d(2022, 1, 10));

    let boot = state
        .realised_events
        .iter()
        .find(|e| e.kind == RealisedGainKind::MergerCashBoot)
        .expect("boot");
    assert_eq!(boot.capital_gain_base, dec!(200));
    assert!(boot.discount_eligible);

    let non_rollover_events = vec![
        buy("b2", d(2022, 1, 10), "AAA", dec!(10), dec!(5), dec!(0)),
        InvestmentEvent::MergerDelist {
            id: "m2".into(),
            date: d(2024, 2, 1),
            old_symbol: "AAA".into(),
            new_symbol: "BBB".into(),
            ratio_new_per_old: dec!(2),
            tax_rollover: false,
            cash_boot_per_old_base: dec!(8),
            notes: String::new(),
        },
    ];
    let state2 = replay(
        &non_rollover_events,
        &FxTable::aud_default(),
        &EngineConfig::default(),
    )
    .expect("non-rollover ok");
    assert_eq!(state2.open_parcels[0].symbol, "BBB");
    assert_eq!(state2.open_parcels[0].remaining_units, dec!(20));
    assert_eq!(state2.open_parcels[0].acquired_date, d(2024, 2, 1));
    assert_eq!(state2.open_parcels[0].cost_base_base, dec!(0));
    assert_eq!(state2.realised_events[0].capital_gain_base, dec!(30));
}

#[test]
fn min_cgt_beats_hifo_and_handles_loss_non_disc_fractional_optimum() {
    let events = vec![
        buy("loss", d(2024, 1, 1), "XYZ", dec!(1), dec!(105), dec!(0)),
        buy("long", d(2023, 1, 1), "XYZ", dec!(1), dec!(82), dec!(0)),
        buy("short", d(2024, 10, 1), "XYZ", dec!(1), dec!(90), dec!(0)),
    ];
    let state =
        replay(&events, &FxTable::aud_default(), &EngineConfig::default()).expect("replay ok");
    let snapshot = state.clone();

    let comp = simulate_what_if_sell(
        &state,
        &WhatIfSellRequest {
            symbol: "XYZ".into(),
            sell_date: d(2025, 3, 1),
            unit_price_base: dec!(100),
            fee_base: dec!(0),
            target_units: Some(dec!(2)),
            target_net_proceeds_base: None,
            marginal_tax_rate: dec!(0.47),
        },
        &EngineConfig::default(),
    )
    .expect("sim ok");

    assert_eq!(state, snapshot);
    let min_cgt = comp
        .comparisons
        .iter()
        .find(|c| c.method == ParcelMethod::MinCgt)
        .expect("min_cgt");
    let hifo = comp
        .comparisons
        .iter()
        .find(|c| c.method == ParcelMethod::Hifo)
        .expect("hifo");
    let fifo = comp
        .comparisons
        .iter()
        .find(|c| c.method == ParcelMethod::Fifo)
        .expect("fifo");

    assert_eq!(min_cgt.net_taxable_gain_base, dec!(4.5));
    assert_eq!(hifo.net_taxable_gain_base, dec!(5));
    assert!(min_cgt.estimated_tax_base < hifo.estimated_tax_base);
    assert!(min_cgt.estimated_tax_base <= fifo.estimated_tax_base);
    assert_eq!(comp.best_method, ParcelMethod::MinCgt);
    assert_eq!(
        comp.tax_saved_vs_fifo_base,
        fifo.estimated_tax_base - min_cgt.estimated_tax_base
    );

    let comp_by_net = simulate_what_if_sell(
        &state,
        &WhatIfSellRequest {
            symbol: "XYZ".into(),
            sell_date: d(2025, 3, 1),
            unit_price_base: dec!(100),
            fee_base: dec!(10),
            target_units: None,
            target_net_proceeds_base: Some(dec!(190)),
            marginal_tax_rate: dec!(0.32),
        },
        &EngineConfig::default(),
    )
    .expect("sim by net ok");
    assert_eq!(comp_by_net.comparisons[0].units_sold, dec!(2));
    assert_eq!(comp_by_net.comparisons[0].net_proceeds_base, dec!(190));
}

#[test]
fn validation_errors_returned_cleanly() {
    let fx = FxTable::aud_default();
    let cfg = EngineConfig::default();

    let bad_demerger = vec![
        buy("b1", d(2023, 1, 1), "BHP", dec!(10), dec!(40), dec!(0)),
        InvestmentEvent::Demerger {
            id: "d1".into(),
            date: d(2024, 1, 1),
            parent_symbol: "BHP".into(),
            parent_cost_base_weight: dec!(0.6),
            children: vec![DemergerChild {
                symbol: "WDS".into(),
                units_per_parent: dec!(1),
                cost_base_weight: dec!(0.5),
            }],
            notes: String::new(),
        },
    ];
    assert!(matches!(
        replay(&bad_demerger, &fx, &cfg),
        Err(LotkitError::InvalidDemergerWeights { .. })
    ));

    let bad_split = vec![
        buy("b1", d(2023, 1, 1), "BHP", dec!(10), dec!(40), dec!(0)),
        InvestmentEvent::Split {
            id: "sp1".into(),
            date: d(2024, 1, 1),
            symbol: "BHP".into(),
            numerator: dec!(0),
            denominator: dec!(1),
            notes: String::new(),
        },
    ];
    assert!(matches!(
        replay(&bad_split, &fx, &cfg),
        Err(LotkitError::InvalidSplitRatio { .. })
    ));

    let global_cfg = EngineConfig {
        jurisdiction: Jurisdiction::GlobalRoc,
        ..EngineConfig::default()
    };
    let global_events = vec![
        buy("b1", d(2022, 1, 1), "AAPL", dec!(10), dec!(100), dec!(0)),
        InvestmentEvent::Sell {
            id: "s1".into(),
            date: d(2024, 6, 1),
            symbol: "AAPL".into(),
            platform: "CHESS".into(),
            units: dec!(10),
            unit_price: Money::aud(dec!(150)),
            fee: Money::aud(dec!(0)),
            method: None,
            specific_lots: vec![],
            notes: String::new(),
        },
    ];
    let st = replay(&global_events, &fx, &global_cfg).expect("global replay ok");
    assert!(!st.realised_events[0].discount_eligible);
    assert_eq!(
        st.fy_summaries["FY2023-24"].net_capital_gain_base,
        dec!(500)
    );
}

proptest! {
    #[test]
    fn prop_split_conserves_cost_base(
        units in 1i64..10_000,
        price_cents in 100i64..100_000,
        fee_cents in 0i64..5_000,
        num in 1i64..20,
        den in 1i64..20,
    ) {
        let u = Decimal::from(units);
        let p = Decimal::new(price_cents, 2);
        let f = Decimal::new(fee_cents, 2);
        let expected_cb = u * p + f;
        let events = vec![
            buy("b1", d(2023, 1, 1), "VAS", u, p, f),
            InvestmentEvent::Split {
                id: "sp1".into(),
                date: d(2024, 1, 1),
                symbol: "VAS".into(),
                numerator: Decimal::from(num),
                denominator: Decimal::from(den),
                notes: String::new(),
            },
        ];
        let state = replay(&events, &FxTable::aud_default(), &EngineConfig::default())
            .expect("valid split");
        prop_assert_eq!(state.open_parcels.len(), 1);
        prop_assert_eq!(state.open_parcels[0].cost_base_base, expected_cb);
        prop_assert_eq!(
            state.open_parcels[0].remaining_units,
            (u * Decimal::from(num)) / Decimal::from(den)
        );
    }

    #[test]
    fn prop_demerger_conserves_cost_base(
        units in 1i64..5_000,
        price_cents in 100i64..100_000,
        w_parent_bps in 0i64..=10_000,
        w_child1_frac in 0i64..=10_000,
    ) {
        let rem = 10_000 - w_parent_bps;
        let w_child1_bps = (rem * w_child1_frac) / 10_000;
        let w_child2_bps = rem - w_child1_bps;

        let u = Decimal::from(units);
        let p = Decimal::new(price_cents, 2);
        let orig_cb = u * p;

        let events = vec![
            buy("b1", d(2022, 6, 1), "PAR", u, p, dec!(0)),
            InvestmentEvent::Demerger {
                id: "dem1".into(),
                date: d(2024, 6, 1),
                parent_symbol: "PAR".into(),
                parent_cost_base_weight: Decimal::new(w_parent_bps, 4),
                children: vec![
                    DemergerChild {
                        symbol: "CH1".into(),
                        units_per_parent: dec!(1),
                        cost_base_weight: Decimal::new(w_child1_bps, 4),
                    },
                    DemergerChild {
                        symbol: "CH2".into(),
                        units_per_parent: dec!(2),
                        cost_base_weight: Decimal::new(w_child2_bps, 4),
                    },
                ],
                notes: String::new(),
            },
        ];

        let state = replay(&events, &FxTable::aud_default(), &EngineConfig::default())
            .expect("valid demerger");
        let total_cb: Decimal = state.open_parcels.iter().map(|p| p.cost_base_base).sum();
        prop_assert_eq!(total_cb, orig_cb);
        for parcel in &state.open_parcels {
            prop_assert_eq!(parcel.acquired_date, d(2022, 6, 1));
        }
    }

    #[test]
    fn prop_amit_e10_zero_floor_conservation(
        units in 1i64..1_000,
        price_cents in 100i64..50_000,
        delta1_cents in -80_000i64..20_000,
        delta2_cents in -80_000i64..20_000,
    ) {
        let u = Decimal::from(units);
        let p = Decimal::new(price_cents, 2);
        let d1 = Decimal::new(delta1_cents, 2);
        let d2 = Decimal::new(delta2_cents, 2);
        let initial_cb = u * p;

        let events = vec![
            buy("b1", d(2022, 1, 1), "VAS", u, p, dec!(0)),
            InvestmentEvent::AmitCostBaseAdj {
                id: "a1".into(),
                date: d(2023, 6, 30),
                symbol: "VAS".into(),
                per_unit_delta_base: d1,
                tax_year: None,
                notes: String::new(),
            },
            InvestmentEvent::AmitCostBaseAdj {
                id: "a2".into(),
                date: d(2024, 6, 30),
                symbol: "VAS".into(),
                per_unit_delta_base: d2,
                tax_year: None,
                notes: String::new(),
            },
        ];

        let state = replay(&events, &FxTable::aud_default(), &EngineConfig::default())
            .expect("valid amit");
        let parcel = &state.open_parcels[0];
        prop_assert!(parcel.cost_base_base >= Decimal::ZERO);
        let e10_sum: Decimal = state
            .realised_events
            .iter()
            .filter(|e| e.kind == RealisedGainKind::AmitZeroFloorE10)
            .map(|e| e.capital_gain_base)
            .sum();
        prop_assert!(e10_sum >= Decimal::ZERO);
        prop_assert_eq!(parcel.cost_base_base - e10_sum, initial_cb + u * (d1 + d2));
    }

    #[test]
    fn prop_ato_loss_ordering_and_conservation(
        disc_gain_cents in 0i64..100_000,
        non_disc_gain_cents in 0i64..100_000,
        loss_cents in 0i64..150_000,
        cf_in_cents in 0i64..100_000,
    ) {
        let mut events = Vec::new();
        if disc_gain_cents > 0 {
            events.push(RealisedGainEvent {
                event_id: "g_d".into(),
                parcel_id: "p1".into(),
                symbol: "VAS".into(),
                kind: RealisedGainKind::Disposal,
                acquired_date: d(2022, 1, 1),
                disposal_date: d(2024, 8, 1),
                financial_year: "FY2024-25".into(),
                units: dec!(1),
                proceeds_base: Decimal::new(disc_gain_cents, 2),
                cost_base_base: dec!(0),
                capital_gain_base: Decimal::new(disc_gain_cents, 2),
                discount_eligible: true,
            });
        }
        if non_disc_gain_cents > 0 {
            events.push(RealisedGainEvent {
                event_id: "g_nd".into(),
                parcel_id: "p2".into(),
                symbol: "VAS".into(),
                kind: RealisedGainKind::Disposal,
                acquired_date: d(2024, 5, 1),
                disposal_date: d(2024, 8, 1),
                financial_year: "FY2024-25".into(),
                units: dec!(1),
                proceeds_base: Decimal::new(non_disc_gain_cents, 2),
                cost_base_base: dec!(0),
                capital_gain_base: Decimal::new(non_disc_gain_cents, 2),
                discount_eligible: false,
            });
        }
        if loss_cents > 0 {
            events.push(RealisedGainEvent {
                event_id: "l1".into(),
                parcel_id: "p3".into(),
                symbol: "BHP".into(),
                kind: RealisedGainKind::Disposal,
                acquired_date: d(2022, 1, 1),
                disposal_date: d(2024, 9, 1),
                financial_year: "FY2024-25".into(),
                units: dec!(1),
                proceeds_base: dec!(0),
                cost_base_base: Decimal::new(loss_cents, 2),
                capital_gain_base: -Decimal::new(loss_cents, 2),
                discount_eligible: true,
            });
        }
        if events.is_empty() {
            return Ok(());
        }

        let cf_in = Decimal::new(cf_in_cents, 2);
        let cfg = EngineConfig {
            carry_forward_loss_base: cf_in,
            ..EngineConfig::default()
        };
        let summaries = summarize_financial_years(&events, &cfg);
        let fy = &summaries["FY2024-25"];

        prop_assert_eq!(
            fy.gross_capital_losses_base + cf_in,
            fy.losses_offset_against_non_discountable_base
                + fy.losses_offset_against_discountable_base
                + fy.carry_forward_loss_out_base
        );
        if fy.losses_offset_against_discountable_base > Decimal::ZERO {
            prop_assert_eq!(
                fy.losses_offset_against_non_discountable_base,
                fy.gross_non_discountable_gains_base
            );
        }
        let rem_nd = fy.gross_non_discountable_gains_base
            - fy.losses_offset_against_non_discountable_base;
        let rem_d =
            fy.gross_discountable_gains_base - fy.losses_offset_against_discountable_base;
        prop_assert_eq!(fy.cgt_discount_amount_base, rem_d * cfg.discount_rate);
        prop_assert_eq!(
            fy.net_capital_gain_base,
            rem_nd + (rem_d - fy.cgt_discount_amount_base)
        );
        prop_assert!(fy.net_capital_gain_base >= Decimal::ZERO);
        prop_assert!(fy.carry_forward_loss_out_base >= Decimal::ZERO);
    }

    #[test]
    fn prop_min_cgt_never_worse_than_fifo_lifo_hifo(
        lots in prop::collection::vec((1i64..500, 1000i64..20_000, any::<bool>()), 2..10),
        sell_price_cents in 1000i64..20_000,
        fee_cents in 0i64..2000,
        sell_fraction_pct in 1i64..=100,
    ) {
        let mut events = Vec::new();
        let mut total_units = Decimal::ZERO;
        for (idx, (u_raw, price_cents, is_long_term)) in lots.into_iter().enumerate() {
            let acq_date = if is_long_term {
                d(2023, 1, 1) + chrono::Duration::days(idx as i64 * 10)
            } else {
                d(2024, 9, 1) + chrono::Duration::days(idx as i64 * 10)
            };
            let u = Decimal::from(u_raw);
            total_units += u;
            events.push(buy(
                &format!("lot{idx}"),
                acq_date,
                "VAS",
                u,
                Decimal::new(price_cents, 2),
                dec!(0),
            ));
        }

        let sell_units = ((total_units * Decimal::from(sell_fraction_pct)) / dec!(100))
            .round_dp(4)
            .max(dec!(0.0001))
            .min(total_units);

        let cfg = EngineConfig::default();
        let state = replay(&events, &FxTable::aud_default(), &cfg).expect("replay ok");
        let comp = simulate_what_if_sell(
            &state,
            &WhatIfSellRequest {
                symbol: "VAS".into(),
                sell_date: d(2025, 4, 1),
                unit_price_base: Decimal::new(sell_price_cents, 2),
                fee_base: Decimal::new(fee_cents, 2),
                target_units: Some(sell_units),
                target_net_proceeds_base: None,
                marginal_tax_rate: dec!(0.47),
            },
            &cfg,
        )
        .expect("sim ok");

        let min_cgt = comp
            .comparisons
            .iter()
            .find(|c| c.method == ParcelMethod::MinCgt)
            .expect("min_cgt");
        for other in &comp.comparisons {
            prop_assert!(
                min_cgt.estimated_tax_base <= other.estimated_tax_base,
                "MinCgt tax {} exceeded {:?} tax {}",
                min_cgt.estimated_tax_base,
                other.method,
                other.estimated_tax_base
            );
            prop_assert!(
                min_cgt.net_taxable_gain_base <= other.net_taxable_gain_base,
                "MinCgt net taxable {} exceeded {:?} net taxable {}",
                min_cgt.net_taxable_gain_base,
                other.method,
                other.net_taxable_gain_base
            );
        }
        prop_assert!(comp.tax_saved_vs_fifo_base >= Decimal::ZERO);
    }
}
