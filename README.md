# Liquidator

![CI](https://github.com/loxlid/liquidator/actions/workflows/ci.yml/badge.svg) ![Rust](https://img.shields.io/badge/Rust-000000?logo=rust&logoColor=white) ![Tests](https://img.shields.io/badge/tests-20%20passing-success) ![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)

An off-chain **lending-protocol liquidation keeper** skeleton for Ethereum / EVM chains. It scans borrow positions, computes each account's **health factor**, and plans **gas-aware, profitable liquidations** for the accounts that have gone underwater.

> ⚠️ **Educational / demo skeleton.** Defaults to **dry-run** and never executes a real transaction. Liquidations are a protocol-sanctioned mechanism (Aave/Compound open underwater positions to anyone), but running a keeper for real carries financial and operational risk. Never commit a private key. **Nothing here is financial advice.**

## What it does

```
scanner ──> health factor ──> profit/gas plan ──> rank ──> [live: stubbed]
   │             │                   │
simulated   pure functions      pure economics
positions   over Position       over Position + config
```

Liquidation keepers are a core part of how over-collateralised lending works. When a borrower's collateral falls (or their debt grows) to the point where it no longer safely covers what they owe, the protocol lets a third party repay part of the debt in exchange for a discounted slice of the collateral. That keeps the protocol solvent and is open to anyone willing to do the accounting and pay the gas.

In **dry-run** (the default) the scanner synthesizes a deterministic set of positions — healthy accounts, tiny-but-underwater accounts, and genuinely profitable targets — so the whole pipeline runs end-to-end without touching a chain or risking funds.

## Health factor (`health.rs`)

Every function is a pure function over a `Position`, so they're trivial to audit and unit-test. The model mirrors Aave/Compound:

```
health_factor = (collateral_value × liquidation_threshold) / debt_value
```

- A position is **liquidatable** when its health factor is strictly **below 1.0** — the risk-adjusted collateral no longer covers the debt.
- At *exactly* 1.0 it is **not** liquidatable (strict less-than), matching the on-chain rule.
- A position with **zero debt** has an infinite health factor and can never be liquidated.

## Profit & gas (`profit.rs`)

Also pure functions, so the keeper's go/no-go decision is fully testable:

- `max_repay = debt_value × close_factor` — Aave's classic close factor is `0.5` (clear at most half the debt per call).
- `seized_collateral = repay × (1 + liquidation_bonus)` — the keeper fronts `repay` and receives discounted collateral back.
- The **bonus slice** `repay × bonus` is the gross reward; the principal is just the debt fronted.
- `gas_cost_usd = gas_units × gas_price_gwei × 1e-9 × eth_price`.
- `net_profit = gross − gas`, and a plan is `profitable` only when net profit clears `min_profit_usd` **and** the gas estimate stays within `max_gas_usd`.

## Scanner (`scanner.rs`)

Ties the two together over a batch of positions and returns the liquidatable + profitable plans **ranked by net profit (highest first)**, so the keeper works the most lucrative targets first. A tiny underwater position whose bonus can't cover gas is correctly filtered out.

## Layout

```
bot/
  Cargo.toml
  config.example.toml      # copy to config.toml; dry_run = true by default
  src/
    main.rs                # CLI entry: load config, run scan→health→plan cycles
    config.rs              # TOML config + ${ENV} resolution (RPC only, never keys)
    health.rs              # health-factor math (pure, tested)
    profit.rs              # repay / bonus / gas / plan economics (pure, tested)
    scanner.rs             # batch scan + profit ranking (pure, tested)
    types.rs               # Position, LiquidatorConfig, LiquidationPlan
```

Dependencies mirror the sibling `launchsniper` repo (`ethers`, `tokio`, `serde`, `tracing`).

## Build & run

```bash
cargo build
cargo test                       # unit tests for health, profit, scanner, config

cp bot/config.example.toml bot/config.toml
cargo run -- bot/config.toml     # runs a bounded dry-run, prints liquidation plans
```

## Security

- **Dry-run by default.** The live submission path is both compile-time feature-gated *and* runtime-gated (`dry_run = false` **and** `ARM_LIQUIDATOR=1`), and is intentionally **stubbed** in this demo — no transaction is ever sent.
- **Private keys** are read only from the `LIQUIDATOR_PRIVATE_KEY` environment variable, never from config, and are never logged or written to disk.
- `config.toml` and `.env` are git-ignored. Only `config.example.toml` is committed.

## License

MIT © Loxee 2026
