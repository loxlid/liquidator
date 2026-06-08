//! Chain and keeper configuration for the liquidation bot.
//!
//! Configuration is loaded from a TOML file (see `config.example.toml`). Each
//! chain carries an RPC URL and the lending-pool/comptroller address whose
//! borrow positions we monitor. Global keeper parameters (profit floor, gas
//! assumptions, health-factor trigger) live at the top level.
//!
//! SECURITY: this config never contains a private key. The signing key for the
//! (feature-gated, off-by-default) live path is read only from the
//! `LIQUIDATOR_PRIVATE_KEY` environment variable and is never written to disk
//! or logged. See `main.rs` and the README.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

use crate::types::LiquidatorConfig;

/// Lending-protocol family. Mirrors the two dominant account-health models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtocolKind {
    #[serde(rename = "aave_v3")]
    AaveV3,
    #[serde(rename = "compound_v2")]
    CompoundV2,
}

/// A lending market whose borrow positions we monitor on a given chain.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarketConfig {
    /// Human-readable name, e.g. "aave_v3", "moonwell".
    pub name: String,
    pub kind: ProtocolKind,
    /// Pool / comptroller address exposing account-health data.
    pub pool: String,
    /// Data-provider / oracle address used for (simulated) price + reserve reads.
    pub data_provider: String,
}

/// Per-chain configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainConfig {
    pub name: String,
    pub chain_id: u64,
    pub rpc_url: String,
    /// Symbol of the chain's gas token, used to price liquidation gas (e.g. ETH).
    #[serde(default = "default_gas_symbol")]
    pub gas_symbol: String,
    pub markets: Vec<MarketConfig>,
}

fn default_gas_symbol() -> String {
    "ETH".to_string()
}

/// Top-level bot configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Run without ever broadcasting a transaction. Defaults to `true`.
    /// This is the safety gate: the live path is also feature-gated at compile
    /// time, but even when compiled in it stays dormant unless `dry_run = false`
    /// AND the operator explicitly arms it.
    #[serde(default = "default_dry_run")]
    pub dry_run: bool,

    /// Minimum net (post-gas) USD profit for a liquidation to be worth firing.
    #[serde(default = "default_min_profit_usd")]
    pub min_profit_usd: f64,

    /// Hard ceiling on the modelled gas cost (USD) of a single liquidation.
    #[serde(default = "default_max_gas_usd")]
    pub max_gas_usd: f64,

    /// Health-factor trigger: positions with HF strictly below this are
    /// candidates. The protocol rule is 1.0.
    #[serde(default = "default_min_health_factor_trigger")]
    pub min_health_factor_trigger: f64,

    /// Gas price assumption (gwei) used to model liquidation cost.
    #[serde(default = "default_gas_price_gwei")]
    pub gas_price_gwei: f64,

    /// Gas units assumed for a single liquidation call.
    #[serde(default = "default_gas_units")]
    pub gas_units: f64,

    /// ETH price (USD) used to convert gas cost into USD.
    #[serde(default = "default_eth_price_usd")]
    pub eth_price_usd: f64,

    /// Poll interval between scanner cycles, in milliseconds.
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,

    pub chains: Vec<ChainConfig>,
}

fn default_dry_run() -> bool {
    true
}

fn default_min_profit_usd() -> f64 {
    25.0
}

fn default_max_gas_usd() -> f64 {
    200.0
}

fn default_min_health_factor_trigger() -> f64 {
    1.0
}

fn default_gas_price_gwei() -> f64 {
    15.0
}

fn default_gas_units() -> f64 {
    450_000.0
}

fn default_eth_price_usd() -> f64 {
    3_000.0
}

fn default_poll_ms() -> u64 {
    2_000
}

impl Config {
    /// Loads and validates configuration from a TOML file.
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let raw = std::fs::read_to_string(path.as_ref())
            .map_err(|e| anyhow::anyhow!("failed to read config {}: {e}", path.as_ref().display()))?;
        let cfg: Config = toml::from_str(&raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Resolves `${ENV_VAR}` placeholders in RPC URLs from the process env.
    /// Lets the committed config reference secrets without embedding them.
    ///
    /// NOTE: this only ever touches RPC URLs. Private keys are *never* sourced
    /// from config — they come exclusively from `LIQUIDATOR_PRIVATE_KEY`.
    pub fn resolve_env(&mut self) {
        for chain in &mut self.chains {
            if let Some(var) = chain
                .rpc_url
                .strip_prefix("${")
                .and_then(|s| s.strip_suffix('}'))
            {
                if let Ok(val) = std::env::var(var) {
                    chain.rpc_url = val;
                }
            }
        }
    }

    /// Projects the global risk + economics knobs into a `LiquidatorConfig`.
    pub fn liquidator_config(&self) -> LiquidatorConfig {
        LiquidatorConfig {
            min_profit_usd: self.min_profit_usd,
            max_gas_usd: self.max_gas_usd,
            min_health_factor_trigger: self.min_health_factor_trigger,
            gas_price_gwei: self.gas_price_gwei,
            gas_units: self.gas_units,
            eth_price_usd: self.eth_price_usd,
        }
    }

    fn validate(&self) -> anyhow::Result<()> {
        if self.chains.is_empty() {
            anyhow::bail!("config has no chains");
        }
        for c in &self.chains {
            if c.markets.is_empty() {
                anyhow::bail!("chain {} has no lending markets to watch", c.name);
            }
        }
        if self.min_profit_usd < 0.0 {
            anyhow::bail!("min_profit_usd must be non-negative");
        }
        if self.gas_units <= 0.0 {
            anyhow::bail!("gas_units must be positive");
        }
        if self.eth_price_usd <= 0.0 {
            anyhow::bail!("eth_price_usd must be positive");
        }
        Ok(())
    }

    /// Index chains by id for quick lookup.
    pub fn chains_by_id(&self) -> HashMap<u64, &ChainConfig> {
        self.chains.iter().map(|c| (c.chain_id, c)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
        dry_run = true
        min_profit_usd = 50.0
        gas_price_gwei = 20.0

        [[chains]]
        name = "ethereum"
        chain_id = 1
        rpc_url = "${ETH_RPC_URL}"

          [[chains.markets]]
          name = "aave_v3"
          kind = "aave_v3"
          pool = "0x87870Bca3F3fD6335C3F4ce8392D69350B4fA4E2"
          data_provider = "0x7B4EB56E7CD4b454BA8ff71E4518426369a138a3"
    "#;

    #[test]
    fn parses_minimal_config_with_defaults() {
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        assert!(cfg.dry_run);
        assert_eq!(cfg.chains.len(), 1);
        assert_eq!(cfg.chains[0].markets.len(), 1);
        // Untouched fields fall back to defaults.
        assert_eq!(cfg.poll_interval_ms, 2_000);
        assert_eq!(cfg.max_gas_usd, 200.0);
        assert_eq!(cfg.min_health_factor_trigger, 1.0);
    }

    #[test]
    fn validate_rejects_empty_chains() {
        let cfg = Config {
            dry_run: true,
            min_profit_usd: 25.0,
            max_gas_usd: 200.0,
            min_health_factor_trigger: 1.0,
            gas_price_gwei: 15.0,
            gas_units: 450_000.0,
            eth_price_usd: 3_000.0,
            poll_interval_ms: 2000,
            chains: vec![],
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn liquidator_config_projection() {
        let cfg: Config = toml::from_str(SAMPLE).unwrap();
        let lc = cfg.liquidator_config();
        assert_eq!(lc.min_profit_usd, 50.0);
        assert_eq!(lc.gas_price_gwei, 20.0);
        // Defaulted fields carry through too.
        assert_eq!(lc.max_gas_usd, 200.0);
        assert_eq!(lc.eth_price_usd, 3_000.0);
    }
}
