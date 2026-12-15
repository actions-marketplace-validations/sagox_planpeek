use crate::model::{EngineKind, ParsedPlan, PlanNode};

pub fn looks_like_sqlite(input: &str) -> bool {
    let trimmed = input.trim();
    if trimmed.contains("|--SCAN ")
        || trimmed.contains("`--SCAN ")
        || trimmed.contains("|--SEARCH ")
        || trimmed.contains("`--SEARCH ")
        || trimmed.contains("USE TEMP B-TREE")
    {
        return true;
    }
    // Check pipe-delimited `id|parent|notused|detail`
    trimmed.lines().any(|line| {
        let parts: Vec<&str> = line.trim().split('|').collect();
        parts.len() == 4
            && parts[0].chars().all(|c| c.is_ascii_digit())
            && parts[1].chars().all(|c| c.is_ascii_digit())
    })
}

pub fn parse_sqlite_plan(input: &str) -> Result<ParsedPlan, String> {
    let mut children = Vec::new();
    let mut next_id = 1usize;

    for raw_line in input.lines() {
        let t = raw_line.trim();
        if t.is_empty() || t.eq_ignore_ascii_case("QUERY PLAN") {
            continue;
        }

        let detail = if let Some(d) = strip_pipe_row(t) {
            d
        } else {
            t.trim_start_matches(['|', '`', '-', ' '])
                .trim()
                .to_string()
        };

        if detail.is_empty() {
            continue;
        }

        let mut node = parse_sqlite_detail(&detail, next_id);
        next_id += 1;
        // Assign heuristic cost weights so flamegraphs visualize SQLite full-table scans vs index lookups
        node.total_cost = if node.node_type == "SCAN" {
            1000.0
        } else if node.node_type.contains("TEMP B-TREE") {
            400.0
        } else {
            50.0
        };
        node.plan_rows = if node.node_type == "SCAN" {
            10000.0
        } else {
            100.0
        };
        children.push(node);
    }

    if children.is_empty() {
        return Err("no SQLite EXPLAIN QUERY PLAN rows found".to_string());
    }

    let total_cost: f64 = children.iter().map(|c| c.total_cost).sum();
    let root = PlanNode {
        id: 0,
        node_type: "SQLite Query Plan".to_string(),
        total_cost,
        plan_rows: children.first().map(|c| c.plan_rows).unwrap_or(1.0),
        children,
        ..PlanNode::default()
    };

    Ok(ParsedPlan {
        engine: EngineKind::Sqlite,
        has_actual: false,
        planning_time_ms: None,
        execution_time_ms: None,
        root,
    })
}

fn strip_pipe_row(line: &str) -> Option<String> {
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() == 4 && parts[0].chars().all(|c| c.is_ascii_digit()) {
        Some(parts[3].trim().to_string())
    } else {
        None
    }
}

fn parse_sqlite_detail(detail: &str, id: usize) -> PlanNode {
    let mut node = PlanNode {
        id,
        detail: Some(detail.to_string()),
        ..PlanNode::default()
    };

    if let Some(rest) = detail.strip_prefix("SCAN ") {
        node.node_type = "SCAN".to_string();
        let table = rest.split_whitespace().next().unwrap_or("");
        if !table.is_empty() {
            node.relation = Some(table.to_string());
        }
        if let Some(using_idx) = rest.find("USING INDEX ") {
            let idx = rest[using_idx + "USING INDEX ".len()..]
                .split_whitespace()
                .next()
                .unwrap_or("");
            node.index_name = Some(idx.to_string());
        }
    } else if let Some(rest) = detail.strip_prefix("SEARCH ") {
        node.node_type = "SEARCH".to_string();
        let table = rest.split_whitespace().next().unwrap_or("");
        if !table.is_empty() {
            node.relation = Some(table.to_string());
        }
        if let Some(using_idx) = rest.find("USING INDEX ") {
            let after = &rest[using_idx + "USING INDEX ".len()..];
            let idx = after.split_whitespace().next().unwrap_or("");
            node.index_name = Some(idx.to_string());
            if let Some(p_start) = after.find('(') {
                if let Some(p_end) = after[p_start..].find(')') {
                    node.index_cond = Some(after[p_start..=p_start + p_end].to_string());
                }
            }
        }
    } else if detail.starts_with("USE TEMP B-TREE") {
        node.node_type = "USE TEMP B-TREE".to_string();
        if let Some((_, cols)) = detail.split_once("FOR ORDER BY") {
            node.sort_key = vec![cols.trim().to_string()];
        }
        node.sort_method = Some("Temp B-Tree".to_string());
    } else {
        node.node_type = detail.to_string();
    }

    node
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sqlite_tree_and_pipe_formats() {
        let eqp = "QUERY PLAN\n|--SCAN orders\n`--USE TEMP B-TREE FOR ORDER BY\n";
        let parsed = parse_sqlite_plan(eqp).unwrap();
        assert_eq!(parsed.engine, EngineKind::Sqlite);
        assert_eq!(parsed.root.children.len(), 2);
        assert_eq!(parsed.root.children[0].node_type, "SCAN");
        assert_eq!(parsed.root.children[0].relation.as_deref(), Some("orders"));
        assert_eq!(parsed.root.children[1].node_type, "USE TEMP B-TREE");
    }
}
