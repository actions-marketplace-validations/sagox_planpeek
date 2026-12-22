[English](README.md) | 简体中文 | [日本語](README.ja.md)

# planpeek

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sagox-planpeek-fac00cef/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sagox-planpeek-fac00cef)
[![sagox/planpeek MCP server](https://glama.ai/mcp/servers/sagox/planpeek/badges/score.svg)](https://glama.ai/mcp/servers/sagox/planpeek)
[![skills.sh](https://img.shields.io/badge/skills.sh-planpeek-blue)](https://skills.sh/sagox/planpeek/planpeek)

**零数据库连接凭据，~3 ms 离线定位慢 SQL 迁移锁表风险、不可索引谓词与 `EXPLAIN` 性能瓶颈。**

仅 577 KB、零外部 Crate 依赖的纯 Rust 单文件工具：支持递归审计 `*.sql` / `*.prisma` 迁移文件（`planpeek scan`）、生成 `EXPLAIN ANALYZE` 火焰图与优化前后对比 SVG（`diff --out diff.svg`），并提供离线 **MCP 2.x** 服务与纯浏览器 **Rust-WASM** 沙盒（严格 `connect-src 'self'`）。

[在线 Rust-WASM 体验](https://sagox.github.io/planpeek/) · [Agent Skill](SKILL.md) · [基准测试](bench/run_bench.sh)

![planpeek 工作流演示](docs/screenshots/hero.gif)

---

## 核心能力 (`v0.2.1`)

1. **零配置 SQL / Schema / 迁移审计 (`planpeek scan <path>`):**
   - 自动递归扫描 `*.sql`、`*.prisma` 与迁移目录（跳过 `target/`、`node_modules/`、`.git/`）。
   - 检测生产阻塞 DDL 锁（缺少 `CONCURRENTLY` 的 `CREATE INDEX`、无 `DEFAULT` 的 `ADD COLUMN ... NOT NULL`、`ALTER TYPE`、`DROP COLUMN`）、缺失外键索引（`REFERENCES` / `FOREIGN KEY` / Prisma `@relation`）、不可索引谓词（`LOWER(col)`、`DATE(col)`、`EXTRACT`、`COALESCE`、列算术运算、`LIKE '%...'`）、深分页 `OFFSET >= 100` 与 `SELECT *`。
   - 直接输出可复制的 `CREATE INDEX CONCURRENTLY IF NOT EXISTS ...;` 修复 DDL，并支持 `--strict` / `--fail-on-warn` / `--max-issues`（退出码 `2` 用于 CI 门禁）。

2. **可视化执行计划 Diff SVG 与扩展诊断 (`planpeek diff --out diff.svg`):**
   - 在命令行与浏览器 WASM 沙盒的 Diff 标签页中直接渲染优化前后对比 SVG，直观展示耗时加速倍数（如 `534.1x`）、Shared Read 块变化与各算子耗时柱状对比。
   - 诊断引擎新增非 Sargable `Filter:` 检测、`Nested Loop` 高循环放大（`loops >= 100`）以及 `Sort` / `Hash` 多批次磁盘溢出（`Hash Batches > 1`）与 `work_mem` 调优建议。

![planpeek 前后对比 SVG](docs/diff-preview.svg)

![planpeek SVG 火焰图](docs/flamegraph-preview.svg)

---

## 快速安装

```bash
# Agent Skill (Claude Code, Codex, Cursor, OpenCode, Antigravity)
npx skills add sagox/planpeek

# Homebrew (macOS & Linux)
brew install sagox/tap/planpeek

# Linux / macOS 静态二进制一键安装（校验 SHA-256）
curl -fsSL https://raw.githubusercontent.com/sagox/planpeek/main/install.sh | sh

# 从源码编译（零外部 Crate 依赖，支持完全离线编译）
cargo install --git https://github.com/sagox/planpeek
```

---

## 四位一体的离线工作流

```bash
# 1. 离线审计 SQL 与 Prisma 迁移文件
planpeek scan fixtures/migrations/ --strict

# 2. 自动识别剪贴板或文件中的 EXPLAIN 计划
pbpaste | planpeek
planpeek analyze fixtures/pg_before.json --share-url

# 3. 对比优化前后计划并生成可视化 Diff SVG
planpeek diff fixtures/pg_before.json fixtures/pg_after.json --out diff.svg --fail-on-regression 10

# 4. 在 CI 中校验种子测试快照耗时与扫描行数
planpeek check fixtures/pg_after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000
```

### 浏览器 Rust-WASM 沙盒 & 离线 MCP 2.x

- 访问 [https://sagox.github.io/planpeek/](https://sagox.github.io/planpeek/) 可在本地浏览器内存中分析计划与查看前后对比 SVG，支持 `#plan=` URL Fragment 安全分享（`CSP: connect-src 'self'`）。
- `planpeek mcp` 支持 MCP `2025-11-25`、`2025-03-26` 与 `2024-11-05` 协议协商，提供 6 个确定性工具：`scan_sql_migrations`、`analyze_explain_plan`、`diff_explain_plans`、`generate_diff_svg`、`suggest_indexes`、`generate_flamegraph_svg`。

![planpeek Rust-WASM 沙盒](docs/screenshots/studio-live.png)

---

## 基准测试 (`bench/run_bench.sh`)

在 Linux `x86_64`（Intel Xeon @ 2.30 GHz）测得 `577 KB` Release 二进制实测数据：

| 场景 | `planpeek` (Rust) | Python 3 基线 | 加速比 |
|---|---:|---:|---:|
| `analyze` (`EXPLAIN` JSON 诊断) | **3.02 ms** (331 ops/s) | 38.11 ms | **12.6x** |
| `flame` (生成火焰图 SVG) | **3.11 ms** (321 ops/s) | 37.02 ms | **11.9x** |
| `diff` (前后对比 + `diff.svg`) | **3.15 ms** (317 ops/s) | 36.64 ms | **11.6x** |
| `scan` (SQL + Prisma 迁移审计) | **3.15 ms** (318 ops/s) | 35.79 ms | **11.4x** |

单进程 stdio MCP 吞吐：`scan_sql_migrations` **287.0 us/call** (`3,484 calls/sec`)，`generate_diff_svg` **654.3 us/call** (`1,528 calls/sec`)。

---

## 已知局限与非目标 (Limitations & Non-Goals)

1. **不连接真实数据库**：`planpeek` 完全离线运行，不读取 `pg_stats` 或现有 `pg_indexes`。静态 `scan` 与 `CREATE INDEX CONCURRENTLY` 建议基于 SQL/Prisma 文本与执行计划谓词启发式推导，上线前请结合表数据分布与现有索引确认。
2. **CI 计划对比依赖已填充数据的执行计划快照**：在空表 CI 数据库上运行 `EXPLAIN` 总会走 `Seq Scan`，请对种子测试或数据库分支导出的快照使用 `before-path`/`after-path`，对静态迁移文件使用 `scan-path`。

## 相关本地优先工具

- **[readme-visual-skill](https://github.com/sagox/readme-visual-skill)** — 离线 README 转换率审计（0–100）与深浅色自适应 SVG / 技术栈架构图生成器
- **[slide-deck-skill](https://github.com/sagox/slide-deck-skill)** — ~3 ms 将 Markdown 离线转为单文件 12 主题 HTML/PDF 演示文稿与 16:9 SVG
- **[devpad](https://github.com/sagox/devpad)** — 7.2 MB Go 单文件离线开发者工具箱（`pbpaste | devpad` 与 `127.0.0.1` 本地工作台）
- **[thinkxray](https://github.com/sagox/thinkxray)** — 零配置扫描本地 `~/.claude`、`~/.codex`、`~/.gemini` 会话日志，定位 Token 浪费与死循环

## 开源协议

[MIT](LICENSE)
