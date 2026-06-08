//! Liquidation profit + gas accounting.
//!
//! Every function here is a *pure function* over a `Position` and the
//! operator's `LiquidatorConfig`. Nothing touches the network. Keeping the
//! economics pure means the keeper's go/no-go decision is trivially testable:
//! "given these prices and this gas assumption, would this liquidation clear
//! the profit floor?"
//!
//! The model mirrors Aave/Compound liquidations:
//!
//!   * The keeper may repay at most `debt_value * close_factor` of the debt in
//!     a single call (Aave's classic close factor is 0.5 — half the debt).
//!   * In exchange it seizes collateral worth `repay * (1 + liquidation_bonus)`.
//!   * The **bonus slice** (`repay * bonus`) is the gross reward; the principal
//!     `repay` is just the debt the keeper fronted and gets back as collateral.
//!   * Net profit is that bonus minus the gas cost of the transaction.
//!
//! All values are USD.

use crate::types::{LiquidationPlan, LiquidatorConfig, Position};

/// Maximum debt the keeper may repay in a single liquidation, capped by the
/// position's close factor: `debt_value * close_factor`.
pub fn max_repay(position: &Position) -> f64 {
    position.debt_value * position.close_factor
}

/// Total collateral seized for a given repay amount, including the liquidation
/// bonus: `repay_amount * (1 + liquidation_bonus)`.
pub fn seized_collateral(repay_amount: f64, liquidation_bonus: f64) -> f64 {
    repay_amount * (1.0 + liquidation_bonus)
}

/// The bonus slice of the seizure — the gross reward before gas:
/// `repay_amount * liquidation_bonus`.
pub fn bonus_collateral(repay_amount: f64, liquidation_bonus: f64) -> f64 {
    repay_amount * liquidation_bonus
}

/// Models the USD gas cost of a liquidation transaction.
///
/// `gas_cost_eth = gas_units * gas_price_gwei * 1e-9`, then converted to USD by
/// the ETH price. (1 gwei = 1e-9 ETH.)
pub fn gas_cost_usd(gas_units: f64, gas_price_gwei: f64, eth_price: f64) -> f64 {
    let gas_cost_eth = gas_units * gas_price_gwei * 1e-9;
    gas_cost_eth * eth_price
}

/// Builds a full [`LiquidationPlan`] for a position under the operator's config.
///
/// Gross profit is the bonus slice of the seized collateral; net profit
/// subtracts the modelled gas cost. The plan is marked `profitable` only when
/// the net profit clears `min_profit_usd` *and* the gas cost stays within
/// `max_gas_usd` (a runaway gas estimate is treated as uneconomical even if the
/// raw arithmetic still nets positive).
pub fn plan_liquidation(position: &Position, cfg: &LiquidatorConfig) -> LiquidationPlan {
    let repay = max_repay(position);
    let seized = seized_collateral(repay, position.liquidation_bonus);
    let bonus = bonus_collateral(repay, position.liquidation_bonus);
    let gross_profit = bonus;

    let gas = gas_cost_usd(cfg.gas_units, cfg.gas_price_gwei, cfg.eth_price_usd);
    let net_profit_after_gas = gross_profit - gas;

    let profitable =
        net_profit_after_gas >= cfg.min_profit_usd && gas <= cfg.max_gas_usd;

    LiquidationPlan {
        borrower: position.borrower.clone(),
        repay_amount: repay,
        seized_collateral: seized,
        bonus_collateral: bonus,
        gross_profit,
        net_profit_after_gas,
        profitable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use approx::assert_relative_eq;

    fn cfg() -> LiquidatorConfig {
        LiquidatorConfig::sample()
    }

    #[test]
    fn close_factor_caps_repay() {
        let mut p = Position::sample("0xborrower");
        p.debt_value = 8_000.0;
        p.close_factor = 0.5;
        // Half the debt, never more.
        assert_relative_eq!(max_repay(&p), 4_000.0, epsilon = 1e-9);

        p.close_factor = 1.0;
        assert_relative_eq!(max_repay(&p), 8_000.0, epsilon = 1e-9);
    }

    #[test]
    fn seized_and_bonus_math_is_correct() {
        // Repay $4000 with a 5% bonus.
        assert_relative_eq!(seized_collateral(4_000.0, 0.05), 4_200.0, epsilon = 1e-9);
        assert_relative_eq!(bonus_collateral(4_000.0, 0.05), 200.0, epsilon = 1e-9);
        // An 8% bonus on $1000.
        assert_relative_eq!(seized_collateral(1_000.0, 0.08), 1_080.0, epsilon = 1e-9);
        assert_relative_eq!(bonus_collateral(1_000.0, 0.08), 80.0, epsilon = 1e-9);
        // Seized always equals principal + bonus.
        assert_relative_eq!(
            seized_collateral(4_000.0, 0.05),
            4_000.0 + bonus_collateral(4_000.0, 0.05),
            epsilon = 1e-9
        );
    }

    #[test]
    fn gas_cost_conversion() {
        // 450k gas * 15 gwei = 0.00675 ETH; at $3000 -> $20.25.
        let g = gas_cost_usd(450_000.0, 15.0, 3_000.0);
        assert_relative_eq!(g, 20.25, epsilon = 1e-9);
    }

    #[test]
    fn profitable_liquidation() {
        // $8000 debt, 0.5 close factor -> $4000 repay; 5% bonus -> $200 gross.
        // Gas at defaults is $20.25, so net ~$179.75, well over the $25 floor.
        let p = Position::sample("0xborrower");
        let plan = plan_liquidation(&p, &cfg());
        assert_relative_eq!(plan.repay_amount, 4_000.0, epsilon = 1e-9);
        assert_relative_eq!(plan.gross_profit, 200.0, epsilon = 1e-9);
        assert_relative_eq!(plan.net_profit_after_gas, 179.75, epsilon = 1e-9);
        assert!(plan.profitable);
    }

    #[test]
    fn unprofitable_when_gas_eats_the_bonus() {
        // Tiny position: $200 debt, 0.5 close -> $100 repay; 5% bonus -> $5 gross.
        // Default gas ($20.25) exceeds the gross reward, so net is negative.
        let mut p = Position::sample("0xsmall");
        p.debt_value = 200.0;
        let plan = plan_liquidation(&p, &cfg());
        assert_relative_eq!(plan.gross_profit, 5.0, epsilon = 1e-9);
        assert!(plan.net_profit_after_gas < 0.0);
        assert!(!plan.profitable);
    }

    #[test]
    fn marginal_position_fails_profit_floor() {
        // Net profit positive but below the $25 floor -> not worth firing.
        // Need gross ~ $40 so net ~ $19.75 after $20.25 gas.
        // repay * 0.05 = 40 -> repay = 800 -> debt = 1600 at 0.5 close.
        let mut p = Position::sample("0xmarginal");
        p.debt_value = 1_600.0;
        let plan = plan_liquidation(&p, &cfg());
        assert_relative_eq!(plan.gross_profit, 40.0, epsilon = 1e-9);
        assert!(plan.net_profit_after_gas > 0.0);
        assert!(plan.net_profit_after_gas < cfg().min_profit_usd);
        assert!(!plan.profitable);
    }

    #[test]
    fn runaway_gas_estimate_is_rejected() {
        // Even a fat bonus is rejected if the gas model blows past max_gas_usd.
        let p = Position::sample("0xborrower"); // $200 gross
        let mut c = cfg();
        c.gas_price_gwei = 2_000.0; // gas now ~ $2700 -> over max_gas_usd
        let plan = plan_liquidation(&p, &c);
        assert!(plan.net_profit_after_gas < 0.0);
        assert!(!plan.profitable);
    }
}
