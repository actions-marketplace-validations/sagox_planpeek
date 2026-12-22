English | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

# planpeek

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sagox-planpeek-fac00cef/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sagox-planpeek-fac00cef)
[![sagox/planpeek MCP server](https://glama.ai/mcp/servers/sagox/planpeek/badges/score.svg)](https://glama.ai/mcp/servers/sagox/planpeek)
[![skills.sh](https://img.shields.io/badge/skills.sh-planpeek-blue)](https://skills.sh/sagox/planpeek/planpeek)

**Catch slow SQL migrations, non-sargable queries, and `EXPLAIN` bottlenecks offline in ~3 ms — zero DB credentials.**

577 KB single-binary Rust tool (`0` external crates) for auditing `*.sql`/`*.prisma` migrations (`planpeek scan`), rendering `EXPLAIN ANALYZE` flamegraphs and visual plan diffs (`diff --out diff.svg`), and running an offline **MCP 2.x** server or browser **Rust-WASM** playground (`connect-src 'self'`).

[Live Rust-WASM Playground](https://sagox.github.io/planpeek/) · [Agent Skill](SKILL.md) · [Benchmarks](bench/run_bench.sh)

![planpeek 4-step workflow](docs/screenshots/hero.gif)

---

## Why Teams Use `planpeek`

- **Zero-Config Migration & Query Auditor (`planpeek scan`):** Walks `*.sql`, `*.prisma`, and migration directories offline to catch blocking `CREATE INDEX` (without `CONCURRENTLY`), unsafe `ADD COLUMN ... NOT NULL` without `DEFAULT`, `ALTER TYPE` / `DROP COLUMN` locks, unindexed foreign keys, non-sargable `WHERE`/`ON` predicates (`LOWER(col)`, `DATE(col)`, `EXTRACT`, `COALESCE`, arithmetic, `LIKE '%...'`), deep `OFFSET >= 100`, and `SELECT *`.
- **Visual Plan Diff & Flamegraph SVGs (`diff --out` / `flame --out`):** Compare before/after `EXPLAIN` plans in terminal, Markdown, JSON, or self-contained dark-mode SVG showing latency speedup (`534.1x`), buffer read delta, and per-operator bars.
- **Extended Optimization Advisor:** Pinpoints row-estimate skew (`>= 10x`), non-sargable `Filter:` expressions, high-loop `Nested Loop` amplification (`loops >= 100`), external `Sort` spills, and multi-batch `Hash` spills (`Hash Batches > 1`) with copyable `CREATE INDEX CONCURRENTLY` and `SET LOCAL work_mem` fixes.
- **Strict Zero-Upload Privacy:** No database connection strings, no SaaS uploads, no telemetry. Browser playground runs `planpeek.wasm` in RAM under `connect-src 'self'`.

---

## Quick Demo

### 1. Audit SQL & Prisma Migrations Offline (`planpeek scan`)

```console
$ planpeek scan fixtures/migrations/ --strict
planpeek scan — fixtures/migrations/ | files: 3 | statements: 11 | issues: 10 (crit=2 warn=8 info=0)

Findings:
  [CRIT] 001_create_orders.sql:25 (blocking-create-index) — CREATE INDEX without CONCURRENTLY blocks production writes
         Fix: CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_created_at ON orders (created_at);
  [CRIT] 002_alter_and_queries.sql:3 (unsafe-not-null-add) — ALTER TABLE `orders` ADD NOT NULL column without DEFAULT
  [WARN] 001_create_orders.sql:21 (missing-fk-index) — Unindexed foreign key (org_id) on `orders` -> `orgs`
         Fix: CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_org_id ON orders (org_id);
  [WARN] 002_alter_and_queries.sql:8 (non-sargable-predicate) — Non-sargable `LOWER(email)` predicate on `orders`
         Fix: CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_lower_email ON orders (LOWER(email));
  [WARN] 002_alter_and_queries.sql:10 (leading-wildcard-like) — Leading-wildcard `LIKE '%...'` on `orders.slug` bypasses B-tree indexes
         Fix: CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_slug_trgm ON orders USING gin (slug gin_trgm_ops);
  [WARN] 002_alter_and_queries.sql:12 (unbounded-offset) — Deep pagination `OFFSET 1200` scans & discards 1200+ rows
  [WARN] schema.prisma:18 (missing-fk-index) — Prisma model `Order` relation (orgId) -> `Org` has no @@index
```

### 2. Visual Before / After Plan Diff (`planpeek diff --out`)

```bash
planpeek diff fixtures/pg_before.json fixtures/pg_after.json --out docs/diff-preview.svg --fail-on-regression 10
# planpeek diff — Improved: 1842.65 ms -> 3.45 ms (-99.8%, 534.1x faster)
```

![planpeek Visual Plan Diff SVG](docs/diff-preview.svg)

### 3. Diagnose `EXPLAIN ANALYZE` & Render Flamegraph

```console
$ pbpaste | planpeek
planpeek — PostgreSQL (JSON) | total: 1842.65 ms | nodes: 3 | max row skew: 142000.0x | buffers hit=412 read=18450

Top Hotspots (by self time):
  - Seq Scan on orders                   self=1590.42 ms ( 86.3%)  est=1 act=142000  loops=1 [142000x skew]
  - Sort                                 self= 251.49 ms ( 13.7%)  est=142000 act=50  loops=1

Index Candidates (heuristic DDL — verify pg_stats/existing indexes):
  CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_org_id_status_created_at ON orders (org_id, status, created_at);
```

![planpeek SVG Flamegraph](docs/flamegraph-preview.svg)

---

## Install

```bash
# Agent Skill (Claude Code, Codex, Cursor, OpenCode, Antigravity)
npx skills add sagox/planpeek

# Homebrew (macOS & Linux)
brew install sagox/tap/planpeek

# Linux / macOS static release binary (verifies SHA-256)
curl -fsSL https://raw.githubusercontent.com/sagox/planpeek/main/install.sh | sh

# Build from source (0 external crates — compiles offline with Cargo)
cargo install --git https://github.com/sagox/planpeek
```

---

## Four Surfaces, One `std`-Only Rust Core

### 1. Offline CLI (`scan`, `analyze`, `flame`, `diff`, `check`)

```bash
# Audit SQL/Prisma files & fail CI if issues exist
planpeek scan . --fail-on-warn
planpeek scan db/migrations --format json --max-issues 0

# Auto-detect EXPLAIN format from stdin or file (strips psql borders/line-wraps)
pbpaste | planpeek
planpeek analyze fixtures/pg_before.json --share-url

# Render flamegraph or before/after diff SVG
planpeek flame fixtures/pg_before.json --out flamegraph.svg
planpeek diff fixtures/pg_before.json fixtures/pg_after.json --out diff.svg --fail-on-regression 10

# Gate seeded CI benchmarks
planpeek check fixtures/pg_after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000
```

### 2. Zero-Upload Rust-WASM Playground

Open [https://sagox.github.io/planpeek/](https://sagox.github.io/planpeek/) to inspect plans and visual before/after diffs entirely in browser RAM (`CSP: connect-src 'self'`).

![planpeek Rust-WASM Studio](docs/screenshots/studio-live.png)

- Share any plan safely via URL fragment (`#plan=...`) — the query plan never leaves your browser.
- Toggle between **Analyze & Flamegraph** and **Before / After Diff** with 1-click `CREATE INDEX` copy and SVG download.

### 3. Offline MCP 2.x Server (`planpeek mcp`) & Multi-Harness Plugins

Includes native manifests for Claude Code (`.claude-plugin/plugin.json`), Codex (`.codex-plugin/plugin.json`), Cursor (`.cursor-plugin/plugin.json`), Antigravity (`.agents/skills/planpeek/`), and `mcp_config.json` / `.mcp.json`.

```json
{
  "mcpServers": {
    "planpeek": {
      "command": "planpeek",
      "args": ["mcp"]
    }
  }
}
```

Negotiates MCP protocol versions `2025-11-25`, `2025-03-26`, and `2024-11-05`, exposing 6 deterministic tools:
- `scan_sql_migrations` — Zero-config auditor for `*.sql`, `*.prisma`, and migration directories (or inline `sql`).
- `analyze_explain_plan` — Timings, row skew, non-sargable filters, Nested Loop amplification (`>= 100` loops), Sort/Hash batch spills, and index DDL.
- `diff_explain_plans` — Before/after latency, cost, buffer reads, and node status changes.
- `generate_diff_svg` — Self-contained visual Before/After plan comparison SVG.
- `suggest_indexes` — Equality -> range -> sort composite index DDL extraction.
- `generate_flamegraph_svg` — Self-contained SVG flamegraph.

### 4. Artifact & Migration GitHub Action

Run `planpeek` in pull requests to audit migrations (`scan-path`) or diff seeded `EXPLAIN` snapshots (`before-path` / `after-path`):

```yaml
- name: Audit SQL migrations & diff query plans
  uses: sagox/planpeek@v0.2.1
  with:
    scan-path: db/migrations
    scan-fail-on-warn: "true"
```

---

## Benchmarks

Measured with [`bench/run_bench.sh`](bench/run_bench.sh) on Linux `x86_64` (Intel Xeon @ 2.30 GHz), release binary `577 KB` (`590,656` bytes), `0` external crates:

| Workload | `planpeek` (Rust) | Python 3 Baseline | Speedup |
|---|---:|---:|---:|
| `analyze` (`EXPLAIN` JSON -> diagnostics + DDL) | **3.02 ms** (331 ops/s) | 38.11 ms | **12.6x faster** |
| `flame` (`EXPLAIN` JSON -> flamegraph SVG) | **3.11 ms** (321 ops/s) | 37.02 ms | **11.9x faster** |
| `diff` (before/after -> diff + `diff.svg`) | **3.15 ms** (317 ops/s) | 36.64 ms | **11.6x faster** |
| `scan` (SQL + Prisma migrations audit) | **3.15 ms** (318 ops/s) | 35.79 ms | **11.4x faster** |

Single-process stdio MCP throughput (500 calls/tool): `scan_sql_migrations` **287.0 us/call** (`3,484 calls/sec`), `generate_flamegraph_svg` **397.1 us/call** (`2,518 calls/sec`), `analyze_explain_plan` **489.0 us/call** (`2,045 calls/sec`), `generate_diff_svg` **654.3 us/call** (`1,528 calls/sec`).

---

## Supported Plan & Schema Formats

| Engine / Format | Input | Metrics & Checks |
|---|---|---|
| PostgreSQL 13–18 | `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` & text `EXPLAIN` | Inclusive/self ms, loops, row skew, non-sargable filters, `Sort`/`Hash` spills, buffers |
| SQLite | `EXPLAIN QUERY PLAN` (tree & pipe-delimited) | Full table `SCAN` vs index `SEARCH`, `USE TEMP B-TREE` |
| DuckDB | `EXPLAIN (ANALYZE, FORMAT JSON)` | Operator timing, cardinality, estimated cardinality, filters |
| SQL & Prisma (`scan`) | `*.sql`, `*.prisma`, `*.ddl`, migration files | Blocking DDL locks, missing FK indexes, non-sargable `WHERE`/`ON`, `OFFSET`, `SELECT *` |

---

## Limitations & Non-Goals

1. **No live database connections:** `planpeek` never connects to PostgreSQL, SQLite, or DuckDB. Static `scan` and `EXPLAIN` analysis operate solely on local files and plan output without reading `pg_stats`, `pg_indexes`, or row counts.
2. **Heuristic static SQL & index advisor:** `scan` parses standard PostgreSQL/SQL DDL and Prisma models statically without a full database catalog; verify generated `CREATE INDEX CONCURRENTLY` DDL against existing indexes, column selectivity, and write overhead before running in production.
3. **CI plan diffs require seeded snapshots:** Running `EXPLAIN` against an empty 0-row CI database will always show `Seq Scan`. Use `before-path`/`after-path` on snapshots captured from seeded fixtures or ephemeral database branches, and use `scan-path` for static migration safety gates.

---

## Related Local-First Tools

- **[readme-visual-skill](https://github.com/sagox/readme-visual-skill)** — Audit READMEs (0–100) and generate adaptive dark/light SVG heroes, stack-icon flows, and benchmark cards
- **[slide-deck-skill](https://github.com/sagox/slide-deck-skill)** — Single-file 12-theme HTML/PDF decks & 16:9 SVGs from Markdown in ~3 ms
- **[devpad](https://github.com/sagox/devpad)** — 7.2 MB Go single-binary offline developer workbench (`pbpaste | devpad` + `127.0.0.1` UI)
- **[thinkxray](https://github.com/sagox/thinkxray)** — Zero-config X-Ray for local `~/.claude`, `~/.codex`, and `~/.gemini` agent token burn & loops

## License

[MIT](LICENSE)
