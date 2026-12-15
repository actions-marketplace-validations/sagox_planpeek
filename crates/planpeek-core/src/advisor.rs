use std::collections::BTreeSet;

use crate::model::{EngineKind, IndexSuggestion, PlanNode};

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
        }
    }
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
    let clean: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if clean.len() > 63 {
        clean[..63].trim_end_matches('_').to_string()
    } else {
        clean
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
}
