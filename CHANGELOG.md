# Changelog

All notable changes to `lotkit` are documented in this file.

## [0.1.0] - 2026-12-29

### Added
- `lotkit-core`: deterministic `rust_decimal` replay engine for `Open`, `Buy`, `Drp`, `Sell`, `Split`, `AmitCostBaseAdj` (with CGT Event `E10` zero-floor trigger), `ReturnOfCapital`, `MergerDelist`, and `Demerger`.
- ATO capital-loss ordering (offsetting non-discountable gains before 50%-discounted gains) and exact >12-calendar-month discount eligibility (including leap-year handling).
- `what-if` sell optimizer comparing `FIFO`, `LIFO`, `HIFO`, and `MIN_CGT` by `--units` or `--raise`.
- `lotkit-adapters`: JSONL, canonical CSV, Stake CSV, AMMA CSV, portfolio Markdown (`## Trades` + `## FX`), and Beancount / hledger / JSON / Markdown exporters.
- `lotkit-cli`: single-binary CLI, `--redact` privacy mode (`ASSET_01`, `PLATFORM_01`, `LOT_001`), BLAKE3 source verification, and dependency-free stdio MCP server (`lotkit mcp`).
- Prebuilt 3-OS GitHub Releases (Linux `x86_64`, macOS `arm64`, Windows `x86_64`) with `SHA256SUMS.txt`.
