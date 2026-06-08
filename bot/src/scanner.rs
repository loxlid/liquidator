//! Dry-run liquidation scanner.
//!
//! The scanner is the orchestration layer that ties `health.rs` and
//! `profit.rs` together over a batch of positions. It is deliberately
//! **network-free**: it takes a `Vec<Position>` (simulated in dry-run, fetched
//! from chain in a live build) and returns the subset that is both
//! *liquidatable* (health factor below the protocol rule) *and* *profitable*
//! (clears the operator's net-profit floor), ranked by net profit descending so
//! the keeper works the most lucrative targets first.
//!
//! Keeping this pure means the whole selection pipeline is unit-testable
//! without a node.

use crate::health::is_liquidatable;
use crate::profit::plan_liquidation;
use crate::types::{LiquidationPlan, LiquidatorConfig, Position};

/// Scans a batch of positions and returns the profitable liquidation plans,
/// ranked by net profit (highest first).
///
/// A position must clear *both* gates to make the cut:
///   1. `is_liquidatable` — health factor strictly below 1.0 (the protocol
///      rule), so the on-chain call would actually be accepted.
///   2. `plan.profitable` — net (post-gas) profit clears `min_profit_usd`.
pub fn scan(positions: &[Position], cfg: &LiquidatorConfig) -> Vec<LiquidationPlan> {
    let mut plans: Vec<LiquidationPlan> = positions
        .iter()
        .filter(|p| is_liquidatable(p))
        .map(|p| plan_liquidation(p, cfg))
        .filter(|plan| plan.profitable)
        .collect();

    // Rank by net profit, highest first. `total_cmp` keeps NaN-safe ordering.
    plans.sort_by(|a, b| {
        b.net_profit_after_gas
            .total_cmp(&a.net_profit_after_gas)
    });

    plans
}

/// Total net profit the keeper would capture if it executed every plan in the
/// (already-filtered) batch. Handy for dry-run summaries.
pub fn total_net_profit(plans: &[LiquidationPlan]) -> f64 {
    plans.iter().map(|p| p.net_profit_after_gas).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An underwater position whose debt is large enough to be profitable.
    fn underwater(borrower: &str, debt: f64) -> Position {
        Position {
            borrower: borrower.to_string(),
            // Risk-adjusted collateral below debt -> HF < 1.0.
            collateral_value: debt * 0.9,
            debt_value: debt,
            liquidation_threshold: 0.825,
            close_factor: 0.5,
            liquidation_bonus: 0.08,
        }
    }

    #[test]
    fn healthy_positions_are_skipped() {
        let healthy = Position::sample("0xhealthy"); // HF ~1.547
        let plans = scan(&[healthy], &LiquidatorConfig::sample());
        assert!(plans.is_empty());
    }

    #[test]
    fn tiny_underwater_position_is_filtered_for_profit() {
        // Underwater but too small: $300 debt -> $150 repay -> $12 bonus,
        // under the $20.25 gas cost, so it never makes the cut.
        let tiny = underwater("0xtiny", 300.0);
        assert!(is_liquidatable(&tiny));
        let plans = scan(&[tiny], &LiquidatorConfig::sample());
        assert!(plans.is_empty());
    }

    #[test]
    fn profitable_positions_are_returned_ranked() {
        let positions = vec![
            Position::sample("0xhealthy"),     // skipped: healthy
            underwater("0xsmall", 6_000.0),    // profitable, smaller
            underwater("0xbig", 40_000.0),     // profitable, biggest
            underwater("0xmid", 20_000.0),     // profitable, middle
            underwater("0xdust", 300.0),       // filtered: unprofitable
        ];
        let plans = scan(&positions, &LiquidatorConfig::sample());

        assert_eq!(plans.len(), 3);
        // Ranked by net profit descending.
        assert_eq!(plans[0].borrower, "0xbig");
        assert_eq!(plans[1].borrower, "0xmid");
        assert_eq!(plans[2].borrower, "0xsmall");
        assert!(plans[0].net_profit_after_gas > plans[1].net_profit_after_gas);
        assert!(plans[1].net_profit_after_gas > plans[2].net_profit_after_gas);
    }

    #[test]
    fn total_net_profit_sums_the_batch() {
        let positions = vec![
            underwater("0xa", 20_000.0),
            underwater("0xb", 30_000.0),
        ];
        let plans = scan(&positions, &LiquidatorConfig::sample());
        let total = total_net_profit(&plans);
        let expected: f64 = plans.iter().map(|p| p.net_profit_after_gas).sum();
        assert_eq!(plans.len(), 2);
        assert!((total - expected).abs() < 1e-9);
        assert!(total > 0.0);
    }
}
