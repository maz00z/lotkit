# lotkit

**100% offline, zero-lock-in, deterministic open-source cost-base, AMIT/RoC, corporate-action, and tax-optimal parcel engine (single-binary Rust CLI + optional stdio MCP server).**

> **Privacy-first & no AI required:** `lotkit` runs completely locally with zero network calls and zero telemetry. Want to pair it with a local LLM (Ollama / MLX) or cloud AI agent? Use the built-in `lotkit mcp` server—and pass `--redact` (or `"redact": true` in MCP) to deterministically alias tickers, brokers, and parcel IDs (`ASSET_01`, `PLATFORM_01`, `LOT_001`) before any output leaves your machine.

## Why `lotkit`?

Multi-year investment tax lots break spreadsheets, naive FIFO scripts, and LLM chat math. Even small errors—forgetting an annual AMMA cost-base decrease, resetting a 12-month CGT discount clock during a scrip-for-scrip merger, or offsetting capital losses against discounted gains first—silently corrupt tax returns by thousands of dollars.

`lotkit` replays an immutable event log in exact base-10 arithmetic (`rust_decimal::Decimal`) to produce reproducible parcel states, financial-year CGT reports, tax-minimizing `what-if` sell plans, and Beancount/hledger exports—usable directly from the terminal or by AI agents over stdio MCP.

## The 6 Stateful Mutations `lotkit` Handles Deterministically

1. **AMIT Cost-Base Adjustments & CGT Event E10** — Applies signed annual AMMA per-unit cost-base increases and decreases across every parcel held on the adjustment date. When cumulative decreases push a parcel's cost base below `$0`, `lotkit` clamps cost base to `$0` and emits an immediate **CGT Event E10** capital gain for the excess.
2. **Return of Capital (RoC)** — Reduces held parcel cost bases for non-Australian trusts (e.g., Canadian REITs/ETFs) and realizes a capital gain whenever cumulative RoC exceeds remaining adjusted cost base.
3. **DRP Micro-Parcels & Residual Cash** — Tracks every dividend reinvestment as its own dated parcel with an independent 12-month CGT discount clock while accumulating uninvested residual cash per symbol.
4. **Stock Splits & Consolidations** — Scales held parcel quantities by exact rational ratios (`numerator / denominator`) while preserving total cost base and original acquisition dates.
5. **Delisted Scrip-for-Scrip Mergers** — Migrates parcels from `old_symbol` to `new_symbol` at `ratio_new_per_old`, preserving original acquisition dates and cost bases under `tax_rollover: true` while realizing any taxable `cash_boot_per_old_base`.
6. **Corporate Demergers** — Splits parent parcel cost bases across parent and child entities using weights that strictly sum to `1`, inheriting original acquisition dates on spawned child parcels.

On top of those mutations, `lotkit` enforces **ATO capital-loss ordering** (applying current-year and carry-forward losses against non-discountable `<12mo` gains before 50%-discounted `>12mo` gains) and compares **`FIFO`**, **`LIFO`**, **`HIFO`**, and **`MIN_CGT`** in `what-if` simulations.

## Quickstart

### Install / Build

Download a prebuilt single binary for **Linux, macOS (Apple Silicon), or Windows** from [GitHub Releases](https://github.com/maz00z/lotkit/releases), or build from source:

```bash
cargo build --release
```

### Privacy-Safe Redacted Output (`--redact`)

```bash
lotkit status --events examples/au_etf_amit_5yr.jsonl --redact
lotkit what-if --events examples/stake_usd_min_cgt.jsonl --fx examples/fx_aud.json \
  --symbol NVDA --date 2026-04-15 --price 260 --units 50 --fee 10 --marginal-rate 0.37 --redact
```

### 1. Five-Year AU ETF Ledger (DRP + AMIT + E10 + Partial Sell)

```bash
# Verify deterministic replay and source BLAKE3 digest
cargo run -- verify --events examples/au_etf_amit_5yr.jsonl

# Inspect open parcels and adjusted cost bases
cargo run -- status --events examples/au_etf_amit_5yr.jsonl

# Generate FY CGT reports (including E10 gains in FY2023-24 & FY2024-25)
cargo run -- tax-report --events examples/au_etf_amit_5yr.jsonl
cargo run -- tax-report --events examples/au_etf_amit_5yr.jsonl --fy FY2024-25 --json
```

### 2. Multi-Lot USD Equities: `MIN_CGT` vs `FIFO` What-If Sell

```bash
cargo run -- what-if \
  --events examples/stake_usd_min_cgt.jsonl \
  --fx examples/fx_aud.json \
  --symbol NVDA \
  --date 2026-04-15 \
  --price 260.00 \
  --units 50 \
  --fee 10.00 \
  --marginal-rate 0.37
```

### 3. Canadian RoC, 1:4 Split, Delisted Merger (`HSE.TO -> CVE.TO`) & 70/30 Demerger

```bash
cargo run -- verify --events examples/ca_roc_and_merger.jsonl
cargo run -- status --events examples/ca_roc_and_merger.jsonl
cargo run -- tax-report --events examples/ca_roc_and_merger.jsonl
```

### 4. Merging Annual AMMA CSVs & Exporting Plain-Text Ledgers

```bash
# Merge an annual AMMA adjustment CSV onto any broker/JSONL/CSV event source
cargo run -- status --events trades.csv --amma amma_2025.csv --method min-cgt

# Export to Beancount, hledger, or JSON
cargo run -- export --events examples/au_etf_amit_5yr.jsonl --to beancount
cargo run -- export --events examples/au_etf_amit_5yr.jsonl --to hledger
cargo run -- export --events examples/au_etf_amit_5yr.jsonl --to json
```

## MCP Server (Antigravity, Claude Desktop, Cursor, Codex)

`lotkit mcp` runs a dependency-free, line-delimited JSON-RPC 2.0 stdio MCP server (`protocolVersion: "2024-11-05"`):

```json
{
  "mcpServers": {
    "lotkit": {
      "command": "lotkit",
      "args": ["mcp"]
    }
  }
}
```

Exposed tools:
- `lotkit_status` — open parcels, cost bases, and portfolio summary.
- `lotkit_tax_report` — financial-year CGT breakdown, E10 gains, and carry-forward losses.
- `lotkit_what_if_sell` — side-by-side `FIFO`, `LIFO`, `HIFO`, and `MIN_CGT` parcel picks and tax savings.
- `lotkit_verify` — deterministic replay check + BLAKE3 digest of source files.

An agent skill is bundled at [`skills/lotkit/SKILL.md`](skills/lotkit/SKILL.md).

## Verification & Engineering Guarantees

- **Exact Base-10 Arithmetic:** All quantities, prices, fees, FX rates, cost bases, and tax figures use `rust_decimal::Decimal` — never `f64`.
- **Panic-Free Production Builds:** Every crate enforces `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` and builds cleanly under `cargo clippy --workspace --all-targets -- -D warnings`.
- **Property-Based Invariants:** `lotkit-core` verifies unit conservation, non-negative cost-base floors, split/demerger cost-base conservation, and replay determinism via `proptest`.
- **Cryptographic Source Anchoring:** `lotkit verify` hashes every input file with `BLAKE3` so reports and agent outputs tie back to exact ledger bytes.
- **100% Local & Offline:** Zero network calls, zero telemetry, zero external runtime dependencies.

> **Disclaimer:** `lotkit` is deterministic tax-accounting software provided for calculation and record-keeping purposes only; it is not licensed financial or tax advice.

## License

Licensed under the [Apache License, Version 2.0](https://www.apache.org/licenses/LICENSE-2.0).
