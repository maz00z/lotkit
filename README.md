# lotkit

**Offline, zero-lock-in cost-base, AMIT/RoC, and tax-optimal parcel engine in Rust (CLI + optional stdio MCP).**

[![CI](https://github.com/maz00z/lotkit/actions/workflows/ci.yml/badge.svg)](https://github.com/maz00z/lotkit/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/maz00z/lotkit?label=release)](https://github.com/maz00z/lotkit/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

`lotkit` replays an append-only investment event log in exact base-10 arithmetic (`rust_decimal::Decimal`) to compute adjusted cost bases, ATO **CGT Event E10** zero-floor triggers, Canadian/global Return of Capital, DRP micro-parcels, splits/demergers/mergers, and tax-minimizing `what-if` sell plans—**100% locally with zero network calls, zero telemetry, and no AI required**.

> **Live Browser Calculator (100% Client-Side WASM):** Try it instantly at **[lotkit.mazen.au](https://lotkit.mazen.au)** — no install, zero server uploads (your CSV/JSONL/AMMA files never leave your browser).

### Instant Proof (Reproducible on `examples/stake_usd_min_cgt.jsonl`)

```bash
lotkit what-if \
  --events examples/stake_usd_min_cgt.jsonl \
  --fx examples/fx_aud.json \
  --symbol NVDA --date 2026-04-15 --price 260 --units 50 --fee 10 --marginal-rate 0.37
```

| Method | Units Sold | Net Proceeds | Cost Base | Gross Gain | Taxable Gain | Est. Tax | After-Tax Proceeds |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `FIFO` | 50 | 12,990.00 | 6,293.49 | 6,696.51 | 3,348.26 | 1,238.85 | 11,751.15 |
| `LIFO` | 50 | 12,990.00 | 10,902.40 | 2,087.60 | 1,986.89 | 735.15 | 12,254.85 |
| `HIFO` | 50 | 12,990.00 | 11,198.59 | 1,791.41 | 1,287.86 | 476.51 | 12,513.49 |
| **`MIN_CGT`** | **50** | **12,990.00** | **11,154.03** | **1,835.97** | **1,231.71** | **455.73** | **12,534.27** |

> **`MIN_CGT` saves `A$783.12` in estimated tax vs. `FIFO`** (nominating 30 long-term discounted units from `2025-01-10` + 20 short-term high-cost units from `2025-07-15`).

---

## 60-Second Quickstart (No Rust Toolchain Needed)

Download a prebuilt single binary for **Linux (`x86_64`)**, **macOS (`arm64`)**, or **Windows (`x86_64`)** from [GitHub Releases](https://github.com/maz00z/lotkit/releases/latest) (verified against `SHA256SUMS.txt`), or build from source with `cargo build --release`.

```bash
# 1. Verify a 5-year AU ETF ledger (DRP + AMIT cost-base decreases + CGT Event E10)
lotkit verify --events examples/au_etf_amit_5yr.jsonl

# 2. Inspect open parcels and adjusted cost bases (add --redact to anonymize tickers/brokers)
lotkit status --events examples/au_etf_amit_5yr.jsonl

# 3. Generate FY CGT report (ATO loss ordering + 50% discount + E10 zero-floor gains)
lotkit tax-report --events examples/au_etf_amit_5yr.jsonl --fy FY2024-25
```

---

## Why `lotkit` vs. Spreadsheets or Paid Trackers?

| Capability | DIY Spreadsheet | Paid Tracker (`$300–$450/yr`) | `lotkit` (`$0`, Apache-2.0) |
| :--- | :---: | :---: | :---: |
| Cross-broker + registry AMMA/AMIT cost-base tracking | Fragile | Yes | **Yes** (exact `s104-107A` + `E10` zero-floor) |
| Tax-optimal parcel selection (`MIN_CGT` vs `FIFO`/`LIFO`/`HIFO`) | Manual | Paid tier | **Yes** (`what-if --units` or `--raise`) |
| 30–40 year zero lock-in (plain-text JSONL/CSV + Beancount/hledger) | Local | Platform lock-in | **Yes** (100% offline, plain-text in & out) |
| Exact decimal math + property-tested invariants | Float drift | Closed source | **Yes** (`rust_decimal` + `proptest`) |
| Optional AI agent integration with privacy redaction (`--redact`) | No | No | **Yes** (`lotkit mcp` + `"redact": true`) |

---

## Stateful Mutations Handled Deterministically

1. **AMIT Cost-Base Adjustments & CGT Event E10** — Applies signed annual AMMA per-unit adjustments across every held parcel; when cumulative decreases hit `$0`, clamps cost base to `$0` and emits an immediate **CGT Event E10** capital gain.
2. **Return of Capital (RoC)** — Reduces held parcel book value/cost base (e.g., Canadian/US REITs & trusts) and realizes excess gains when cost base floors at zero.
3. **DRP Micro-Parcels & Residual Cash** — Tracks every dividend reinvestment with its own 12-month CGT discount clock while accumulating uninvested residual cents.
4. **Splits, Consolidations, Delisted Mergers & Demergers** — Scales quantities by exact rational ratios, migrates acquired/delisted tickers (`HSE.TO → CVE.TO`) under scrip-for-scrip rollover, and splits demerger cost bases (`weights == 1`) while conserving total cost base and original acquisition dates.
5. **ATO Loss-Before-Discount Ordering** — Offsets current-year and carried-forward capital losses against non-discountable `<12mo` gains *before* 50%-discounted `>12mo` gains.

---

<details>
<summary><strong>More CLI Examples (AMMA CSV merge, Canadian RoC/Demerger, Redaction & Plain-Text Exports)</strong></summary>

```bash
# Privacy-safe redacted output (replaces tickers/brokers/lot IDs with ASSET_01, PLATFORM_01, LOT_001)
lotkit status --events examples/au_etf_amit_5yr.jsonl --redact

# Merge an annual AMMA cost-base adjustment CSV onto any broker/CSV/JSONL trade log
lotkit status --events trades.csv --amma amma_2025.csv --method min-cgt

# Canadian RoC + 4:1 split + delisted merger (HSE.TO -> CVE.TO) + 70/30 demerger
lotkit verify --events examples/ca_roc_and_merger.jsonl
lotkit tax-report --events examples/ca_roc_and_merger.jsonl

# Export non-destructively to Beancount, hledger, or JSON
lotkit export --events examples/au_etf_amit_5yr.jsonl --to beancount
lotkit export --events examples/au_etf_amit_5yr.jsonl --to hledger
lotkit export --events examples/au_etf_amit_5yr.jsonl --to json
```

</details>

<details>
<summary><strong>Optional Read-Only MCP Server & Agent Skill (Local or Redacted Cloud AI)</strong></summary>

`lotkit mcp` speaks line-delimited JSON-RPC 2.0 over stdio (`protocolVersion: "2024-11-05"`) with zero network access:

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

Tools exposed: `lotkit_status`, `lotkit_tax_report`, `lotkit_what_if_sell`, `lotkit_verify` (pass `"redact": true` on any tool call to anonymize tickers, platforms, and parcel IDs before output reaches a cloud model). Bundled agent skill: [`skills/lotkit/SKILL.md`](skills/lotkit/SKILL.md).

</details>

## Verification & Trust Posture

- **Exact Base-10 Arithmetic:** `rust_decimal::Decimal` across all quantities, prices, FX rates, fees, and tax schedules—never `f64`.
- **Panic-Free Production Builds:** `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` + `cargo clippy --workspace --all-targets -- -D warnings`.
- **Property-Based Invariants:** See [`crates/lotkit-core/tests/invariants.rs`](crates/lotkit-core/tests/invariants.rs) (cost-base conservation across splits/demergers, AMIT `E10` zero-floor conservation, ATO 12-month leap-day boundaries, and `MIN_CGT` optimality).
- **Cryptographic Source Anchoring:** `lotkit verify` emits `BLAKE3` digests of all input files.
- **100% Local & Offline:** Zero network calls, zero telemetry, Apache-2.0 licensed.

> **Disclaimer:** `lotkit` is deterministic tax-accounting software for calculation and record-keeping only; it is not licensed financial or tax advice.

## License

[Apache License, Version 2.0](LICENSE) · See [CHANGELOG.md](CHANGELOG.md) and [CONTRIBUTING.md](CONTRIBUTING.md).
