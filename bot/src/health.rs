//! Health-factor math for lending positions.
//!
//! Every function here is a *pure function* over a `Position`. Nothing touches
//! the network — the account data is assembled upstream by the scanner (in
//! dry-run, simulated). Keeping the logic pure makes it trivially unit-testable
//! and easy to audit, which matters when "is this account actually underwater?"
//! is the question that gates whether the keeper spends gas at all.
//!
//! The model mirrors Aave/Compound:
//!
//! ```text
//! health_factor = (collateral_value * liquidation_threshold) / debt_value
//! ```
//!
//! A position is liquidatable when its health factor drops **below 1.0**: the
//! risk-adjusted collateral no longer covers the debt, so the protocol opens it
//! up to keepers who repay part of the debt in exchange for discounted
//! collateral. A position with zero debt can never be liquidated and has an
//! infinite health factor.

use crate::types::Position;

/// Computes the health factor from raw inputs.
///
/// `health_factor = collateral_value * liquidation_threshold / debt_value`
///
/// A debt of zero yields `f64::INFINITY` (nothing to liquidate). This is the
/// single source of truth for the ratio; `is_liquidatable` is layered on top.
pub fn health_factor(collateral_value: f64, liquidation_threshold: f64, debt_value: f64) -> f64 {
    if debt_value <= 0.0 {
        return f64::INFINITY;
    }
    (collateral_value * liquidation_threshold) / debt_value
}

/// Convenience wrapper that computes the health factor for a whole `Position`.
pub fn position_health_factor(position: &Position) -> f64 {
    health_factor(
        position.collateral_value,
        position.liquidation_threshold,
        position.debt_value,
    )
}

/// A position is liquidatable when its health factor is strictly below 1.0.
///
/// The boundary matters: at *exactly* 1.0 the risk-adjusted collateral still
/// covers the debt, so the protocol does not yet allow liquidation.
pub fn is_liquidatable(position: &Position) -> bool {
    position_health_factor(position) < 1.0
}

/// Like [`is_liquidatable`] but against an operator-chosen trigger rather than
/// the hard protocol rule of 1.0. Keepers sometimes scan slightly above 1.0 to
/// pre-stage candidates, but the actual on-chain call still requires HF < 1.0.
pub fn is_below_trigger(position: &Position, trigger: f64) -> bool {
    position_health_factor(position) < trigger
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    #[test]
    fn healthy_position_is_not_liquidatable() {
        let p = Position::sample("0xborrower");
        // 15000 * 0.825 / 8000 = 1.546875
        assert_relative_eq!(position_health_factor(&p), 1.546_875, epsilon = 1e-9);
        assert!(!is_liquidatable(&p));
    }

    #[test]
    fn underwater_position_is_liquidatable() {
        let mut p = Position::sample("0xborrower");
        // Collapse the collateral so the risk-adjusted value no longer covers debt.
        p.collateral_value = 9_000.0; // 9000 * 0.825 / 8000 = 0.928125
        let hf = position_health_factor(&p);
        assert!(hf < 1.0, "hf={hf}");
        assert!(is_liquidatable(&p));
    }

    #[test]
    fn zero_debt_is_infinite_health() {
        let mut p = Position::sample("0xborrower");
        p.debt_value = 0.0;
        assert_eq!(position_health_factor(&p), f64::INFINITY);
        assert!(!is_liquidatable(&p));
        // The raw helper agrees regardless of the other inputs.
        assert_eq!(health_factor(0.0, 0.825, 0.0), f64::INFINITY);
    }

    #[test]
    fn boundary_at_exactly_one_is_not_liquidatable() {
        // Choose inputs so the ratio is exactly 1.0: collateral * threshold == debt.
        // 10000 * 0.8 = 8000 == debt.
        let p = Position {
            borrower: "0xboundary".to_string(),
            collateral_value: 10_000.0,
            debt_value: 8_000.0,
            liquidation_threshold: 0.8,
            close_factor: 0.5,
            liquidation_bonus: 0.05,
        };
        assert_relative_eq!(position_health_factor(&p), 1.0, epsilon = 1e-12);
        // Exactly 1.0 is NOT liquidatable (strict less-than).
        assert!(!is_liquidatable(&p));
    }

    #[test]
    fn just_below_one_is_liquidatable() {
        // 8000 * 0.8 = 6400 against 6401 debt -> just under 1.0.
        let p = Position {
            borrower: "0xthin".to_string(),
            collateral_value: 8_000.0,
            debt_value: 6_401.0,
            liquidation_threshold: 0.8,
            close_factor: 0.5,
            liquidation_bonus: 0.05,
        };
        assert!(position_health_factor(&p) < 1.0);
        assert!(is_liquidatable(&p));
    }

    #[test]
    fn trigger_can_flag_above_protocol_rule() {
        let p = Position::sample("0xborrower"); // HF ~1.547
        // A generous trigger pre-stages this position even though it's healthy.
        assert!(is_below_trigger(&p, 2.0));
        // But the strict protocol rule still says it's not liquidatable.
        assert!(!is_liquidatable(&p));
    }
}
