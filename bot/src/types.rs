//! Core domain types shared across the liquidator modules.
//!
//! These are deliberately plain data structs so the health-factor math
//! (`health.rs`), the profit/gas accounting (`profit.rs`), and the scanner
//! (`scanner.rs`) can operate over them as pure functions — easy to reason
//! about and easy to unit-test.

use serde::{Deserialize, Serialize};

/// A snapshot of a single borrower's position in a lending market, assembled
/// from the protocol's account-data view plus current oracle prices.
///
/// All monetary fields are expressed in USD as `f64`. That's plenty of
/// precision for the keeper heuristics here and keeps the math readable; a
/// production system would carry raw `U256` amounts in token base units and an
/// oracle price per reserve.
///
/// The risk parameters (`liquidation_threshold`, `close_factor`,
/// `liquidation_bonus`) mirror the Aave/Compound model and are carried per
/// position because in practice they're a function of the specific collateral
/// reserve being seized.
#[derive(Debug, Clone, PartialEq)]
pub struct Position {
    /// The borrower's account address (hex string).
    pub borrower: String,
    /// Total value of the account's collateral, in USD.
    pub collateral_value: f64,
    /// Total value of the account's outstanding debt, in USD.
    pub debt_value: f64,
    /// Weighted liquidation threshold (0.0..=1.0). A position becomes
    /// liquidatable when `collateral_value * liquidation_threshold` drops
    /// below `debt_value` (i.e. health factor < 1.0). Typical: 0.825.
    pub liquidation_threshold: f64,
    /// Fraction of the debt a single liquidation may repay (0.0..=1.0).
    /// Aave's classic value is 0.5 (you can clear at most half the debt in one
    /// call). Some protocols allow 1.0 once a position is deeply underwater.
    pub close_factor: f64,
    /// Liquidation bonus / incentive as a fraction (0.05 == 5%). The keeper
    /// seizes collateral worth `repay * (1 + bonus)`, and the `bonus` slice is
    /// the gross reward for performing the liquidation.
    pub liquidation_bonus: f64,
}

impl Position {
    /// Convenience constructor for a "healthy-looking" position, used as a base
    /// in tests and simulations that then tweak individual fields.
    ///
    /// Defaults to over-collateralised: $15k collateral against $8k debt at an
    /// 82.5% threshold gives a health factor well above 1.0.
    pub fn sample(borrower: &str) -> Self {
        Self {
            borrower: borrower.to_string(),
            collateral_value: 15_000.0,
            debt_value: 8_000.0,
            liquidation_threshold: 0.825,
            close_factor: 0.5,
            liquidation_bonus: 0.05,
        }
    }
}

/// Per-keeper risk + economics parameters, derived from `Config` at runtime.
///
/// This is the liquidator analogue of a `SnipeConfig`: it captures the
/// thresholds the pure functions need without dragging in any chain/RPC state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiquidatorConfig {
    /// Minimum net (post-gas) USD profit for a liquidation to be worth firing.
    pub min_profit_usd: f64,
    /// Hard ceiling on the modelled gas cost (USD) of a single liquidation; a
    /// plan whose gas estimate exceeds this is treated as uneconomical.
    pub max_gas_usd: f64,
    /// Health-factor trigger: positions with HF strictly below this are
    /// candidates for liquidation. The protocol rule is 1.0; keepers sometimes
    /// scan slightly above to pre-stage, but never act above 1.0.
    pub min_health_factor_trigger: f64,
    /// Gas price assumption (gwei) used to model the cost of the liquidation
    /// transaction.
    pub gas_price_gwei: f64,
    /// Gas units assumed for a single liquidation call.
    pub gas_units: f64,
    /// ETH price (USD) used to convert the gas cost into USD.
    pub eth_price_usd: f64,
}

impl Default for LiquidatorConfig {
    fn default() -> Self {
        Self {
            min_profit_usd: 25.0,
            max_gas_usd: 200.0,
            min_health_factor_trigger: 1.0,
            gas_price_gwei: 15.0,
            gas_units: 450_000.0,
            eth_price_usd: 3_000.0,
        }
    }
}

impl LiquidatorConfig {
    /// Convenience constructor used by tests and simulations, mirroring the
    /// `PoolInfo::sample` pattern from the sibling sniper repo.
    pub fn sample() -> Self {
        Self::default()
    }
}

/// A planned liquidation produced by the profit engine for a single position.
///
/// Everything is in USD. `profitable` is the keeper's go/no-go verdict: the
/// liquidation is only worth firing when the net (post-gas) profit clears the
/// operator's `min_profit_usd` floor.
#[derive(Debug, Clone, PartialEq)]
pub struct LiquidationPlan {
    /// The borrower whose position would be liquidated (hex string).
    pub borrower: String,
    /// USD value of debt repaid by the keeper (capped by the close factor).
    pub repay_amount: f64,
    /// Total USD value of collateral seized, i.e. `repay * (1 + bonus)`.
    pub seized_collateral: f64,
    /// The bonus slice of the seized collateral, i.e. `repay * bonus`. This is
    /// the gross reward before gas.
    pub bonus_collateral: f64,
    /// Gross profit before gas (equal to `bonus_collateral`).
    pub gross_profit: f64,
    /// Net profit after subtracting the modelled gas cost.
    pub net_profit_after_gas: f64,
    /// Whether this liquidation clears the operator's profit floor.
    pub profitable: bool,
}
