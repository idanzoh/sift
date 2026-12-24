//! Position P/L math, currency-grouped portfolio totals and the shared formatting rules for
//! watchlist/portfolio rows and cards. All arithmetic stays raw here; formatting rounds only
//! for display. Mirrored by `src/lib/stock.ts` for the overlay card.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::quote::{format_grouped, money_symbol, round_n, Quote};
use crate::store::Position;

#[derive(Debug, Clone, PartialEq)]
pub struct PositionMetrics {
    pub symbol: String,
    pub shares: f64,
    pub avg_cost: f64,
    pub note: Option<String>,
    /// Quote currency when priced, otherwise the currency remembered when the position was saved.
    pub currency: String,
    pub quote: Option<Quote>,
    pub cost_basis: f64,
    pub market_value: Option<f64>,
    pub total_pl: Option<f64>,
    pub total_pl_percent: Option<f64>,
    pub day_pl: Option<f64>,
    pub day_pl_percent: Option<f64>,
    /// Shares × previous close for the day-percent denominator; `None` without a quote.
    pub previous_value: Option<f64>,
    pub stale: bool,
}

impl PositionMetrics {
    /// market value = shares × price; cost = shares × avg cost;
    /// total P/L = value − cost; day P/L = shares × day change.
    pub fn from_position(position: &Position, quote: Option<&Quote>) -> Self {
        let shares = position.shares;
        let avg_cost = position.avg_cost;
        let cost_basis = shares * avg_cost;
        let currency = quote
            .map(|q| q.currency.clone())
            .or_else(|| position.currency.clone())
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let market_value = quote.map(|q| shares * q.price);
        let total_pl = market_value.map(|value| value - cost_basis);
        let total_pl_percent = total_pl.map(|pl| if cost_basis > 0.0 { pl / cost_basis * 100.0 } else { 0.0 });
        let day_pl = quote.map(|q| shares * q.change);
        let previous_value = quote.and_then(|q| q.previous_close.map(|prev| shares * prev));
        let day_pl_percent = match (day_pl, previous_value) {
            (Some(day), Some(prev)) if prev > 0.0 => Some(day / prev * 100.0),
            (_, _) => quote.map(|q| q.change_percent),
        };
        Self {
            symbol: position.symbol.clone(),
            shares,
            avg_cost,
            note: position.note.clone(),
            currency,
            quote: quote.cloned(),
            cost_basis,
            market_value,
            total_pl,
            total_pl_percent,
            day_pl,
            day_pl_percent,
            previous_value: previous_value.or_else(|| quote.map(|q| shares * q.price)),
            stale: quote.is_some_and(|q| q.stale),
        }
    }

    pub fn priced(&self) -> bool {
        self.market_value.is_some()
    }

    /// Subtitle for a `$portfolio` row: shares, market value, total P/L ($ and %) and day P/L.
    pub fn row_subtitle(&self) -> String {
        match (self.market_value, self.total_pl, self.day_pl) {
            (Some(value), Some(pl), Some(day)) => {
                let pl_pct = self.total_pl_percent.unwrap_or(0.0);
                let day_pct = self.day_pl_percent.unwrap_or(0.0);
                let mut text = format!(
                    "{} sh · {} · P/L {} ({}) · Day {} ({})",
                    format_shares(self.shares),
                    format_money_fixed(value, &self.currency, 2),
                    format_signed_money(pl, &self.currency),
                    format_signed_percent(pl_pct),
                    format_signed_money(day, &self.currency),
                    format_signed_percent(day_pct),
                );
                if self.stale {
                    text.push_str(" · cached");
                }
                text
            }
            _ => format!(
                "{} sh · avg {} · quote unavailable",
                format_shares(self.shares),
                format_avg_cost(self.avg_cost, &self.currency)
            ),
        }
    }

    /// Raw numeric metadata consumed by `src/lib/stock.ts` (kept as strings in the result model).
    pub fn metadata(&self) -> Vec<(String, String)> {
        let mut pairs: Vec<(String, String)> = vec![
            ("position".into(), "true".into()),
            ("positionSymbol".into(), self.symbol.clone()),
            ("positionShares".into(), format!("{}", self.shares)),
            ("positionAvgCost".into(), format!("{}", self.avg_cost)),
            ("positionCostBasis".into(), format!("{}", self.cost_basis)),
            ("positionCurrency".into(), self.currency.clone()),
            ("positionPriced".into(), self.priced().to_string()),
            ("positionStale".into(), self.stale.to_string()),
        ];
        if let Some(note) = self.note.as_deref().filter(|n| !n.is_empty()) {
            pairs.push(("positionNote".into(), note.to_string()));
        }
        if let Some(value) = self.market_value {
            pairs.push(("positionMarketValue".into(), format!("{value}")));
        }
        if let Some(value) = self.total_pl {
            pairs.push(("positionTotalPl".into(), format!("{value}")));
        }
        if let Some(value) = self.total_pl_percent {
            pairs.push(("positionTotalPlPercent".into(), format!("{value}")));
        }
        if let Some(value) = self.day_pl {
            pairs.push(("positionDayPl".into(), format!("{value}")));
        }
        if let Some(value) = self.day_pl_percent {
            pairs.push(("positionDayPlPercent".into(), format!("{value}")));
        }
        pairs
    }
}

/// Totals for one currency. Totals never mix currencies; unpriced positions are counted and
/// their cost basis is reported separately (`cost_basis_all`) rather than folded into P/L.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GroupTotals {
    pub currency: String,
    pub label: String,
    pub position_count: usize,
    pub priced_count: usize,
    pub unpriced_count: usize,
    /// True when any priced position in this group used a stale cached quote.
    #[serde(default)]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_basis: Option<f64>,
    pub cost_basis_all: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_pl: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_pl_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_pl: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_pl_percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSummary {
    pub group_count: usize,
    pub position_count: usize,
    pub priced_count: usize,
    pub unpriced_count: usize,
    pub multi_currency: bool,
    #[serde(default)]
    pub groups: Vec<GroupTotals>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

pub fn build_summary(metrics: &[PositionMetrics], diagnostic: Option<String>) -> PortfolioSummary {
    let mut by_currency: BTreeMap<String, Vec<&PositionMetrics>> = BTreeMap::new();
    for metric in metrics {
        by_currency.entry(metric.currency.clone()).or_default().push(metric);
    }
    let mut keys: Vec<String> = by_currency.keys().cloned().collect();
    keys.sort_by(|a, b| match (a.is_empty(), b.is_empty()) {
        (true, true) => std::cmp::Ordering::Equal,
        (true, false) => std::cmp::Ordering::Greater,
        (false, true) => std::cmp::Ordering::Less,
        (false, false) => a.cmp(b),
    });

    let groups: Vec<GroupTotals> = keys
        .into_iter()
        .map(|currency| {
            let positions = &by_currency[&currency];
            let priced: Vec<&&PositionMetrics> = positions.iter().filter(|m| m.priced()).collect();
            let position_count = positions.len();
            let priced_count = priced.len();
            let unpriced_count = position_count - priced_count;
            let cost_basis_all: f64 = positions.iter().map(|m| m.cost_basis).sum();
            let mut group = GroupTotals {
                label: if currency.is_empty() { "Currency unknown".into() } else { currency.clone() },
                currency: currency.clone(),
                position_count,
                priced_count,
                unpriced_count,
                stale: false,
                cost_basis: None,
                cost_basis_all,
                market_value: None,
                total_pl: None,
                total_pl_percent: None,
                day_pl: None,
                day_pl_percent: None,
            };
            if !priced.is_empty() {
                let cost_basis: f64 = priced.iter().map(|m| m.cost_basis).sum();
                let market_value: f64 = priced.iter().filter_map(|m| m.market_value).sum();
                let total_pl = market_value - cost_basis;
                let day_pl: f64 = priced.iter().filter_map(|m| m.day_pl).sum();
                let previous_value: f64 = priced.iter().filter_map(|m| m.previous_value).sum();
                let total_pl_percent = if cost_basis > 0.0 { Some(total_pl / cost_basis * 100.0) } else { None };
                let day_pl_percent = if previous_value > 0.0 { Some(day_pl / previous_value * 100.0) } else { None };
                group.cost_basis = Some(cost_basis);
                group.market_value = Some(market_value);
                group.total_pl = Some(total_pl);
                group.total_pl_percent = total_pl_percent;
                group.day_pl = Some(day_pl);
                group.day_pl_percent = day_pl_percent;
                group.stale = priced.iter().any(|m| m.stale);
            }
            group
        })
        .collect();

    let position_count = groups.iter().map(|g| g.position_count).sum();
    let priced_count = groups.iter().map(|g| g.priced_count).sum();
    let unpriced_count = groups.iter().map(|g| g.unpriced_count).sum();
    PortfolioSummary {
        group_count: groups.len(),
        position_count,
        priced_count,
        unpriced_count,
        multi_currency: groups.len() > 1,
        groups,
        diagnostic,
    }
}

/// Headline row title + subtitle for a `$portfolio` summary item.
pub fn summary_headline(summary: &PortfolioSummary) -> (String, String) {
    if summary.position_count == 0 {
        return (
            "Portfolio · No positions".into(),
            "Add a position with $pos NVDA 10 @ 120.50 or the Add Position button".into(),
        );
    }
    if !summary.multi_currency {
        let group = &summary.groups[0];
        if group.priced_count == 0 {
            let title = format!("Portfolio · Cost basis {}", format_money_fixed(group.cost_basis_all, &group.currency, 2));
            let sub = format!(
                "{} position{} · quotes unavailable",
                summary.position_count,
                if summary.position_count == 1 { "" } else { "s" }
            );
            return (title, sub);
        }
        let value = group.market_value.unwrap_or(0.0);
        let pl = group.total_pl.unwrap_or(0.0);
        let pl_pct = group.total_pl_percent.unwrap_or(0.0);
        let day = group.day_pl.unwrap_or(0.0);
        let day_pct = group.day_pl_percent.unwrap_or(0.0);
        let mut subtitle = format!(
            "{} position{} · Total P/L {} ({}) · Day {} ({})",
            summary.position_count,
            if summary.position_count == 1 { "" } else { "s" },
            format_signed_money(pl, &group.currency),
            format_signed_percent(pl_pct),
            format_signed_money(day, &group.currency),
            format_signed_percent(day_pct),
        );
        if summary.unpriced_count > 0 {
            subtitle.push_str(&format!(" · {} unpriced", summary.unpriced_count));
        }
        return (format!("Portfolio · {}", format_money_fixed(value, &group.currency, 2)), subtitle);
    }
    let subtitle = format!(
        "{} positions across {} currencies · grouped by currency{}",
        summary.position_count,
        summary.group_count,
        if summary.unpriced_count > 0 {
            format!(" · {} unpriced", summary.unpriced_count)
        } else {
            String::new()
        }
    );
    (format!("Portfolio · {} currencies", summary.group_count), subtitle)
}

// --- Formatting (mirrored in src/lib/stock.ts) ------------------------------------------------

/// `10`, `1.25`, `0.125` — up to four decimals, trailing zeros trimmed, thousands grouped.
pub fn format_shares(shares: f64) -> String {
    if !shares.is_finite() {
        return "—".into();
    }
    let mut decimals = 0usize;
    while decimals < 4 {
        let rounded = round_n(shares, decimals as i32);
        if (rounded - shares).abs() <= 1e-9 * shares.abs().max(1.0) {
            break;
        }
        decimals += 1;
    }
    format_grouped(shares, decimals)
}

/// Fixed-decimal money: `$1,234.50`, `€187.48`, `1,234.50 CHF`, or a bare number with no currency.
pub fn format_money_fixed(value: f64, currency: &str, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let number = format_grouped(value, decimals);
    let code = currency.trim().to_ascii_uppercase();
    match money_symbol(&code) {
        Some(symbol) => format!("{sign}{symbol}{number}"),
        None if code.is_empty() => format!("{sign}{number}"),
        None => format!("{sign}{number} {code}"),
    }
}

/// `+$24.50`, `-$12.30`, `$0.00` (sign decided on the displayed 2-decimal value).
pub fn format_signed_money(value: f64, currency: &str) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let rounded = round_n(value, 2);
    if rounded > 0.0 {
        format!("+{}", format_money_fixed(rounded, currency, 2))
    } else if rounded < 0.0 {
        format_money_fixed(rounded, currency, 2)
    } else {
        format_money_fixed(0.0, currency, 2)
    }
}

/// `+2.03%`, `-1.41%`, `0.00%` (rounds to two decimals first).
pub fn format_signed_percent(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let rounded = round_n(value, 2);
    if rounded > 0.0 {
        format!("+{}%", format_grouped(rounded, 2))
    } else if rounded < 0.0 {
        format!("-{}%", format_grouped(rounded, 2))
    } else {
        "0.00%".into()
    }
}

pub fn format_avg_cost(avg_cost: f64, currency: &str) -> String {
    let decimals = if avg_cost != 0.0 && avg_cost.abs() < 1.0 { 4 } else { 2 };
    format_money_fixed(avg_cost, currency, decimals)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(symbol: &str, currency: &str, price: f64, change: f64, prev: f64) -> Quote {
        Quote {
            symbol: symbol.into(),
            name: None,
            exchange: None,
            currency: currency.into(),
            price,
            change,
            change_percent: round_n(change / prev * 100.0, 2),
            previous_close: Some(prev),
            day_high: None,
            day_low: None,
            fifty_two_week_high: None,
            fifty_two_week_low: None,
            volume: None,
            market_cap: None,
            sparkline: Vec::new(),
            updated_at: None,
            stale: false,
            source: "Yahoo Finance".into(),
            url: None,
        }
    }

    fn position(symbol: &str, shares: f64, avg_cost: f64, currency: Option<&str>) -> Position {
        Position {
            symbol: symbol.into(),
            shares,
            avg_cost,
            note: None,
            currency: currency.map(str::to_string),
            updated_at: 1,
        }
    }

    #[test]
    fn p_l_math_for_fractional_gain_and_loss() {
        let gain = PositionMetrics::from_position(
            &position("NVDA", 10.5, 120.0, None),
            Some(&quote("NVDA", "USD", 134.93, 2.31, 132.62)),
        );
        assert_eq!(gain.cost_basis, 1260.0);
        assert!((gain.market_value.unwrap() - 1416.765).abs() < 1e-9);
        assert!((gain.total_pl.unwrap() - 156.765).abs() < 1e-9);
        assert!((gain.total_pl_percent.unwrap() - 156.765 / 1260.0 * 100.0).abs() < 1e-9);
        assert!((gain.day_pl.unwrap() - 10.5 * 2.31).abs() < 1e-9);
        assert!((gain.day_pl_percent.unwrap() - 2.31 / 132.62 * 100.0).abs() < 1e-9);
        assert_eq!(gain.currency, "USD");
        assert!(!gain.stale);

        let loss = PositionMetrics::from_position(
            &position("SAP.DE", 3.0, 200.0, Some("EUR")),
            Some(&quote("SAP.DE", "EUR", 187.48, -2.68, 190.16)),
        );
        assert_eq!(loss.currency, "EUR");
        assert_eq!(loss.cost_basis, 600.0);
        assert!((loss.market_value.unwrap() - 562.44).abs() < 1e-9);
        assert!((loss.total_pl.unwrap() - -37.56).abs() < 1e-9);
        assert!((loss.day_pl.unwrap() - -8.04).abs() < 1e-9);
    }

    #[test]
    fn unpriced_position_keeps_cost_basis_but_no_fabricated_value() {
        let m = PositionMetrics::from_position(&position("ZZZZ", 4.0, 25.0, Some("USD")), None);
        assert!(!m.priced());
        assert_eq!(m.cost_basis, 100.0);
        assert_eq!(m.market_value, None);
        assert_eq!(m.total_pl, None);
        assert_eq!(m.day_pl, None);
        assert_eq!(m.currency, "USD");
        assert_eq!(m.row_subtitle(), "4 sh · avg $25.00 · quote unavailable");
    }

    #[test]
    fn summary_groups_by_currency_and_never_sums_across_them() {
        let usd1 = PositionMetrics::from_position(
            &position("NVDA", 2.0, 100.0, None),
            Some(&quote("NVDA", "USD", 110.0, 2.0, 108.0)),
        );
        let usd2 = PositionMetrics::from_position(
            &position("AAPL", 1.0, 200.0, None),
            Some(&quote("AAPL", "USD", 180.0, -1.0, 181.0)),
        );
        let eur = PositionMetrics::from_position(
            &position("SAP.DE", 5.0, 150.0, None),
            Some(&quote("SAP.DE", "EUR", 160.0, 1.0, 159.0)),
        );
        let unknown = PositionMetrics::from_position(&position("ZZZZ", 1.0, 10.0, None), None);
        let summary = build_summary(&[usd1, usd2, eur, unknown], None);
        assert_eq!(summary.position_count, 4);
        assert_eq!(summary.priced_count, 3);
        assert_eq!(summary.unpriced_count, 1);
        assert_eq!(summary.group_count, 3);
        assert!(summary.multi_currency);
        assert_eq!(summary.groups.iter().map(|g| g.currency.as_str()).collect::<Vec<_>>(), vec!["EUR", "USD", ""]);
        assert_eq!(summary.groups[2].label, "Currency unknown");

        let usd = &summary.groups[1];
        assert_eq!(usd.position_count, 2);
        assert_eq!(usd.priced_count, 2);
        assert_eq!(usd.cost_basis, Some(400.0));
        assert_eq!(usd.market_value, Some(400.0));
        assert_eq!(usd.total_pl, Some(0.0));
        assert_eq!(usd.day_pl, Some(3.0));

        let eur_group = &summary.groups[0];
        assert_eq!(eur_group.cost_basis, Some(750.0));
        assert_eq!(eur_group.market_value, Some(800.0));
        assert_eq!(eur_group.total_pl, Some(50.0));
        assert_eq!(eur_group.day_pl, Some(5.0));

        let unknown_group = &summary.groups[2];
        assert_eq!(unknown_group.priced_count, 0);
        assert_eq!(unknown_group.unpriced_count, 1);
        assert_eq!(unknown_group.cost_basis, None);
        assert_eq!(unknown_group.cost_basis_all, 10.0);
        assert_eq!(unknown_group.market_value, None);
        assert_eq!(unknown_group.total_pl, None);
    }

    #[test]
    fn summary_group_marks_stale_when_any_priced_quote_is_stale() {
        let fresh = PositionMetrics::from_position(
            &position("NVDA", 2.0, 100.0, None),
            Some(&quote("NVDA", "USD", 110.0, 2.0, 108.0)),
        );
        let mut stale_quote = quote("AAPL", "USD", 180.0, -1.0, 181.0);
        stale_quote.stale = true;
        let stale = PositionMetrics::from_position(&position("AAPL", 1.0, 200.0, None), Some(&stale_quote));
        let summary = build_summary(&[fresh, stale], None);
        assert!(summary.groups[0].stale);
    }

    #[test]
    fn unpriced_positions_are_excluded_from_p_l_and_counted() {
        let priced = PositionMetrics::from_position(
            &position("NVDA", 10.0, 100.0, None),
            Some(&quote("NVDA", "USD", 120.0, -2.0, 122.0)),
        );
        let unpriced = PositionMetrics::from_position(&position("ZZZZ", 5.0, 20.0, Some("USD")), None);
        let summary = build_summary(&[priced, unpriced], Some("positions.json had a bad entry".into()));
        assert_eq!(summary.group_count, 1);
        assert!(!summary.multi_currency);
        let group = &summary.groups[0];
        assert_eq!(group.position_count, 2);
        assert_eq!(group.priced_count, 1);
        assert_eq!(group.unpriced_count, 1);
        assert_eq!(group.cost_basis, Some(1000.0), "only priced cost basis feeds P/L");
        assert_eq!(group.cost_basis_all, 1100.0);
        assert_eq!(group.market_value, Some(1200.0));
        assert_eq!(group.total_pl, Some(200.0));
        assert_eq!(group.day_pl, Some(-20.0));
        assert_eq!(summary.diagnostic.as_deref(), Some("positions.json had a bad entry"));
    }

    #[test]
    fn summary_headlines_are_honest_about_currencies_and_empty_state() {
        let empty = build_summary(&[], None);
        let (title, sub) = summary_headline(&empty);
        assert_eq!(title, "Portfolio · No positions");
        assert!(sub.contains("$pos NVDA 10 @ 120.50"));

        let one = build_summary(
            &[PositionMetrics::from_position(
                &position("NVDA", 10.0, 100.0, None),
                Some(&quote("NVDA", "USD", 120.0, 2.0, 118.0)),
            )],
            None,
        );
        let (title, sub) = summary_headline(&one);
        assert_eq!(title, "Portfolio · $1,200.00");
        assert!(sub.contains("Total P/L +$200.00 (+20.00%)"), "{sub}");
        assert!(sub.contains("Day +$20.00 (+1.69%)"), "{sub}");

        let two = build_summary(
            &[
                PositionMetrics::from_position(
                    &position("NVDA", 10.0, 100.0, None),
                    Some(&quote("NVDA", "USD", 120.0, 2.0, 118.0)),
                ),
                PositionMetrics::from_position(
                    &position("SAP.DE", 1.0, 150.0, None),
                    Some(&quote("SAP.DE", "EUR", 160.0, 1.0, 159.0)),
                ),
            ],
            None,
        );
        let (title, sub) = summary_headline(&two);
        assert_eq!(title, "Portfolio · 2 currencies");
        assert!(sub.contains("grouped by currency"), "{sub}");
        assert!(!sub.contains('$'), "multi-currency headline never implies a summed total: {sub}");
    }

    #[test]
    fn formatting_rules_round_sensibly() {
        assert_eq!(format_shares(10.0), "10");
        assert_eq!(format_shares(1.25), "1.25");
        assert_eq!(format_shares(0.125), "0.125");
        assert_eq!(format_shares(1234.5), "1,234.5");
        assert_eq!(format_shares(10.123456), "10.1235");

        assert_eq!(format_money_fixed(1234.5, "USD", 2), "$1,234.50");
        assert_eq!(format_money_fixed(-12.3, "EUR", 2), "-€12.30");
        assert_eq!(format_money_fixed(1234.5, "CHF", 2), "1,234.50 CHF");
        assert_eq!(format_money_fixed(12.5, "", 2), "12.50");

        assert_eq!(format_signed_money(24.5, "USD"), "+$24.50");
        assert_eq!(format_signed_money(-12.3, "USD"), "-$12.30");
        assert_eq!(format_signed_money(0.0, "USD"), "$0.00");
        assert_eq!(format_signed_money(0.004, "USD"), "$0.00");
        assert_eq!(format_signed_money(-0.004, "USD"), "$0.00");
        assert_eq!(format_signed_money(17.465, "USD"), "+$17.47");

        assert_eq!(format_signed_percent(34.93), "+34.93%");
        assert_eq!(format_signed_percent(-4.6023), "-4.60%");
        assert_eq!(format_signed_percent(0.0), "0.00%");

        assert_eq!(format_avg_cost(120.5, "USD"), "$120.50");
        assert_eq!(format_avg_cost(0.25, "USD"), "$0.2500");
    }

    #[test]
    fn row_subtitle_includes_shares_value_pl_and_day() {
        let m = PositionMetrics::from_position(
            &position("NVDA", 10.0, 120.5, None),
            Some(&quote("NVDA", "USD", 134.93, 2.31, 132.62)),
        );
        let sub = m.row_subtitle();
        assert!(sub.starts_with("10 sh · $1,349.30 · P/L "), "{sub}");
        assert!(sub.contains("(+11.98%)"), "{sub}");
        assert!(sub.contains("Day +$23.10 (+1.74%)"), "{sub}");
    }

    #[test]
    fn metadata_round_trips_raw_numbers() {
        let m = PositionMetrics::from_position(
            &position("NVDA", 0.5, 100.0, None),
            Some(&quote("NVDA", "USD", 134.93, 2.31, 132.62)),
        );
        let pairs: std::collections::HashMap<_, _> = m.metadata().into_iter().collect();
        assert_eq!(pairs["position"], "true");
        assert_eq!(pairs["positionSymbol"], "NVDA");
        assert_eq!(pairs["positionShares"], "0.5");
        assert_eq!(pairs["positionAvgCost"], "100");
        assert_eq!(pairs["positionPriced"], "true");
        assert_eq!(pairs["positionCurrency"], "USD");
        let value: f64 = pairs["positionMarketValue"].parse().unwrap();
        assert!((value - 67.465).abs() < 1e-9);
        let pl: f64 = pairs["positionTotalPl"].parse().unwrap();
        assert!((pl - 17.465).abs() < 1e-9);
    }
}
