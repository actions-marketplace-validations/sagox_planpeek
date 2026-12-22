# Changelog

All notable changes to `planpeek` are documented in this file.

## [0.2.1] - 2026-12-22

### Fixed
- **Limit-capped over-estimation skew:** Propagate `limit_cap` from `Limit` nodes down through streaming operators (and `Sort` top-N nodes, resetting at non-streaming barriers) in `analyzer.rs` and `flame.rs` so `Limit`-truncated `Index Scan` / `Sort` nodes are no longer flagged as planner row-misestimates. `planpeek check fixtures/pg_after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000` now exits `0` with `1.0x` skew while `fixtures/pg_before.json` continues to report the `142000x` `Seq Scan` under-estimate.
- **Playground UI polish:** Removed literal backticks around `connect-src 'self'` in `web/index.html`.
- **Docs & preview SVGs:** Regenerated `docs/diff-preview.svg` (`Max Row Skew: 142000.0x -> 1.0x`) and `docs/flamegraph-preview.svg`, added the `skills.sh` badge, and updated the Related Local-First Tools footer (`slide-deck-skill`, `devpad` 7.2 MB).

## [0.2.0] - 2026-12-22

### Added
- Offline SQL & Prisma migration auditor (`planpeek scan`) with `--strict`, `--fail-on-warn`, and `--max-issues` CI gates.
- Visual Before/After Plan Diff SVG (`planpeek diff --out diff.svg`) and WebAssembly diff tab.
- Extended advisor diagnostics for non-sargable filters, high-loop `Nested Loop` amplification, and `Sort`/`Hash` memory spills.
- Offline MCP 2.x stdio server (`2025-11-25`, `2025-03-26`, `2024-11-05`) and multi-harness plugin manifests.

## [0.1.0] - 2026-12-21

### Added
- Initial release: zero-dependency Rust core (`std`-only), CLI, flamegraph SVG generator, Rust-WASM playground, and GitHub Action.
