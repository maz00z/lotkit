use lotkit_core::types::{PortfolioState, WhatIfSellComparison};
use std::collections::BTreeMap;

pub(crate) struct Redactor {
    symbols: BTreeMap<String, String>,
    platforms: BTreeMap<String, String>,
    parcels: BTreeMap<String, String>,
    events: BTreeMap<String, String>,
}

impl Redactor {
    pub(crate) fn new() -> Self {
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

    pub(crate) fn redact_state(&mut self, state: &PortfolioState) -> PortfolioState {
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

    pub(crate) fn redact_what_if(&mut self, cmp: &WhatIfSellComparison) -> WhatIfSellComparison {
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use lotkit_core::types::{EngineConfig, FxTable, InvestmentEvent, Money};
    use rust_decimal::Decimal;

    #[test]
    fn redacts_symbols_platforms_and_parcel_ids_while_preserving_math() {
        let events = vec![InvestmentEvent::Buy {
            id: "buy-spus-1".to_string(),
            date: NaiveDate::from_ymd_opt(2025, 1, 10).expect("valid date"),
            symbol: "SPUS".to_string(),
            platform: "Stake Wall St".to_string(),
            units: Decimal::from(10),
            unit_price: Money::aud(Decimal::from(50)),
            fee: Money::aud(Decimal::from(3)),
            notes: "personal note".to_string(),
        }];
        let state = lotkit_core::replay(&events, &FxTable::aud_default(), &EngineConfig::default())
            .expect("replay");
        let mut redactor = Redactor::new();
        let redacted = redactor.redact_state(&state);
        let json = serde_json::to_string(&redacted).expect("serialize");
        assert!(!json.contains("SPUS"));
        assert!(!json.contains("Stake Wall St"));
        assert!(!json.contains("buy-spus-1"));
        assert!(json.contains("ASSET_01"));
        assert!(json.contains("PLATFORM_01"));
        assert!(json.contains("LOT_001"));
        assert_eq!(redacted.open_parcels[0].cost_base_base, Decimal::from(503));
    }
}
