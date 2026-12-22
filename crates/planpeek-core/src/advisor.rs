use std::collections::BTreeSet;

use crate::model::{Diagnostic, EngineKind, IndexSuggestion, PlanNode, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ColRole {
    Equality,
    Range,
    Sort,
}

pub fn suggest_indexes(root: &PlanNode, engine: EngineKind, total_ms: f64) -> Vec<IndexSuggestion> {
    let mut suggestions = Vec::new();
    let mut seen_ddls = BTreeSet::new();
    collect_node_suggestions(
        root,
        engine,
        total_ms,
        None,
        &mut seen_ddls,
        &mut suggestions,
    );
    suggestions.sort_by(|a, b| {
        b.self_ms
            .partial_cmp(&a.self_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    suggestions
}

pub fn collect_advisor_diagnostics(
    node: &PlanNode,
    self_pct: f64,
    self_temp: u64,
    diagnostics: &mut Vec<Diagnostic>,
) {
    // 1. Non-sargable Filter / Join Filter / Recheck Cond expressions
    let table = node.relation.as_deref().unwrap_or("table");
    for (source_label, maybe_expr) in [
        ("Filter", node.filter.as_deref()),
        ("Join Filter", node.join_filter.as_deref()),
        ("Recheck Cond", node.recheck_cond.as_deref()),
    ] {
        if let Some(expr) = maybe_expr {
            if let Some(finding) = detect_non_sargable_expr(expr, table) {
                let removed = node.rows_removed_by_filter.unwrap_or(0.0);
                let sev = if self_pct >= 25.0 || removed >= 10_000.0 || node.self_ms >= 50.0 {
                    Severity::Critical
                } else {
                    Severity::Warning
                };
                diagnostics.push(Diagnostic {
                    node_id: node.id,
                    severity: sev,
                    kind: "non-sargable-filter".to_string(),
                    title: format!("{} on {} ({})", finding.title, node.label(), source_label),
                    detail: format!(
                        "{} Expression `{}` prevents standard B-tree index lookups ({:.1}% of plan weight, {:.0} rows discarded).",
                        finding.explanation, expr, self_pct, removed
                    ),
                    suggestion: Some(finding.suggestion),
                    impact_ms: node.self_ms,
                });
            }
        }
    }

    // 2. High-loop Nested Loop amplification (loops >= 100)
    if node.node_type == "Nested Loop" {
        if let Some(inner) = node
            .children
            .iter()
            .skip(1)
            .find(|c| c.actual_loops >= 100.0)
            .or_else(|| node.children.iter().find(|c| c.actual_loops >= 100.0))
        {
            let sev = if inner.actual_loops >= 1_000.0 && inner.inclusive_ms >= 20.0 {
                Severity::Critical
            } else {
                Severity::Warning
            };
            let per_loop = if inner.actual_loops > 0.0 {
                inner.inclusive_ms / inner.actual_loops
            } else {
                0.0
            };
            diagnostics.push(Diagnostic {
                node_id: node.id,
                severity: sev,
                kind: "nested-loop-blowup".to_string(),
                title: format!(
                    "Nested Loop executed inner node {:.0} times ({:.1} ms)",
                    inner.actual_loops, inner.inclusive_ms
                ),
                detail: format!(
                    "Inner child `{}` ran {:.0} loops (~{:.3} ms/loop). High-loop Nested Loop amplification is often triggered by outer-side row misestimates or missing inner join indexes.",
                    inner.label(),
                    inner.actual_loops,
                    per_loop
                ),
                suggestion: Some("Verify outer-side row estimates (`ANALYZE`), add an index on the inner join key, or check `work_mem` so the planner can pick Hash Join.".to_string()),
                impact_ms: inner.inclusive_ms,
            });
        }
    }

    // 3. Sort / Hash spill & batching hints
    let is_disk_sort = node.sort_space_type.as_deref() == Some("Disk")
        || node
            .sort_method
            .as_deref()
            .is_some_and(|m| m.to_ascii_lowercase().contains("external"));
    let batches = node.hash_batches.unwrap_or(1);
    let is_hash_node = node.node_type.contains("Hash");

    if is_hash_node && (batches > 1 || self_temp > 0) {
        let mem_kb = node.peak_memory_kb.unwrap_or(self_temp * 8).max(1024);
        let suggested_mb = ((mem_kb * batches.max(2)) / 1024).clamp(16, 1024);
        let sev = if batches >= 4 || self_temp > 0 {
            Severity::Critical
        } else {
            Severity::Warning
        };
        diagnostics.push(Diagnostic {
            node_id: node.id,
            severity: sev,
            kind: "hash-batch-spill".to_string(),
            title: format!("Hash table spilled into {} batches at {}", batches, node.label()),
            detail: format!(
                "Hash node used {} batch(es) (peak memory {} kB, {} temp blocks written). Multi-batch hashing writes build/probe partitions to temp disk.",
                batches,
                node.peak_memory_kb.unwrap_or(0),
                self_temp
            ),
            suggestion: Some(format!(
                "Increase session `SET LOCAL work_mem = '{suggested_mb}MB';` (or `hash_mem_multiplier`), or filter/index the smaller build-side relation before joining."
            )),
            impact_ms: node.self_ms,
        });
    } else if is_disk_sort || (node.node_type == "Sort" && self_temp > 0) {
        let used_kb = node.sort_space_used_kb.unwrap_or(self_temp * 8).max(1024);
        let suggested_mb = ((used_kb * 2) / 1024).clamp(16, 1024);
        let sort_cols = if node.sort_key.is_empty() {
            String::new()
        } else {
            format!(" matching Sort Key ({})", node.sort_key.join(", "))
        };
        diagnostics.push(Diagnostic {
            node_id: node.id,
            severity: Severity::Critical,
            kind: "disk-spill".to_string(),
            title: format!("Sort spilled to disk at {}", node.label()),
            detail: format!(
                "Sort Method: {} ({} kB, {} temp blocks written). External disk merge adds heavy temp I/O latency.",
                node.sort_method.as_deref().unwrap_or("external"),
                node.sort_space_used_kb.unwrap_or(self_temp * 8),
                self_temp
            ),
            suggestion: Some(format!(
                "Add a covering index{sort_cols} to eliminate the sort, or raise `SET LOCAL work_mem = '{suggested_mb}MB';` for this query."
            )),
            impact_ms: node.self_ms,
        });
    } else if node.node_type == "Sort" && node.sort_space_used_kb.unwrap_or(0) >= 8192 {
        let kb = node.sort_space_used_kb.unwrap_or(0);
        diagnostics.push(Diagnostic {
            node_id: node.id,
            severity: Severity::Warning,
            kind: "large-sort-memory".to_string(),
            title: format!("Large in-memory Sort ({} kB) at {}", kb, node.label()),
            detail: format!(
                "Sort Method `{}` consumed {} kB of RAM per loop; under concurrency this risks spilling to disk.",
                node.sort_method.as_deref().unwrap_or("quicksort"),
                kb
            ),
            suggestion: Some("Add an index aligned with the filter + ORDER BY columns so Postgres can stream pre-sorted rows.".to_string()),
            impact_ms: node.self_ms,
        });
    } else if self_temp > 0 {
        diagnostics.push(Diagnostic {
            node_id: node.id,
            severity: Severity::Critical,
            kind: "disk-spill".to_string(),
            title: format!("Temp disk spill ({} blocks) at {}", self_temp, node.label()),
            detail: format!(
                "Operator wrote {} temp blocks to disk (`work_mem` exceeded).",
                self_temp
            ),
            suggestion: Some("Increase `work_mem` locally for this transaction or reduce intermediate row volume with selective indexes.".to_string()),
            impact_ms: node.self_ms,
        });
    }
}

struct NonSargableFinding {
    title: &'static str,
    explanation: &'static str,
    suggestion: String,
}

fn detect_non_sargable_expr(expr: &str, table: &str) -> Option<NonSargableFinding> {
    let lower = expr.to_ascii_lowercase();

    // Leading wildcard LIKE / ~~ / ~~*
    if lower.contains("~~ '%")
        || lower.contains("~~* '%")
        || lower.contains("like '%")
        || lower.contains("ilike '%")
    {
        let col = extract_first_col_before(&lower, &[" ~~ ", " ~~* ", " like ", " ilike "])
            .unwrap_or_else(|| "col".to_string());
        let idx = sanitize_ident(&format!("idx_{table}_{col}_trgm"));
        return Some(NonSargableFinding {
            title: "Leading-wildcard pattern match",
            explanation: "Leading `%` wildcards force full scans on B-tree indexes.",
            suggestion: format!(
                "Enable `pg_trgm` and create a GIN index: `CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx} ON {table} USING gin ({col} gin_trgm_ops);`"
            ),
        });
    }

    // Case-folding functions LOWER(col) / UPPER(col)
    for fn_name in ["lower(", "upper("] {
        if let Some(col) = extract_fn_arg(&lower, fn_name) {
            let fn_upper = fn_name.trim_end_matches('(').to_ascii_uppercase();
            let idx = sanitize_ident(&format!("idx_{table}_{fn_upper}_{col}"));
            return Some(NonSargableFinding {
                title: "Non-sargable case-folding predicate",
                explanation: "Wrapping an indexed column in LOWER()/UPPER() bypasses plain B-tree indexes.",
                suggestion: format!(
                    "Create an expression index: `CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx} ON {table} ({fn_upper}({col}));` (or use `citext`)."
                ),
            });
        }
    }

    // Date / timestamp truncation functions
    for fn_name in ["date(", "date_trunc(", "extract(", "to_char("] {
        if lower.contains(fn_name) {
            return Some(NonSargableFinding {
                title: "Non-sargable date/extract function on column",
                explanation: "Transforming a timestamp column in WHERE prevents B-tree range scans.",
                suggestion: "Rewrite to a half-open range (`col >= '2026-01-01' AND col < '2026-01-02'`) so a standard B-tree index on the column can be used.".to_string(),
            });
        }
    }

    // COALESCE(col, ...)
    if let Some(col) = extract_fn_arg(&lower, "coalesce(") {
        return Some(NonSargableFinding {
            title: "Non-sargable COALESCE() predicate",
            explanation: "Wrapping a column in COALESCE() blocks index lookups.",
            suggestion: format!(
                "Rewrite `COALESCE({col}, ...)` as `({col} = ... OR {col} IS NULL)` or use `IS NOT DISTINCT FROM` / partial indexes."
            ),
        });
    }

    // Arithmetic on column before comparison operator: e.g. `(col + 1) = 10` or `col * 2 > 5`
    if has_column_arithmetic(&lower) {
        return Some(NonSargableFinding {
            title: "Arithmetic on column in filter predicate",
            explanation: "Evaluating arithmetic on a column before comparison prevents index seeks.",
            suggestion: "Move arithmetic to the constant/parameter side (e.g. `col = $1 - 1` instead of `col + 1 = $1`).".to_string(),
        });
    }

    None
}

fn extract_first_col_before(expr: &str, ops: &[&str]) -> Option<String> {
    for op in ops {
        if let Some((lhs, _)) = expr.split_once(op) {
            let tok = lhs
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
                .rfind(|s| !s.is_empty() && !s.eq_ignore_ascii_case("text"))?;
            let col = tok.rsplit('.').next().unwrap_or(tok);
            if is_valid_ident(col) {
                return Some(col.to_string());
            }
        }
    }
    None
}

fn extract_fn_arg(expr: &str, fn_prefix: &str) -> Option<String> {
    let idx = expr.find(fn_prefix)?;
    let rest = &expr[idx + fn_prefix.len()..];
    let end = rest.find([')', ','])?;
    let raw = rest[..end].trim();
    let raw = raw.split("::").next().unwrap_or(raw).trim();
    let col = raw.rsplit('.').next().unwrap_or(raw).trim();
    if is_valid_ident(col) {
        Some(col.to_string())
    } else {
        None
    }
}

fn has_column_arithmetic(expr: &str) -> bool {
    for cmp in [" = ", " <> ", " != ", " >= ", " <= ", " > ", " < "] {
        if let Some((lhs, _)) = expr.split_once(cmp) {
            // Strip casts and outer parens from lhs tail
            let tail = lhs
                .rsplit(" and ")
                .next()
                .unwrap_or(lhs)
                .rsplit(" or ")
                .next()
                .unwrap_or(lhs)
                .trim();
            for arith in [" + ", " - ", " * ", " / "] {
                if let Some((left_op, _)) = tail.split_once(arith) {
                    let cand = left_op
                        .trim()
                        .trim_start_matches('(')
                        .split("::")
                        .next()
                        .unwrap_or("")
                        .trim();
                    let col = cand.rsplit('.').next().unwrap_or(cand);
                    if is_valid_ident(col) && !col.chars().all(|c| c.is_ascii_digit()) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn collect_node_suggestions(
    node: &PlanNode,
    engine: EngineKind,
    total_ms: f64,
    parent_sort_keys: Option<&[String]>,
    seen_ddls: &mut BTreeSet<String>,
    out: &mut Vec<IndexSuggestion>,
) {
    let is_seq_scan = matches!(
        node.node_type.as_str(),
        "Seq Scan" | "Parallel Seq Scan" | "SCAN" | "SEQ_SCAN"
    );
    let is_index_filter_waste = node.node_type.contains("Index")
        && node.filter.is_some()
        && node.rows_removed_by_filter.unwrap_or(0.0) > node.actual_rows.unwrap_or(0.0) * 5.0
        && node.rows_removed_by_filter.unwrap_or(0.0) >= 500.0;

    if (is_seq_scan || is_index_filter_waste) && node.relation.is_some() {
        let table = node.relation.as_deref().unwrap();
        let alias = node.alias.as_deref();
        let mut cols: Vec<(ColRole, String)> = Vec::new();

        if let Some(filter) = &node.filter {
            extract_predicate_columns(filter, table, alias, &mut cols);
        }
        if let Some(cond) = &node.index_cond {
            extract_predicate_columns(cond, table, alias, &mut cols);
        }
        if let Some(sort_keys) = parent_sort_keys {
            for sk in sort_keys {
                if let Some(col) = clean_sort_key(sk, table, alias) {
                    cols.push((ColRole::Sort, col));
                }
            }
        }

        // Deduplicate keeping highest-priority role (Equality < Range < Sort)
        cols.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut dedup_cols: Vec<String> = Vec::new();
        for (_, col) in cols {
            if !dedup_cols.contains(&col) {
                dedup_cols.push(col);
            }
        }

        if !dedup_cols.is_empty() {
            // Limit composite suggestion to at most 4 columns to stay practical
            dedup_cols.truncate(4);
            let idx_name = sanitize_ident(&format!("idx_{}_{}", table, dedup_cols.join("_")));
            let ddl = match engine {
                EngineKind::Sqlite => format!(
                    "CREATE INDEX IF NOT EXISTS {} ON {} ({});",
                    idx_name,
                    table,
                    dedup_cols.join(", ")
                ),
                _ => format!(
                    "CREATE INDEX CONCURRENTLY IF NOT EXISTS {} ON {} ({});",
                    idx_name,
                    table,
                    dedup_cols.join(", ")
                ),
            };
            if seen_ddls.insert(ddl.clone()) {
                let pct = if total_ms > 0.0 {
                    (node.self_ms / total_ms) * 100.0
                } else {
                    0.0
                };
                let rationale = format!(
                    "{} on `{}` ({:.1}% of plan weight) filters/sorts on ({}) without a covering index. Heuristic DDL from plan predicates — verify column selectivity and existing indexes before applying.",
                    node.node_type,
                    table,
                    pct,
                    dedup_cols.join(", ")
                );
                out.push(IndexSuggestion {
                    table: table.to_string(),
                    columns: dedup_cols,
                    ddl,
                    rationale,
                    node_id: node.id,
                    self_ms: node.self_ms,
                });
            }
        }
    }

    // Pass Sort Keys down to direct single child if this node is a Sort/Top-N Sort
    let child_sort = if node.node_type == "Sort" && !node.sort_key.is_empty() {
        Some(node.sort_key.as_slice())
    } else {
        None
    };

    for child in &node.children {
        collect_node_suggestions(child, engine, total_ms, child_sort, seen_ddls, out);
    }
}

fn extract_predicate_columns(
    expr: &str,
    table: &str,
    alias: Option<&str>,
    out: &mut Vec<(ColRole, String)>,
) {
    // Split on top-level AND / OR / parentheses
    let normalized = expr
        .replace(" AND ", "\n")
        .replace(" and ", "\n")
        .replace(" OR ", "\n")
        .replace(" or ", "\n");

    for clause in normalized.lines() {
        let c = clause
            .trim()
            .trim_matches(|ch| ch == '(' || ch == ')')
            .trim();
        if c.is_empty() {
            continue;
        }
        let (role, lhs) = if let Some((l, _)) = c.split_once(" = ") {
            (ColRole::Equality, l)
        } else if let Some((l, _)) = c.split_once(" = ANY ") {
            (ColRole::Equality, l)
        } else if let Some((l, _)) = c.split_once(" IN ") {
            (ColRole::Equality, l)
        } else if let Some((l, _)) = c.split_once(" >= ") {
            (ColRole::Range, l)
        } else if let Some((l, _)) = c.split_once(" <= ") {
            (ColRole::Range, l)
        } else if let Some((l, _)) = c.split_once(" > ") {
            (ColRole::Range, l)
        } else if let Some((l, _)) = c.split_once(" < ") {
            (ColRole::Range, l)
        } else if let Some((l, _)) = c.split_once(" ~~ ") {
            (ColRole::Range, l)
        } else if let Some((l, _)) = c.split_once(" LIKE ") {
            (ColRole::Range, l)
        } else {
            continue;
        };

        if let Some(col) = clean_col_ident(lhs, table, alias) {
            out.push((role, col));
        } else if let Some(expr_col) = clean_casefold_expr(lhs, table, alias) {
            out.push((role, expr_col));
        }
    }
}

fn clean_casefold_expr(raw: &str, table: &str, alias: Option<&str>) -> Option<String> {
    let mut trimmed = raw.trim();
    while trimmed.starts_with('(') && trimmed.ends_with(')') {
        trimmed = trimmed[1..trimmed.len() - 1].trim();
    }
    let lower = trimmed.to_ascii_lowercase();
    for (prefix, upper_fn) in [("lower(", "LOWER"), ("upper(", "UPPER")] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Some(inner) = rest.strip_suffix(')') {
                if let Some(col) = clean_col_ident(inner, table, alias) {
                    return Some(format!("{upper_fn}({col})"));
                }
            }
        }
    }
    None
}

fn clean_sort_key(raw: &str, table: &str, alias: Option<&str>) -> Option<String> {
    let mut s = raw.trim();
    for suffix in [" NULLS FIRST", " NULLS LAST", " DESC", " ASC"] {
        if let Some(stripped) = s.strip_suffix(suffix) {
            s = stripped.trim();
        }
    }
    clean_col_ident(s, table, alias)
}

fn clean_col_ident(raw: &str, table: &str, alias: Option<&str>) -> Option<String> {
    let mut s = raw.trim().trim_matches(|c| c == '(' || c == ')').trim();
    // Strip Postgres type casts like `status::text`
    if let Some((before_cast, _)) = s.split_once("::") {
        s = before_cast
            .trim()
            .trim_matches(|c| c == '(' || c == ')')
            .trim();
    }
    // Skip literals or complex function expressions unless simple `alias.col`
    if s.starts_with('\'') || s.starts_with('$') || s.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if s.contains('(') || s.contains(' ') {
        return None;
    }
    if let Some((prefix, col)) = s.split_once('.') {
        let matches_table = prefix == table || alias.is_some_and(|a| a == prefix);
        if matches_table && is_valid_ident(col) {
            return Some(col.to_string());
        }
        return None;
    }
    if is_valid_ident(s) {
        Some(s.to_string())
    } else {
        None
    }
}

fn is_valid_ident(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn sanitize_ident(s: &str) -> String {
    let mut clean = String::with_capacity(s.len());
    let mut prev_underscore = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            clean.push(c.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore {
            clean.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = clean.trim_matches('_');
    if trimmed.len() > 63 {
        trimmed[..63].trim_end_matches('_').to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use crate::analyzer::analyze_parsed;
    use crate::parser::parse_plan;

    #[test]
    fn generates_composite_concurrent_index_equality_before_range_before_sort() {
        let txt = r#"
Sort  (cost=1200.00..1300.00 rows=50000 width=32) (actual time=380.000..410.000 rows=50000 loops=1)
  Sort Key: o.created_at DESC
  ->  Seq Scan on orders o  (cost=0.00..900.00 rows=10 width=32) (actual time=0.050..320.000 rows=50000 loops=1)
        Filter: ((o.created_at >= '2026-01-01'::date) AND (o.status = 'pending'::text) AND (o.org_id = 42))
        Rows Removed by Filter: 950000
"#;
        let parsed = parse_plan(txt).unwrap();
        let report = analyze_parsed(parsed, 10.0);
        assert_eq!(report.index_suggestions.len(), 1);
        assert_eq!(
            report.index_suggestions[0].ddl,
            "CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_org_id_status_created_at ON orders (org_id, status, created_at);"
        );
    }

    #[test]
    fn detects_non_sargable_filter_nested_loop_100_and_hash_batches() {
        let txt = r#"
Nested Loop  (cost=1.00..900.00 rows=150 width=32) (actual time=0.500..85.000 rows=150 loops=1)
  ->  Hash Join  (cost=10.00..200.00 rows=150 width=16) (actual time=0.200..25.000 rows=150 loops=1)
        ->  Seq Scan on users u  (cost=0.00..100.00 rows=150 width=16) (actual time=0.050..18.000 rows=150 loops=1)
              Filter: (lower(email) = 'a@b.com'::text)
              Rows Removed by Filter: 12000
        ->  Hash  (cost=50.00..50.00 rows=5000 width=16) (actual time=5.000..5.000 rows=5000 loops=1)
              Buckets: 1024  Batches: 8  Memory Usage: 4096kB
              ->  Seq Scan on orgs  (cost=0.00..40.00 rows=5000 width=16) (actual time=0.020..2.000 rows=5000 loops=1)
  ->  Index Scan using idx_orders_user on orders  (cost=0.10..0.50 rows=1 width=16) (actual time=0.010..0.350 rows=1 loops=150)
"#;
        let parsed = parse_plan(txt).unwrap();
        let report = analyze_parsed(parsed, 10.0);
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.kind == "non-sargable-filter"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.kind == "nested-loop-blowup"));
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.kind == "hash-batch-spill"));
        assert!(report
            .index_suggestions
            .iter()
            .any(|s| s.ddl.contains("LOWER(email)")));
    }
}
