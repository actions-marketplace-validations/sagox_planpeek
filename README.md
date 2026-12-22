# planpeek

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sagox-planpeek-fac00cef/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sagox-planpeek-fac00cef)

**474 KB single-binary, zero-dependency SQL `EXPLAIN ANALYZE` flamegraph, row-misestimate detector, plan diff, and `CREATE INDEX` advisor — running 100% offline.**

[Live Rust-WASM Playground](https://sagox.github.io/planpeek/) · [中文文档](README.zh-CN.md) · [Agent Skill](SKILL.md)

![planpeek SVG Flamegraph](docs/flamegraph-preview.svg)

No database credentials. No SaaS uploads. No Node/Python runtime. Pipe `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`, PostgreSQL text plans, SQLite `EXPLAIN QUERY PLAN`, or DuckDB JSON straight into `planpeek` — or inspect plans in your browser via WebAssembly (`connect-src 'self'`).

```console
$ pbpaste | planpeek
planpeek — PostgreSQL (JSON) | total: 1842.65 ms | nodes: 3 | max row skew: 142000.0x | buffers hit=412 read=18450
Planning: 0.48 ms | Execution: 1842.65 ms

Top Hotspots (by self time):
  - Seq Scan on orders                   self=1590.42 ms ( 86.3%)  est=1 act=142000  loops=1 [142000x skew]
  - Sort                                 self= 251.49 ms ( 13.7%)  est=142000 act=50  loops=1 [2840x skew]
  - Limit                                self=   0.28 ms (  0.0%)  est=50 act=50  loops=1

Diagnostics:
  [CRIT] 142000x row under-estimated on Seq Scan on orders
         Fix: Run `ANALYZE orders;` or add extended statistics (`CREATE STATISTICS`) on correlated filter columns.
  [CRIT] Sort/hash spilled to disk at Sort (external merge, 51400 kB, 6425 temp blocks written)

Index Candidates (heuristic DDL — verify pg_stats/existing indexes):
  CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_org_id_status_created_at ON orders (org_id, status, created_at);
```

---

## Install

```bash
# Agent Skill (Claude Code, Codex, Cursor, OpenCode)
npx skills add sagox/planpeek

# Homebrew (macOS & Linux)
brew install sagox/tap/planpeek

# Linux / macOS static release binary (verifies SHA-256)
curl -fsSL https://raw.githubusercontent.com/sagox/planpeek/main/install.sh | sh

# Build from source (0 external crates — compiles offline with Cargo)
cargo install --git https://github.com/sagox/planpeek
```

---

## Four Surfaces, One Rust Core

### 1. Offline CLI (`analyze`, `flame`, `diff`, `check`)

```bash
# Auto-detect format from stdin or file (strips psql borders/line-wraps automatically)
pbpaste | planpeek
planpeek analyze fixtures/pg_before.json --share-url

# Render a self-contained interactive SVG flamegraph
planpeek flame fixtures/pg_before.json --out flamegraph.svg

# Compare before vs after plans and exit 2 if latency regresses > 10%
planpeek diff fixtures/pg_before.json fixtures/pg_after.json --fail-on-regression 10
# planpeek diff — Improved: 1842.65 ms -> 3.45 ms (-99.8%, 534.1x faster)

# Gate seeded CI benchmarks
planpeek check fixtures/pg_after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000
```

### 2. Zero-Upload Rust-WASM Playground

Open [https://sagox.github.io/planpeek/](https://sagox.github.io/planpeek/) to inspect plans entirely in browser memory (`CSP: connect-src 'self'`).

- Share any plan safely via URL fragment (`#plan=...`) — the query plan never leaves your browser or hits a server.
- Switch between **Analyze & Flamegraph** and **Before / After Diff** with 1-click `CREATE INDEX` copy and SVG download.

### 3. Offline MCP Server (`planpeek mcp`) & Agent Skill

Give Claude Code, Codex, or Cursor deterministic SQL plan analysis without handing over production database credentials:

```bash
# Install the Agent Skill
npx skills add sagox/planpeek
```

Add `planpeek` to your MCP client config (`claude_desktop_config.json`, `.mcp.json`, or Cursor):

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

Exposed MCP tools:
- `analyze_explain_plan` — Exclusive/inclusive timings, row misestimates, disk spills, cold I/O, and `CREATE INDEX` candidates.
- `diff_explain_plans` — Before/after latency, planner cost, buffer reads, and node status changes.
- `suggest_indexes` — Equality-before-range-before-sort composite index DDL extraction.
- `generate_flamegraph_svg` — Self-contained SVG flamegraph.

#### Glama MCP Server Directory

Browse `planpeek`'s MCP tools, quality checks, or inspect it online via the [Glama MCP Server Listing](https://glama.ai/mcp/servers/sagox/planpeek):

[![sagox/planpeek MCP server](https://glama.ai/mcp/servers/sagox/planpeek/badges/score.svg)](https://glama.ai/mcp/servers/sagox/planpeek)

### 4. Artifact-Based GitHub Action

Compare `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` snapshots exported by your seeded integration tests, benchmark suite, or ephemeral database branch:

```yaml
- name: Diff query plan against baseline
  uses: sagox/planpeek@v0.1.1
  with:
    before-path: artifacts/explain-main.json
    after-path: artifacts/explain-pr.json
    fail-on-regression: "15"
    comment-pr: "true"
    github-token: ${{ github.token }}
```

---

## Supported Plan Formats

| Engine | Input Format | Metrics Extracted |
|---|---|---|
| PostgreSQL 13–18 | `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` & plain `FORMAT JSON` | Inclusive/self ms, `Actual Loops`, row skew, `Filter`, `Sort Key`, `Disk` spills, `Shared Hit/Read` |
| PostgreSQL 13–18 | Text `EXPLAIN ANALYZE` / `EXPLAIN` (including `psql` borders) | Indented operator tree, costs, actual timings, buffers, filters, sort space |
| SQLite | `EXPLAIN QUERY PLAN` (tree & pipe-delimited) | Full table `SCAN` vs index `SEARCH`, `USE TEMP B-TREE` |
| DuckDB | `EXPLAIN (ANALYZE, FORMAT JSON)` | Operator timing, cardinality, estimated cardinality, table filters |

---

## Limitations & Non-Goals

1. **No live database connections:** `planpeek` never connects to PostgreSQL, SQLite, or DuckDB. Run `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` in your SQL client or test suite and pass the output to `planpeek`.
2. **Heuristic index advisor:** `CREATE INDEX CONCURRENTLY` candidates are synthesized solely from filter, join, and sort expressions visible in the plan. `planpeek` does not query `pg_stats` or `pg_indexes`, so always check existing indexes, column cardinality, and write overhead before applying DDL in production.
3. **CI Action requires real plan snapshots:** Running `EXPLAIN` against an empty 0-row CI database will always show `Seq Scan`. Use `sagox/planpeek` in CI on snapshots captured from seeded fixtures, production-like anonymized snapshots, or database branches.

---

## Related Local-First Tools

- **[readme-visual-skill](https://github.com/sagox/readme-visual-skill)** — Audit READMEs (0–100) and generate adaptive dark/light SVG heroes, stack-icon flows, and benchmark cards
- **[devpad](https://github.com/sagox/devpad)** — 7.1 MB Go single-binary offline developer workbench (`pbpaste | devpad` + `127.0.0.1` UI)
- **[thinkxray](https://github.com/sagox/thinkxray)** — Zero-config X-Ray for local `~/.claude`, `~/.codex`, and `~/.gemini` agent token burn & loops

## License

[MIT](LICENSE)
