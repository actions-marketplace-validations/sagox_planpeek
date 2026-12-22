use crate::model::{EngineKind, ParsedPlan, PlanNode};

pub fn parse_pg_text(input: &str) -> Result<ParsedPlan, String> {
    let mut planning_time_ms = None;
    let mut execution_time_ms = None;
    let mut stack: Vec<(usize, PlanNode)> = Vec::new();
    let mut next_id = 0usize;
    let mut has_actual = false;

    for raw_line in input.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("Planning Time:") {
            planning_time_ms = parse_ms(rest);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Execution Time:") {
            execution_time_ms = parse_ms(rest);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Planning time:") {
            planning_time_ms = parse_ms(rest);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Execution time:") {
            execution_time_ms = parse_ms(rest);
            continue;
        }

        let leading_spaces = line.chars().take_while(|c| *c == ' ').count();
        let is_arrow = trimmed.starts_with("->");
        let is_root_node = stack.is_empty() && trimmed.contains("(cost=");

        if is_arrow || is_root_node {
            let body = if is_arrow {
                trimmed.trim_start_matches("->").trim()
            } else {
                trimmed
            };
            let indent = if is_arrow {
                line.find("->").unwrap_or(leading_spaces) + 2
            } else {
                0
            };

            let node = parse_header_line(body, next_id)?;
            next_id += 1;
            if node.actual_total_time_ms.is_some() || node.actual_rows.is_some() {
                has_actual = true;
            }
            if node.node_type.is_empty() {
                continue;
            }

            while stack.len() > 1 && stack.last().is_some_and(|(ind, _)| *ind >= indent) {
                let (_, finished) = stack.pop().unwrap();
                if let Some((_, parent)) = stack.last_mut() {
                    parent.children.push(finished);
                }
            }
            if stack.len() == 1 && stack[0].0 >= indent && is_arrow {
                // Sibling at root level shouldn't happen unless malformed, keep under root
            }
            stack.push((indent, node));
            continue;
        }

        // Metadata line belonging to the most recent node
        if let Some((_, current)) = stack.last_mut() {
            apply_attribute_line(current, trimmed);
        }
    }

    while stack.len() > 1 {
        let (_, finished) = stack.pop().unwrap();
        if let Some((_, parent)) = stack.last_mut() {
            parent.children.push(finished);
        }
    }

    let (_, root) = stack.pop().ok_or_else(|| {
        "could not parse plan nodes; expected PostgreSQL EXPLAIN JSON/text, SQLite EXPLAIN QUERY PLAN, or DuckDB JSON".to_string()
    })?;

    Ok(ParsedPlan {
        engine: EngineKind::PostgresText,
        has_actual,
        planning_time_ms,
        execution_time_ms,
        root,
    })
}

fn parse_header_line(body: &str, id: usize) -> Result<PlanNode, String> {
    let mut node = PlanNode {
        id,
        ..PlanNode::default()
    };

    let (title_part, metrics_part) = match body.find("(cost=") {
        Some(idx) => (body[..idx].trim(), &body[idx..]),
        None => (body.trim(), ""),
    };

    parse_node_title(title_part, &mut node);

    // Parse parenthesized groups like `(cost=0.00..25.00 rows=1000 width=32)`
    // and `(actual time=0.012..1.450 rows=1000 loops=1)`
    let mut rest = metrics_part;
    while let Some(start) = rest.find('(') {
        if let Some(end_rel) = rest[start..].find(')') {
            let group = &rest[start + 1..start + end_rel];
            if group.starts_with("cost=") {
                parse_cost_group(group, &mut node);
            } else if group.starts_with("actual ") {
                parse_actual_group(group, &mut node);
            }
            rest = &rest[start + end_rel + 1..];
        } else {
            break;
        }
    }

    Ok(node)
}

fn parse_node_title(title: &str, node: &mut PlanNode) {
    // Handle `Parallel Seq Scan on orders o` or `Index Scan using idx_orders on orders o`
    let clean = title
        .strip_prefix("Parallel ")
        .inspect(|_| {
            node.parallel_aware = true;
        })
        .unwrap_or(title);

    if let Some((left, right)) = clean.split_once(" on ") {
        let mut op_parts = left.splitn(2, " using ");
        node.node_type = op_parts.next().unwrap_or("").trim().to_string();
        if let Some(idx_part) = op_parts.next() {
            node.index_name = Some(idx_part.trim().to_string());
        }
        let mut rel_parts = right.split_whitespace();
        if let Some(rel) = rel_parts.next() {
            node.relation = Some(rel.to_string());
        }
        if let Some(alias) = rel_parts.next() {
            node.alias = Some(alias.to_string());
        }
    } else if let Some((left, idx_part)) = clean.split_once(" using ") {
        node.node_type = left.trim().to_string();
        node.index_name = Some(idx_part.trim().to_string());
    } else {
        node.node_type = clean.trim().to_string();
    }
}

fn parse_cost_group(group: &str, node: &mut PlanNode) {
    for part in group.split_whitespace() {
        if let Some(val) = part.strip_prefix("cost=") {
            if let Some((s, t)) = val.split_once("..") {
                node.startup_cost = s.parse().unwrap_or(0.0);
                node.total_cost = t.parse().unwrap_or(0.0);
            }
        } else if let Some(val) = part.strip_prefix("rows=") {
            node.plan_rows = val.parse().unwrap_or(0.0);
        }
    }
}

fn parse_actual_group(group: &str, node: &mut PlanNode) {
    if group.contains("never executed") {
        node.actual_total_time_ms = Some(0.0);
        node.actual_rows = Some(0.0);
        node.actual_loops = 0.0;
        return;
    }
    for part in group.split_whitespace() {
        if let Some(val) = part.strip_prefix("time=") {
            if let Some((s, t)) = val.split_once("..") {
                node.actual_startup_time_ms = s.parse().ok();
                node.actual_total_time_ms = t.parse().ok();
            }
        } else if let Some(val) = part.strip_prefix("rows=") {
            node.actual_rows = val.parse().ok();
        } else if let Some(val) = part.strip_prefix("loops=") {
            node.actual_loops = val.parse::<f64>().unwrap_or(1.0).max(1.0);
        }
    }
}

fn apply_attribute_line(node: &mut PlanNode, line: &str) {
    if let Some(v) = line.strip_prefix("Filter:") {
        node.filter = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Index Cond:") {
        node.index_cond = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Join Filter:") {
        node.join_filter = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Hash Cond:") {
        node.hash_cond = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Merge Cond:") {
        node.merge_cond = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Recheck Cond:") {
        node.recheck_cond = Some(v.trim().to_string());
    } else if let Some(v) = line.strip_prefix("Rows Removed by Filter:") {
        node.rows_removed_by_filter = v.trim().parse().ok();
    } else if let Some(v) = line.strip_prefix("Sort Key:") {
        node.sort_key = v
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    } else if let Some(v) = line.strip_prefix("Sort Method:") {
        let rest = v.trim();
        if let Some((method, space)) = rest.split_once("  ") {
            node.sort_method = Some(method.trim().to_string());
            let sp = space.trim();
            if let Some(rest_kb) = sp.strip_prefix("Disk:") {
                node.sort_space_type = Some("Disk".to_string());
                node.sort_space_used_kb = rest_kb.trim().trim_end_matches("kB").trim().parse().ok();
            } else if let Some(rest_kb) = sp.strip_prefix("Memory:") {
                node.sort_space_type = Some("Memory".to_string());
                node.sort_space_used_kb = rest_kb.trim().trim_end_matches("kB").trim().parse().ok();
            }
        } else {
            node.sort_method = Some(rest.to_string());
        }
    } else if let Some(v) = line.strip_prefix("Buckets:") {
        // Buckets: 1024  Batches: 16  Memory Usage: 4096kB
        for part in v.split("  ") {
            let p = part.trim();
            if let Some(b) = p.strip_prefix("Batches:") {
                node.hash_batches = b.trim().parse().ok();
            } else if let Some(m) = p.strip_prefix("Memory Usage:") {
                node.peak_memory_kb = m.trim().trim_end_matches("kB").trim().parse().ok();
            }
        }
    } else if let Some(v) = line.strip_prefix("Buffers:") {
        // Buffers: shared hit=120 read=4500 written=12, temp written=6025
        for section in v.split(',') {
            let tokens: Vec<&str> = section.split_whitespace().collect();
            let prefix = tokens.first().copied().unwrap_or("");
            for tok in tokens.iter().skip(1) {
                if let Some((k, val)) = tok.split_once('=') {
                    let n: u64 = val.parse().unwrap_or(0);
                    match (prefix, k) {
                        ("shared", "hit") => node.shared_hit += n,
                        ("shared", "read") => node.shared_read += n,
                        ("shared", "dirtied") => node.shared_dirtied += n,
                        ("shared", "written") => node.shared_written += n,
                        ("temp", "read") => node.temp_read += n,
                        ("temp", "written") => node.temp_written += n,
                        _ => {}
                    }
                }
            }
        }
    }
}

fn parse_ms(raw: &str) -> Option<f64> {
    raw.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_postgres_text_explain_analyze() {
        let txt = r#"
Limit  (cost=1200.50..1200.75 rows=25 width=64) (actual time=412.100..412.450 rows=25 loops=1)
  Buffers: shared hit=40 read=8200
  ->  Sort  (cost=1200.50..1350.00 rows=59800 width=64) (actual time=412.095..412.300 rows=25 loops=1)
        Sort Key: created_at DESC
        Sort Method: external merge  Disk: 18432kB
        Buffers: shared hit=40 read=8200, temp written=2304
        ->  Seq Scan on orders o  (cost=0.00..900.00 rows=5 width=64) (actual time=0.080..350.200 rows=59800 loops=1)
              Filter: ((status = 'pending'::text) AND (org_id = 42))
              Rows Removed by Filter: 940200
              Buffers: shared hit=40 read=8200
Planning Time: 0.350 ms
Execution Time: 413.100 ms
"#;
        let parsed = parse_pg_text(txt).unwrap();
        assert_eq!(parsed.engine, EngineKind::PostgresText);
        assert!(parsed.has_actual);
        assert_eq!(parsed.execution_time_ms, Some(413.1));
        assert_eq!(parsed.root.node_type, "Limit");
        let sort = &parsed.root.children[0];
        assert_eq!(sort.node_type, "Sort");
        assert_eq!(sort.sort_space_type.as_deref(), Some("Disk"));
        assert_eq!(sort.temp_written, 2304);
        let scan = &sort.children[0];
        assert_eq!(scan.node_type, "Seq Scan");
        assert_eq!(scan.relation.as_deref(), Some("orders"));
        assert_eq!(scan.alias.as_deref(), Some("o"));
        assert_eq!(scan.actual_rows, Some(59800.0));
        assert_eq!(scan.shared_read, 8200);
    }
}
