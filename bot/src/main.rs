//! LIQUIDATOR — off-chain lending-protocol liquidation keeper (dry-run skeleton).
//!
//! Pipeline per cycle:
//!   1. The scanner surfaces borrow positions (simulated in dry-run; fetched
//!      from chain in a live build).
//!   2. Each position's health factor is computed (`health.rs`); only those
//!      strictly below 1.0 are liquidatable.
//!   3. Liquidatable positions get a gas-aware profit plan (`profit.rs`); the
//!      scanner keeps the ones that clear the operator's profit floor and ranks
//!      them by net profit (`scanner.rs`).
//!   4. In live mode (feature-gated, off by default) the keeper would submit a
//!      `liquidationCall`; in dry-run we only log the plan.
//!
//! ⚠️ DEMO / EDUCATIONAL. Defaults to DRY-RUN and never broadcasts a
//! transaction. Liquidations are a protocol-sanctioned mechanism, but running a
//! keeper for real carries financial and operational risk. Never commit a
//! private key — the (dormant) live path reads `LIQUIDATOR_PRIVATE_KEY` from
//! the env only.

mod config;
mod health;
mod profit;
mod scanner;
mod types;

use std::time::Duration;

use anyhow::Result;
use tracing_subscriber::{fmt, EnvFilter};

use crate::config::Config;
use crate::health::position_health_factor;
use crate::scanner::{scan, total_net_profit};
use crate::types::Position;

#[tokio::main]
async fn main() -> Result<()> {
    // Load .env if present (RPC URLs only; never a key committed to disk).
    let _ = dotenvy::dotenv();

    fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config_path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "config.toml".to_string());

    let mut cfg = Config::load(&config_path)?;
    cfg.resolve_env();

    // The live path is BOTH compile-time feature-gated AND runtime-gated.
    // `dry_run = true` (the default) keeps the keeper fully passive.
    let armed =
        !cfg.dry_run && std::env::var("ARM_LIQUIDATOR").map(|v| v == "1").unwrap_or(false);
    if armed {
        tracing::warn!("ARMED: live submission path is enabled (this demo still stubs it)");
    } else {
        tracing::warn!("DRY RUN — no transactions sent");
    }

    tracing::info!(
        chains = cfg.chains.len(),
        min_profit_usd = cfg.min_profit_usd,
        max_gas_usd = cfg.max_gas_usd,
        gas_price_gwei = cfg.gas_price_gwei,
        poll_ms = cfg.poll_interval_ms,
        "LIQUIDATOR starting"
    );

    let liq_cfg = cfg.liquidator_config();
    let poll = Duration::from_millis(cfg.poll_interval_ms);

    // In dry-run we run a bounded number of cycles so the demo terminates;
    // a live deployment would loop forever.
    let cycles = if cfg.dry_run { 3 } else { u64::MAX };

    for cycle in 0..cycles {
        run_cycle(&liq_cfg, cycle, armed).await;
        tokio::time::sleep(poll).await;
    }

    tracing::info!("dry-run complete — exiting");
    Ok(())
}

/// One scan → health → plan pass over a freshly-simulated batch of positions.
async fn run_cycle(liq_cfg: &crate::types::LiquidatorConfig, cycle: u64, armed: bool) {
    let positions = simulate_positions(cycle);

    // Log the raw account health for visibility before filtering.
    for p in &positions {
        tracing::debug!(
            borrower = %p.borrower,
            collateral = format!("{:.0}", p.collateral_value),
            debt = format!("{:.0}", p.debt_value),
            hf = format!("{:.4}", position_health_factor(p)),
            "account"
        );
    }

    let plans = scan(&positions, liq_cfg);

    if plans.is_empty() {
        tracing::info!(cycle, scanned = positions.len(), "no profitable liquidations this cycle");
        return;
    }

    tracing::info!(
        cycle,
        scanned = positions.len(),
        opportunities = plans.len(),
        total_net = format!("{:.2}", total_net_profit(&plans)),
        "PROFITABLE LIQUIDATIONS FOUND"
    );

    for (i, plan) in plans.iter().enumerate() {
        tracing::info!(
            rank = i + 1,
            borrower = %plan.borrower,
            repay = format!("{:.2}", plan.repay_amount),
            seized = format!("{:.2}", plan.seized_collateral),
            bonus = format!("{:.2}", plan.bonus_collateral),
            net = format!("{:.2}", plan.net_profit_after_gas),
            "  liquidation plan"
        );

        if armed {
            // LIVE PATH (intentionally not implemented in this demo).
            // A production build would, behind a `live` cargo feature:
            //   - build & sign a `liquidationCall` tx with a wallet loaded from
            //     LIQUIDATOR_PRIVATE_KEY,
            //   - optionally flash-loan the repay asset and atomically swap the
            //     seized collateral back to the debt asset,
            //   - submit via a low-latency provider / private mempool to win
            //     the liquidation race.
            tracing::warn!(
                borrower = %plan.borrower,
                "ARMED but live submission is stubbed in this demo — no tx sent"
            );
        }
    }
}

/// Synthesizes a deterministic batch of borrow positions for the dry-run demo:
/// a mix of healthy accounts, tiny-but-underwater accounts (filtered for being
/// unprofitable after gas), and genuinely profitable liquidation targets.
///
/// The `cycle` index nudges the debt sizes so successive cycles look slightly
/// different, the way a real position set drifts as prices move.
fn simulate_positions(cycle: u64) -> Vec<Position> {
    let drift = cycle as f64 * 1_500.0;

    vec![
        // Healthy: HF well above 1.0, never touched.
        Position::sample(&format!("0xhealthy{cycle:02}")),
        // Tiny + underwater: liquidatable but the bonus can't cover gas.
        Position {
            borrower: format!("0xdust{cycle:02}"),
            collateral_value: 280.0,
            debt_value: 300.0,
            liquidation_threshold: 0.825,
            close_factor: 0.5,
            liquidation_bonus: 0.05,
        },
        // Mid-size underwater: comfortably profitable.
        Position {
            borrower: format!("0xmid{cycle:02}"),
            collateral_value: 18_000.0 + drift,
            debt_value: 20_000.0 + drift,
            liquidation_threshold: 0.80,
            close_factor: 0.5,
            liquidation_bonus: 0.05,
        },
        // Whale underwater with a fat bonus: the top-ranked target.
        Position {
            borrower: format!("0xwhale{cycle:02}"),
            collateral_value: 90_000.0 + drift,
            debt_value: 100_000.0 + drift,
            liquidation_threshold: 0.825,
            close_factor: 0.5,
            liquidation_bonus: 0.08,
        },
    ]
}
