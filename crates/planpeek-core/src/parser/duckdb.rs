use crate::json::JsonValue;
use crate::model::{EngineKind, ParsedPlan, PlanNode};

pub fn looks_like_duckdb(val: &JsonValue) -> bool {
    let obj = match val {
        JsonValue::Array(arr) => arr.first(),
        JsonValue::Object(_) => Some(val),
        _ => None,
    };
    let Some(obj) = obj else {
        return false;
    };
    obj.get("operator_name").is_some()
        || obj.get("operator_type").is_some()
        || (obj.get("children").is_some() && obj.get("Plan").is_none())
}

pub fn parse_duckdb_json(val: &JsonValue) -> Result<ParsedPlan, String> {
    let root_val = match val {
        JsonValue::Array(arr) => arr
            .first()
            .ok_or_else(|| "empty JSON array for DuckDB plan".to_string())?,
        JsonValue::Object(_) => val,
        _ => return Err("expected JSON object or array for DuckDB EXPLAIN".to_string()),
    };

    let mut next_id = 0usize;
    let mut has_actual = false;
    let root = parse_node(root_val, &mut next_id, &mut has_actual)?;
    let execution_time_ms = root_val
        .get_f64("latency")
        .map(|sec| sec * 1000.0)
        .or(root.actual_total_time_ms);

    Ok(ParsedPlan {
        engine: EngineKind::DuckDb,
        has_actual,
        planning_time_ms: None,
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
        .get_str("operator_name")
        .or_else(|| val.get_str("operator_type"))
        .or_else(|| val.get_str("name"))
        .unwrap_or("QUERY")
        .trim()
        .to_string();

    // DuckDB operator_timing is in seconds
    let actual_total_time_ms = val
        .get_f64("operator_timing")
        .or_else(|| val.get_f64("timing"))
        .map(|sec| sec * 1000.0);
    let actual_rows = val
        .get_f64("operator_cardinality")
        .or_else(|| val.get_f64("cardinality"));

    if actual_total_time_ms.is_some() || actual_rows.is_some() {
        *has_actual = true;
    }

    let extra = val.get("extra_info");
    let relation = extra
        .and_then(|e| e.get_str("Table"))
        .map(|s| s.to_string());
    let filter = extra
        .and_then(|e| e.get_str("Filters"))
        .map(|s| s.to_string());
    let plan_rows = extra
        .and_then(|e| e.get_str("Estimated Cardinality"))
        .and_then(|s| s.trim_start_matches('~').parse::<f64>().ok())
        .unwrap_or_else(|| actual_rows.unwrap_or(1.0));

    let mut children = Vec::new();
    if let Some(arr) = val.get("children").and_then(|v| v.as_array()) {
        for c in arr {
            children.push(parse_node(c, next_id, has_actual)?);
        }
    }

    Ok(PlanNode {
        id,
        node_type,
        relation,
        plan_rows,
        actual_total_time_ms,
        actual_rows,
        actual_loops: 1.0,
        filter,
        total_cost: actual_total_time_ms.unwrap_or(1.0),
        children,
        ..PlanNode::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse_json;

    #[test]
    fn parses_duckdb_profile_json() {
        let raw = r#"{
            "operator_name": "EXPLAIN_ANALYZE",
            "latency": 0.145,
            "children": [{
                "operator_name": "SEQ_SCAN",
                "operator_timing": 0.120,
                "operator_cardinality": 50000,
                "extra_info": {
                    "Table": "events",
                    "Filters": "event_type = 'click'",
                    "Estimated Cardinality": "~500"
                },
                "children": []
            }]
        }"#;
        let val = parse_json(raw).unwrap();
        assert!(looks_like_duckdb(&val));
        let parsed = parse_duckdb_json(&val).unwrap();
        assert_eq!(parsed.engine, EngineKind::DuckDb);
        assert!(parsed.has_actual);
        assert_eq!(parsed.root.children[0].relation.as_deref(), Some("events"));
        assert!((parsed.root.children[0].actual_total_time_ms.unwrap() - 120.0).abs() < 0.01);
    }
}
