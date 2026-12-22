[English](README.md) | [简体中文](README.zh-CN.md) | 日本語

# planpeek

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-sagox-planpeek-fac00cef/badge.svg)](https://www.tensorblock.co/mcp/servers/github-sagox-planpeek-fac00cef)
[![sagox/planpeek MCP server](https://glama.ai/mcp/servers/sagox/planpeek/badges/score.svg)](https://glama.ai/mcp/servers/sagox/planpeek)
[![skills.sh](https://img.shields.io/badge/skills.sh-planpeek-blue)](https://skills.sh/sagox/planpeek/planpeek)

**DB接続情報ゼロ・完全オフラインで SQL マイグレーションのロック危険箇所、非Sargableクエリ、`EXPLAIN` ボトルネックを約 3 ms で検出。**

外部クレート依存ゼロの 577 KB Rust シングルバイナリです。`*.sql` / `*.prisma` マイグレーション監査（`planpeek scan`）、`EXPLAIN ANALYZE` フレイムグラフおよび前後比較 Diff SVG 生成（`diff --out diff.svg`）、オフライン **MCP 2.x** サーバー、ブラウザ **Rust-WASM** プレイグラウンド（厳格な `connect-src 'self'`）を単一コアで提供します。

[ライブ Rust-WASM プレイグラウンド](https://sagox.github.io/planpeek/) · [Agent Skill](SKILL.md) · [ベンチマーク](bench/run_bench.sh)

![planpeek 4ステップワークフロー](docs/screenshots/hero.gif)

---

## 主な機能 (`v0.2.1`)

1. **ゼロ設定 SQL / Prisma マイグレーション監査 (`planpeek scan <path>`):**
   - `*.sql`、`*.prisma`、マイグレーションファイルを再帰スキャン（`target/`、`node_modules/`、`.git/` は自動スキップ）。
   - 本番ブロッキング DDL ロック（`CONCURRENTLY` なしの `CREATE INDEX`、`DEFAULT` なしの `ADD COLUMN ... NOT NULL`、`ALTER TYPE`、`DROP COLUMN`）、外部キーインデックス欠如（`REFERENCES` / `FOREIGN KEY` / Prisma `@relation`）、非Sargable述語（`LOWER(col)`、`DATE(col)`、`EXTRACT`、`COALESCE`、列演算、`LIKE '%...'`）、深い `OFFSET >= 100`、`SELECT *` を検出し、`CREATE INDEX CONCURRENTLY IF NOT EXISTS ...;` 修正案を出力します。
   - CI 向けに `--format text|json|markdown`、`--strict`、`--fail-on-warn`、`--max-issues N`（終了コード `2`）に対応。

2. **ビジュアル Diff SVG & 拡張最適化アドバイザー (`planpeek diff --out diff.svg`):**
   - 実行計画の Before / After 比較を SVG で可視化し、レイテンシ改善倍率（`534.1x`）、バッファ読み込み差分、演算子別バーを表示します。
   - 非Sargable `Filter:`、`Nested Loop` 増幅（`loops >= 100`）、`Sort` ディスクスピル、複数バッチ `Hash` スピル（`Hash Batches > 1`）を検出し、`work_mem` や式インデックスを提案します。

![planpeek ビジュアル Diff SVG](docs/diff-preview.svg)

![planpeek SVG フレイムグラフ](docs/flamegraph-preview.svg)

---

## インストール

```bash
# Agent Skill (Claude Code, Codex, Cursor, OpenCode, Antigravity)
npx skills add sagox/planpeek

# Homebrew (macOS & Linux)
brew install sagox/tap/planpeek

# Linux / macOS 静的バイナリ（SHA-256 検証付き）
curl -fsSL https://raw.githubusercontent.com/sagox/planpeek/main/install.sh | sh

# ソースからビルド（外部クレート依存ゼロ）
cargo install --git https://github.com/sagox/planpeek
```

---

## クイックコマンド & MCP 2.x

```bash
# 1. SQL / Prisma マイグレーション監査
planpeek scan fixtures/migrations/ --strict

# 2. EXPLAIN 出力の自動判定・解析
pbpaste | planpeek
planpeek analyze fixtures/pg_before.json --share-url

# 3. Before / After 比較と Diff SVG 生成（リグレッション時に終了コード 2）
planpeek diff fixtures/pg_before.json fixtures/pg_after.json --out diff.svg --fail-on-regression 10

# 4. CI ベンチマークゲート
planpeek check fixtures/pg_after.json --max-ms 25 --max-misestimate 50 --no-seq-scan-over 10000
```

- **MCP 2.x サーバー (`planpeek mcp`):** `2025-11-25`、`2025-03-26`、`2024-11-05` プロトコルネゴシエーションに対応し、`scan_sql_migrations`、`analyze_explain_plan`、`diff_explain_plans`、`generate_diff_svg`、`suggest_indexes`、`generate_flamegraph_svg` の 6 ツールを公開します。
- **Rust-WASM プレイグラウンド:** [https://sagox.github.io/planpeek/](https://sagox.github.io/planpeek/) では `#plan=` フラグメント共有と Diff SVG 表示をサーバー送信ゼロ（`connect-src 'self'`）で実行します。

![planpeek Rust-WASM スタジオ](docs/screenshots/studio-live.png)

---

## ベンチマーク (`bench/run_bench.sh`)

Linux `x86_64`（Intel Xeon @ 2.30 GHz）、577 KB リリースバイナリでの実測値：

| ワークロード | `planpeek` (Rust) | Python 3 ベースライン | 高速化 |
|---|---:|---:|---:|
| `analyze` (`EXPLAIN` JSON 解析) | **3.02 ms** (331 ops/s) | 38.11 ms | **12.6x** |
| `flame` (フレイムグラフ SVG) | **3.11 ms** (321 ops/s) | 37.02 ms | **11.9x** |
| `diff` (前後比較 + `diff.svg`) | **3.15 ms** (317 ops/s) | 36.64 ms | **11.6x** |
| `scan` (SQL + Prisma 監査) | **3.15 ms** (318 ops/s) | 35.79 ms | **11.4x** |

---

## 制限事項と非目標 (Limitations & Non-Goals)

1. **実 DB への接続なし:** `planpeek` は PostgreSQL / SQLite / DuckDB に一切接続しません。`pg_stats` や既存 `pg_indexes` を参照しないため、提案された `CREATE INDEX CONCURRENTLY` DDL は本番適用前に既存インデックスと選択性を確認してください。
2. **CI プラン比較にはデータ入りスナップショットが必要:** 空の CI DB で取得した `EXPLAIN` は常に `Seq Scan` になります。`before-path` / `after-path` にはシード済みテストまたはブランチ DB の出力を、静的 DDL 監査には `scan-path` を使用してください。

## 関連ローカルファーストツール

- **[readme-visual-skill](https://github.com/sagox/readme-visual-skill)** — README スコア監査（0–100）とダーク/ライト対応 SVG ヒーロー・構成図ジェネレーター
- **[slide-deck-skill](https://github.com/sagox/slide-deck-skill)** — Markdown から単一ファイル 12 テーマの HTML/PDF スライドと 16:9 SVG を約 3 ms で生成
- **[devpad](https://github.com/sagox/devpad)** — 7.2 MB Go 製シングルバイナリ・オフライン開発者ワークベンチ
- **[thinkxray](https://github.com/sagox/thinkxray)** — `~/.claude`、`~/.codex`、`~/.gemini` のトークン消費とループをゼロ設定で可視化

## ライセンス

[MIT](LICENSE)
