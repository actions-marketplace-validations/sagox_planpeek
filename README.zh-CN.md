# planpeek

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sagox-planpeek-fac00cef/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sagox-planpeek-fac00cef)

**仅 474 KB、零外部依赖的单文件 SQL `EXPLAIN ANALYZE` 火焰图、行数误判检测、执行计划 Diff 与索引建议工具（100% 离线运行）。**

[在线 Rust-WASM 体验](https://sagox.github.io/planpeek/) · [English README](README.md) · [Agent Skill](SKILL.md)

![planpeek SVG 火焰图](docs/flamegraph-preview.svg)

无需数据库连接串，无需上传 SQL 到第三方 SaaS，无需安装 Node/Python。将 PostgreSQL `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`、文本格式 `EXPLAIN ANALYZE`、SQLite `EXPLAIN QUERY PLAN` 或 DuckDB JSON 管道输入 `planpeek`，或在浏览器端直接用 WebAssembly 解析（严格 `connect-src 'self'`，零网络请求）。

---

## 快速安装

```bash
# Homebrew (macOS & Linux)
brew install sagox/tap/planpeek

# Linux / macOS 一键安装（校验 SHA-256）
curl -fsSL https://raw.githubusercontent.com/sagox/planpeek/main/install.sh | sh

# 从源码编译（零外部 Crate 依赖）
cargo install --git https://github.com/sagox/planpeek
```

---

## 四位一体的离线工作流

1. **命令行诊断 (`pbpaste | planpeek` / `analyze` / `flame` / `diff` / `check`)**
   - 自动识别格式并剥离 `psql` 表格边框与 `+` 换行符。
   - 按 `Actual Loops` 精确计算每个算子的**独占耗时 (`self_ms`)** 与**总耗时 (`inclusive_ms`)**，并正确拆分 PostgreSQL 累计 `Shared Hit/Read` 与 `Temp Written` 溢出。
   - 自动按 **等值列 → 范围列 → 排序列** 顺序生成可复制的 `CREATE INDEX CONCURRENTLY` 建议。
   - `planpeek diff before.json after.json` 量化优化前后耗时、成本与磁盘读取变化，可用于 CI 回归门禁（`--fail-on-regression`）。

2. **浏览器 Rust-WASM 沙盒 ([https://sagox.github.io/planpeek/](https://sagox.github.io/planpeek/))**
   - 与 CLI 共享同一套 Rust 核心代码编译为 WebAssembly，支持通过 `#plan=` URL Fragment 安全分享计划（数据不经任何服务器）。

3. **离线 MCP Server (`planpeek mcp`) & Agent Skill**
   - 让 Claude Code / Codex / Cursor 无需数据库密码即可分析慢查询计划：
     ```bash
     npx skills add sagox/planpeek
     ```

4. **基于快照的 GitHub Action (`sagox/planpeek@v0.1.1`)**
   - 对集成测试或基准测试导出的 `EXPLAIN (ANALYZE, FORMAT JSON)` 快照执行 `diff` / `check`，在 PR 中汇总耗时对比与一键跳转 WASM 火焰图的链接。

---

## 已知局限与非目标 (Limitations & Non-Goals)

1. **不连接真实数据库**：`planpeek` 完全离线运行，不读取 `pg_stats` 或现有 `pg_indexes`。生成的 `CREATE INDEX CONCURRENTLY` 语句是基于执行计划过滤与排序谓词的启发式建议，上线前请结合表数据分布与现有索引确认。
2. **CI Action 依赖已填充数据的执行计划快照**：在空表 CI 数据库上运行 `EXPLAIN` 总会走 `Seq Scan`，请在带有种子数据的集成测试或数据库分支中导出 JSON 快照后再交给 `planpeek` 对比。

## 相关本地优先工具

- **[readme-visual-skill](https://github.com/sagox/readme-visual-skill)** — 离线 README 转换率审计（0–100）与深浅色自适应 SVG / 技术栈架构图生成器
- **[devpad](https://github.com/sagox/devpad)** — 7.1 MB Go 单文件离线开发者工具箱（`pbpaste | devpad` 与 `127.0.0.1` 本地工作台）
- **[thinkxray](https://github.com/sagox/thinkxray)** — 零配置扫描本地 `~/.claude`、`~/.codex`、`~/.gemini` 会话日志，定位 Token 浪费与死循环

## 开源协议

[MIT](LICENSE)
