---
name: lotkit
description: Deterministic open-source cost-base, AMIT/RoC, corporate-action, and tax-optimal parcel engine (CLI + stdio MCP). Use whenever calculating capital gains, open tax lots, AMMA/RoC cost-base adjustments, DRP micro-parcels, corporate mergers/demergers, or what-if sell tax minimization instead of doing mental or LLM arithmetic.
---

# lotkit — Deterministic Parcel & CGT Engine

Never compute multi-year cost bases, AMIT/RoC adjustments, CGT discounts, loss ordering, or parcel picks in LLM prose or ad-hoc floating-point scripts. Delegate all parcel math to `lotkit` (exact `rust_decimal` base-10 arithmetic) via CLI or its stdio MCP server.

## When to Use

- Inspecting current holdings, open tax parcels, remaining adjusted cost bases, and DRP residual cash (`status` / `lotkit_status`).
- Generating financial-year CGT summaries with ATO loss ordering (losses applied to non-discountable gains before 50%-discounted `>12mo` gains), carry-forward losses, and CGT Event E10 gains (`tax-report` / `lotkit_tax_report`).
- Comparing `FIFO`, `LIFO`, `HIFO`, and `MIN_CGT` before selling shares or raising a target cash amount (`what-if` / `lotkit_what_if_sell`).
- Exporting reconciled entries to plain-text accounting (`beancount`, `hledger`, or canonical JSON).
- Verifying source-file integrity and replay soundness with BLAKE3 digests (`verify` / `lotkit_verify`).

## Core Rules for Agents

1. **Verify inputs first:** Run `lotkit verify` (or `lotkit_verify`) before quoting balances or tax numbers so the source ledger's BLAKE3 digest, event count, and open parcel count are anchored.
2. **Never invent FX rates or AMMA statements:** If `lotkit` returns `MissingFxRate`, supply the exact historical FX table (`--fx`) rather than guessing an approximate exchange rate. Merge annual AMMA cost-base CSVs via `--amma <path>`.
3. **Never substitute mental math for `what-if`:** Always call `lotkit what-if` / `lotkit_what_if_sell` with exact `--date`, `--price`, `--units` or `--raise`, `--fee`, and `--marginal-rate`.
4. **Surface assumptions clearly:** State the parcel method (`fifo`, `lifo`, `hifo`, `min_cgt`), carry-forward loss applied, marginal tax rate used, and note that `lotkit` output is deterministic accounting computation—not licensed tax or financial advice.

## CLI Quick Reference

```bash
# Verify ledger replay and print BLAKE3 source digest
lotkit verify --events examples/au_etf_amit_5yr.jsonl

# Current portfolio status (Markdown or --json)
lotkit status --events examples/au_etf_amit_5yr.jsonl
lotkit status --events portfolio.csv --amma amma_fy25.csv --method min-cgt --json

# Financial-year CGT report (with optional prior carry-forward capital loss)
lotkit tax-report --events examples/au_etf_amit_5yr.jsonl --fy FY2024-25 --carry-forward-loss 500

# What-if sell simulation comparing FIFO, LIFO, HIFO, and MIN_CGT
lotkit what-if \
  --events examples/stake_usd_min_cgt.jsonl \
  --fx examples/fx_aud.json \
  --symbol NVDA \
  --date 2026-04-15 \
  --price 260.00 \
  --units 50 \
  --fee 10.00 \
  --marginal-rate 0.37

# Raise a target net cash amount instead of fixed units
lotkit what-if \
  --events examples/stake_usd_min_cgt.jsonl \
  --fx examples/fx_aud.json \
  --symbol NVDA \
  --date 2026-04-15 \
  --price 260.00 \
  --raise 10000 \
  --marginal-rate 0.37

# Export reconciled transactions to Beancount, hledger, or JSON
lotkit export --events examples/au_etf_amit_5yr.jsonl --to beancount
lotkit export --events examples/au_etf_amit_5yr.jsonl --to hledger
```

Supported `--format` values: `auto` (default, infers from extension), `jsonl`, `csv`, `portfolio-md`, `stake`.

## MCP Server Configuration

Run `lotkit mcp` as a local line-delimited JSON-RPC 2.0 stdio server (`protocolVersion: "2024-11-05"`):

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

### Exposed MCP Tools

| Tool | Purpose | Key Inputs |
| --- | --- | --- |
| `lotkit_status` | Replay ledger and return open parcels, cost bases, and holdings summary | `events_path`, optional `fx_path`, `amma_path`, `format`, `config_md`, `method` |
| `lotkit_tax_report` | Generate FY CGT summaries with ATO loss ordering and E10 gains | `events_path`, optional `fy`, `carry_forward_loss`, `fx_path`, `amma_path`, `format`, `config_md`, `method` |
| `lotkit_what_if_sell` | Compare `FIFO`, `LIFO`, `HIFO`, and `MIN_CGT` parcel picks and tax savings | `events_path`, `symbol`, `date`, `price`, `units` or `raise`, optional `fee`, `marginal_rate`, `fx_path`, `amma_path`, `format`, `config_md` |
| `lotkit_verify` | Validate deterministic replay and return BLAKE3 digest + counts | `events_path`, optional `fx_path`, `amma_path`, `format`, `config_md`, `method` |
