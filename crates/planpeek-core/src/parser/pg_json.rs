use crate::json::JsonValue;
use crate::model::{EngineKind, ParsedPlan, PlanNode};

pub fn parse_pg_json(val: &JsonValue) -> Result<ParsedPlan, String> {
    let root_obj = match val {
        JsonValue::Array(items) => items
            .first()
            .ok_or_else(|| "empty JSON array; expected PostgreSQL EXPLAIN JSON".to_string())?,
        JsonValue::Object(_) => val,
        _ => return Err("expected JSON array or object for PostgreSQL EXPLAIN".to_string()),
    };

    let plan_val = root_obj
        .get("Plan")
        .ok_or_else(|| "missing top-level \"Plan\" key in PostgreSQL EXPLAIN JSON".to_string())?;

    let mut next_id = 0usize;
    let mut has_actual = false;
    let root = parse_node(plan_val, &mut next_id, &mut has_actual)?;

    let planning_time_ms = root_obj.get_f64("Planning Time");
    let execution_time_ms = root_obj.get_f64("Execution Time");

    Ok(ParsedPlan {
        engine: EngineKind::PostgresJson,
        has_actual,
        planning_time_ms,
        execution_time_ms,
        root,
    })
}

fn parse_node(
    val: &JsonValue,
    next_id: &mut usize,
    has_actual: &mut bool,
) -> Result<PlanNode, String> {
    let id = *next_id;
    *next_id += 1;

    let node_type = val
        .get_str("Node Type")
        .ok_or_else(|| "missing \"Node Type\" in plan node".to_string())?
        .to_string();

    let actual_total_time_ms = val.get_f64("Actual Total Time");
    let actual_rows = val.get_f64("Actual Rows");
    if actual_total_time_ms.is_some() || actual_rows.is_some() {
        *has_actual = true;
    }

    let sort_key = val
        .get("Sort Key")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let mut children = Vec::new();
    if let Some(plans) = val.get("Plans").and_then(|v| v.as_array()) {
        for child_val in plans {
            children.push(parse_node(child_val, next_id, has_actual)?);
        }
    }

    Ok(PlanNode {
        id,
        node_type,
        relation: val.get_str("Relation Name").map(|s| s.to_string()),
        alias: val.get_str("Alias").map(|s| s.to_string()),
        index_name: val.get_str("Index Name").map(|s| s.to_string()),
        startup_cost: val.get_f64("Startup Cost").unwrap_or(0.0),
        total_cost: val.get_f64("Total Cost").unwrap_or(0.0),
        plan_rows: val.get_f64("Plan Rows").unwrap_or(0.0),
        actual_startup_time_ms: val.get_f64("Actual Startup Time"),
        actual_total_time_ms,
        actual_rows,
        actual_loops: val.get_f64("Actual Loops").unwrap_or(1.0).max(1.0),
        inclusive_ms: 0.0,
        self_ms: 0.0,
        shared_hit: val.get_u64("Shared Hit Blocks").unwrap_or(0),
        shared_read: val.get_u64("Shared Read Blocks").unwrap_or(0),
        shared_dirtied: val.get_u64("Shared Dirtied Blocks").unwrap_or(0),
        shared_written: val.get_u64("Shared Written Blocks").unwrap_or(0),
        temp_read: val.get_u64("Temp Read Blocks").unwrap_or(0),
        temp_written: val.get_u64("Temp Written Blocks").unwrap_or(0),
        rows_removed_by_filter: val.get_f64("Rows Removed by Filter"),
        filter: val.get_str("Filter").map(|s| s.to_string()),
        index_cond: val.get_str("Index Cond").map(|s| s.to_string()),
        join_filter: val.get_str("Join Filter").map(|s| s.to_string()),
        hash_cond: val.get_str("Hash Cond").map(|s| s.to_string()),
        merge_cond: val.get_str("Merge Cond").map(|s| s.to_string()),
        recheck_cond: val.get_str("Recheck Cond").map(|s| s.to_string()),
        sort_key,
        sort_method: val.get_str("Sort Method").map(|s| s.to_string()),
        sort_space_type: val.get_str("Sort Space Type").map(|s| s.to_string()),
        sort_space_used_kb: val.get_u64("Sort Space Used"),
        strategy: val.get_str("Strategy").map(|s| s.to_string()),
        join_type: val.get_str("Join Type").map(|s| s.to_string()),
        hash_batches: val.get_u64("Hash Batches"),
        peak_memory_kb: val.get_u64("Peak Memory Usage"),
        parallel_aware: val
            .get("Parallel Aware")
            .and_then(|v| match v {
                JsonValue::Bool(b) => Some(*b),
                _ => None,
            })
            .unwrap_or(false),
        detail: val
            .get_str("Subplan Name")
            .or_else(|| val.get_str("Parent Relationship"))
            .map(|s| s.to_string()),
        children,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;

    #[test]
    fn parses_postgres_explain_json_with_children_and_buffers() {
        let json_str = r#"[{
            "Plan": {
                "Node Type": "Sort",
                "Sort Key": ["orders.created_at DESC"],
                "Sort Method": "external merge",
                "Sort Space Type": "Disk",
                "Sort Space Used": 48200,
                "Startup Cost": 1200.0,
                "Total Cost": 1500.0,
                "Plan Rows": 100,
                "Actual Startup Time": 410.2,
                "Actual Total Time": 520.5,
                "Actual Rows": 250000,
                "Actual Loops": 1,
                "Shared Hit Blocks": 120,
                "Shared Read Blocks": 9000,
                "Temp Written Blocks": 6025,
                "Plans": [{
                    "Node Type": "Seq Scan",
                    "Relation Name": "orders",
                    "Alias": "orders",
                    "Filter": "(status = 'pending'::text)",
                    "Rows Removed by Filter": 1800000,
                    "Startup Cost": 0.0,
                    "Total Cost": 900.0,
                    "Plan Rows": 2,
                    "Actual Startup Time": 0.1,
                    "Actual Total Time": 380.4,
                    "Actual Rows": 250000,
                    "Actual Loops": 1,
                    "Shared Hit Blocks": 100,
                    "Shared Read Blocks": 8500
                }]
            },
            "Planning Time": 0.42,
            "Execution Time": 521.8
        }]"#;
        let val = parse_json(json_str).unwrap();
        let parsed = parse_pg_json(&val).unwrap();
        assert!(parsed.has_actual);
        assert_eq!(parsed.execution_time_ms, Some(521.8));
        assert_eq!(parsed.root.node_type, "Sort");
        assert_eq!(parsed.root.sort_space_type.as_deref(), Some("Disk"));
        assert_eq!(parsed.root.children.len(), 1);
        assert_eq!(parsed.root.children[0].relation.as_deref(), Some("orders"));
    }
}
