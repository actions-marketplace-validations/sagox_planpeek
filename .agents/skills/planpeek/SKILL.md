---
name: planpeek
description: Offline SQL migration & schema auditor, EXPLAIN ANALYZE diagnostics, flamegraph/diff SVG generator, and CREATE INDEX CONCURRENTLY advisor for PostgreSQL, SQLite, and DuckDB. Activate when auditing *.sql/*.prisma migrations, debugging slow SQL queries, analyzing EXPLAIN plans, comparing before/after query plans, or generating index recommendations without database credentials.
---
# planpeek — Offline SQL Migration Auditor & Query Plan Diagnostics

Use `planpeek` to audit SQL/Prisma migrations and diagnose slow SQL queries strictly offline (zero database credentials, zero network calls).

## CLI Quick Commands

```bash
# Audit *.sql, *.prisma, and migration files for blocking DDL locks, missing FK indexes, non-sargable predicates, OFFSET & SELECT *
planpeek scan . --fail-on-warn
planpeek scan db/migrations --format json --strict

# Auto-detect EXPLAIN format (PostgreSQL JSON/text, SQLite EXPLAIN QUERY PLAN, DuckDB JSON)
pbpaste | planpeek
planpeek analyze plan.json --format json --share-url

# Compare before vs after EXPLAIN plans and render visual diff SVG (exits 2 on regression)
planpeek diff before.json after.json --out diff.svg --fail-on-regression 10

# Enforce CI thresholds on seeded benchmark plans
planpeek check after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000

# Render a standalone SVG flamegraph
planpeek flame plan.json --out flame.svg
```

## MCP 2.x Server Mode

Run `planpeek mcp` as a stdio MCP server (negotiates `2025-11-25`, `2025-03-26`, `2024-11-05`) exposing 6 deterministic tools:
- `scan_sql_migrations` — Zero-config auditor for `*.sql`, `*.prisma`, and migration directories (or inline `sql`) detecting non-sargable predicates, missing FK indexes, blocking DDL locks, unbounded `OFFSET`, and `SELECT *`.
- `analyze_explain_plan` — Exclusive/inclusive node timings, row-estimate skew, non-sargable filter expressions, Nested Loop amplification (`loops >= 100`), Sort/Hash batch spills, and `CREATE INDEX CONCURRENTLY` candidates.
- `diff_explain_plans` — Before/after execution latency, cost, buffer reads, and scan strategy comparison.
- `generate_diff_svg` — Self-contained visual Before/After plan comparison SVG.
- `suggest_indexes` — Equality -> range -> sort composite index DDL extraction.
- `generate_flamegraph_svg` — Self-contained SVG flamegraph output.

## Diagnostic Workflow

1. Run `scan_sql_migrations` on the repo (`path: "."`) to catch unindexed foreign keys, blocking `CREATE INDEX` without `CONCURRENTLY`, unsafe `ADD COLUMN ... NOT NULL`, and non-sargable `WHERE` clauses before deploy.
2. For slow runtime queries, capture `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` (preferred) or text `EXPLAIN ANALYZE` and run `analyze_explain_plan`.
3. Prioritize fixes in order:
   - **Row misestimates (`>=10x`) / Nested Loop amplification**: Recommend `ANALYZE <table>;` or `CREATE STATISTICS` on correlated filter columns.
   - **Non-sargable filters (`LOWER(col)`, `LIKE '%...'`, `DATE(col)`)**: Recommend expression indexes, `pg_trgm` GIN indexes, or half-open range rewrites.
   - **Sequential scans / disk sorts / hash multi-batching**: Recommend the generated `CREATE INDEX CONCURRENTLY` candidate or `SET LOCAL work_mem`.
4. Re-capture `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` after indexing and verify improvement via `diff_explain_plans` and `generate_diff_svg`.
