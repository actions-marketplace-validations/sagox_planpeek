---
name: planpeek
description: Offline SQL EXPLAIN ANALYZE diagnostics, flamegraph generation, plan diffing, and CREATE INDEX CONCURRENTLY advisor for PostgreSQL, SQLite, and DuckDB. Activate when debugging slow SQL queries, analyzing EXPLAIN plans, comparing before/after query plans, or generating index recommendations without database credentials.
---
# planpeek — Offline SQL Query Plan Diagnostics

Use `planpeek` to diagnose slow SQL queries strictly offline from pasted or exported `EXPLAIN` output (zero database credentials, zero network calls).

## CLI Quick Commands

```bash
# Auto-detect format (PostgreSQL JSON/text, SQLite EXPLAIN QUERY PLAN, DuckDB JSON)
pbpaste | planpeek
planpeek analyze plan.json --format json --share-url

# Compare before vs after EXPLAIN plans (exits 2 on regression)
planpeek diff before.json after.json --fail-on-regression 10

# Enforce CI thresholds on seeded benchmark plans
planpeek check after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000

# Render a standalone SVG flamegraph
planpeek flame plan.json --out flame.svg
```

## MCP Server Mode

Run `planpeek mcp` as a stdio MCP server exposing 4 deterministic tools:
- `analyze_explain_plan` — Exclusive/inclusive node timings, row-estimate skew, disk spills, cold I/O, and `CREATE INDEX CONCURRENTLY` candidates.
- `diff_explain_plans` — Before/after execution latency, cost, buffer reads, and scan strategy comparison.
- `suggest_indexes` — Equality → range → sort composite index DDL extraction.
- `generate_flamegraph_svg` — Self-contained SVG flamegraph output.

## Diagnostic Workflow

1. Ask for or capture `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` (preferred) or text `EXPLAIN ANALYZE`.
2. Run `analyze_explain_plan` (or `planpeek analyze --format json`).
3. Prioritize fixes in order:
   - **Row misestimates (`>=10x`)**: Recommend `ANALYZE <table>;` or `CREATE STATISTICS` on correlated filter columns.
   - **Sequential scans with heavy filter discard / disk sorts**: Recommend the generated `CREATE INDEX CONCURRENTLY` candidate after checking existing indexes and column selectivity.
   - **Nested loop inner blowups**: Check outer cardinality estimates and inner join key index.
4. Re-capture `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` after indexing and verify improvement via `diff_explain_plans`.
