pub mod duckdb;
pub mod pg_json;
pub mod pg_text;
pub mod sqlite;

use crate::json::parse_json;
use crate::model::ParsedPlan;

/// Strips common psql tabular wrapper lines (`QUERY PLAN`, dashed dividers, `(N rows)` footers,
/// and `+` line-continuation markers) so pasted terminal output parses cleanly.
pub fn clean_psql_noise(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut lines: Vec<String> = Vec::new();
    let mut saw_header = false;
    for line in trimmed.lines() {
        let t = line.trim();
        if !saw_header && (t == "QUERY PLAN" || t.eq_ignore_ascii_case("query plan")) {
            saw_header = true;
            continue;
        }
        if t.chars().all(|c| c == '-' || c == '+') && t.len() >= 3 {
            continue;
        }
        if t.starts_with('(')
            && (t.ends_with("row)") || t.ends_with("rows)"))
            && t[1..t.len() - 1]
                .split_whitespace()
                .next()
                .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
        {
            continue;
        }
        // Remove trailing ` +` psql line-wrap marker when formatting JSON/text
        let cleaned = if let Some(stripped) = line.strip_suffix(" +") {
            stripped.trim_end().to_string()
        } else if line.ends_with('+') && saw_header {
            line[..line.len() - 1].trim_end().to_string()
        } else {
            line.to_string()
        };
        lines.push(cleaned);
    }

    lines.join("\n").trim().to_string()
}

pub fn parse_plan(input: &str) -> Result<ParsedPlan, String> {
    let cleaned = clean_psql_noise(input);
    if cleaned.is_empty() {
        return Err("empty input: paste PostgreSQL EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON), text EXPLAIN ANALYZE, SQLite EXPLAIN QUERY PLAN, or DuckDB JSON".to_string());
    }

    let first = cleaned.chars().next().unwrap_or(' ');
    if first == '{' || first == '[' {
        let val = parse_json(&cleaned).map_err(|e| e.to_string())?;
        if duckdb::looks_like_duckdb(&val) {
            return duckdb::parse_duckdb_json(&val);
        }
        return pg_json::parse_pg_json(&val);
    }

    if sqlite::looks_like_sqlite(&cleaned) {
        return sqlite::parse_sqlite_plan(&cleaned);
    }

    pg_text::parse_pg_text(&cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EngineKind;

    #[test]
    fn cleans_psql_wrapper_around_json() {
        let raw = r#"
                QUERY PLAN
-------------------------------------------
 [                                        +
   {                                      +
     "Plan": {                            +
       "Node Type": "Seq Scan",           +
       "Relation Name": "orders",         +
       "Startup Cost": 0.00,              +
       "Total Cost": 25.00,               +
       "Plan Rows": 1000,                 +
       "Actual Rows": 1000,               +
       "Actual Total Time": 1.25,         +
       "Actual Loops": 1                  +
     }                                    +
   }                                      +
 ]
(1 row)
"#;
        let parsed = parse_plan(raw).unwrap();
        assert_eq!(parsed.engine, EngineKind::PostgresJson);
        assert_eq!(parsed.root.node_type, "Seq Scan");
        assert_eq!(parsed.root.relation.as_deref(), Some("orders"));
    }
}
