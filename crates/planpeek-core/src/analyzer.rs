use crate::advisor::{collect_advisor_diagnostics, suggest_indexes};
use crate::model::{AnalysisReport, Diagnostic, NodeMetric, ParsedPlan, PlanNode, Severity};

pub fn analyze_parsed(mut parsed: ParsedPlan, misestimate_threshold: f64) -> AnalysisReport {
    let has_actual = parsed.has_actual;
    compute_timings(&mut parsed.root, has_actual);

    let root_weight = parsed.root.inclusive_ms.max(0.001);
    let total_ms = if has_actual {
        parsed
            .execution_time_ms
            .unwrap_or(parsed.root.inclusive_ms)
            .max(parsed.root.inclusive_ms)
    } else {
        parsed.root.total_cost
    };

    let mut hotspots = Vec::new();
    let mut diagnostics = Vec::new();
    let is_pg = matches!(
        parsed.engine,
        crate::model::EngineKind::PostgresJson | crate::model::EngineKind::PostgresText
    );
    let total_shared_hit = if is_pg {
        parsed.root.shared_hit
    } else {
        sum_shared_hit(&parsed.root)
    };
    let total_shared_read = if is_pg {
        parsed.root.shared_read
    } else {
        sum_shared_read(&parsed.root)
    };
    let mut max_misestimate_ratio = 1.0f64;

    collect_stats(
        &parsed.root,
        is_pg,
        has_actual,
        root_weight,
        misestimate_threshold,
        None,
        &mut hotspots,
        &mut diagnostics,
        &mut max_misestimate_ratio,
    );

    if !has_actual {
        diagnostics.push(Diagnostic {
            node_id: parsed.root.id,
            severity: Severity::Info,
            kind: "estimated-only".to_string(),
            title: "Estimated plan only (no actual runtime metrics)".to_string(),
            detail: "Run `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` to measure real execution times, actual row counts, and buffer hits/reads.".to_string(),
            suggestion: None,
            impact_ms: 0.0,
        });
    }

    hotspots.sort_by(|a, b| {
        b.self_ms
            .partial_cmp(&a.self_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    diagnostics.sort_by(|a, b| {
        b.severity.cmp(&a.severity).then_with(|| {
            b.impact_ms
                .partial_cmp(&a.impact_ms)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });

    let index_suggestions = suggest_indexes(&parsed.root, parsed.engine, root_weight);
    let node_count = hotspots.len();
    let total_cost = parsed.root.total_cost;

    AnalysisReport {
        engine: parsed.engine,
        has_actual,
        total_ms,
        planning_time_ms: parsed.planning_time_ms,
        execution_time_ms: parsed.execution_time_ms,
        total_cost,
        node_count,
        total_shared_hit,
        total_shared_read,
        max_misestimate_ratio,
        root: parsed.root,
        hotspots,
        diagnostics,
        index_suggestions,
    }
}

fn sum_shared_hit(node: &PlanNode) -> u64 {
    node.shared_hit + node.children.iter().map(sum_shared_hit).sum::<u64>()
}

fn sum_shared_read(node: &PlanNode) -> u64 {
    node.shared_read + node.children.iter().map(sum_shared_read).sum::<u64>()
}

fn compute_timings(node: &mut PlanNode, has_actual: bool) {
    for child in &mut node.children {
        compute_timings(child, has_actual);
    }

    let child_sum: f64 = node.children.iter().map(|c| c.inclusive_ms).sum();
    if has_actual {
        let inclusive = match node.actual_total_time_ms {
            Some(t) => t * node.actual_loops.max(0.0),
            None => child_sum,
        };
        node.inclusive_ms = inclusive.max(0.0);
        node.self_ms = (node.inclusive_ms - child_sum).max(0.0);
    } else {
        // Fallback to planner cost when actual timing is unavailable (plain EXPLAIN or SQLite)
        let inclusive = node.total_cost.max(child_sum);
        node.inclusive_ms = inclusive;
        node.self_ms = (inclusive - child_sum).max(0.0);
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_stats(
    node: &PlanNode,
    is_pg: bool,
    has_actual: bool,
    root_weight: f64,
    misestimate_threshold: f64,
    limit_cap: Option<f64>,
    hotspots: &mut Vec<NodeMetric>,
    diagnostics: &mut Vec<Diagnostic>,
    max_misestimate_ratio: &mut f64,
) {
    let child_hit: u64 = node.children.iter().map(|c| c.shared_hit).sum();
    let child_read: u64 = node.children.iter().map(|c| c.shared_read).sum();
    let child_temp: u64 = node.children.iter().map(|c| c.temp_written).sum();
    let self_hit = if is_pg {
        node.shared_hit.saturating_sub(child_hit)
    } else {
        node.shared_hit
    };
    let self_read = if is_pg {
        node.shared_read.saturating_sub(child_read)
    } else {
        node.shared_read
    };
    let self_temp = if is_pg {
        node.temp_written.saturating_sub(child_temp)
    } else {
        node.temp_written
    };

    let effective_misestimate = node.effective_misestimate_ratio(limit_cap);
    let misestimate = effective_misestimate.map(|(r, _)| r);
    if let Some(r) = misestimate {
        if r > *max_misestimate_ratio {
            *max_misestimate_ratio = r;
        }
    }

    let self_pct = if root_weight > 0.0 {
        (node.self_ms / root_weight) * 100.0
    } else {
        0.0
    };

    hotspots.push(NodeMetric {
        id: node.id,
        label: node.label(),
        node_type: node.node_type.clone(),
        relation: node.relation.clone(),
        self_ms: node.self_ms,
        inclusive_ms: node.inclusive_ms,
        self_pct,
        plan_rows: node.plan_rows,
        actual_rows: node.actual_rows,
        actual_loops: node.actual_loops,
        misestimate_ratio: misestimate,
        shared_hit: self_hit,
        shared_read: self_read,
    });

    // 1. Row-estimate skew diagnostic
    if let Some((ratio, is_over)) = effective_misestimate {
        if ratio >= misestimate_threshold {
            let direction = if is_over {
                "over-estimated"
            } else {
                "under-estimated"
            };
            let sev = if ratio >= 100.0 {
                Severity::Critical
            } else {
                Severity::Warning
            };
            let table_hint = node
                .relation
                .as_deref()
                .map(|t| format!("Run `ANALYZE {t};` or add extended statistics (`CREATE STATISTICS`) on correlated filter columns."))
                .unwrap_or_else(|| "Run `ANALYZE` on underlying tables to refresh planner histogram/MCV stats.".to_string());
            diagnostics.push(Diagnostic {
                node_id: node.id,
                severity: sev,
                kind: "row-misestimate".to_string(),
                title: format!(
                    "{:.0}x row {} on {}",
                    ratio,
                    direction,
                    node.label()
                ),
                detail: format!(
                    "Planner estimated {:.0} rows, actual was {:.0} rows (loops: {:.0}). Severe cardinality skew causes wrong join strategies (Nested Loop instead of Hash Join) and under-sized work_mem.",
                    node.plan_rows,
                    node.actual_rows.unwrap_or(0.0),
                    node.actual_loops
                ),
                suggestion: Some(table_hint),
                impact_ms: node.self_ms,
            });
        }
    }

    // 2. Sequential scan on large table / heavy filter waste
    let is_seq = matches!(
        node.node_type.as_str(),
        "Seq Scan" | "Parallel Seq Scan" | "SCAN" | "SEQ_SCAN"
    );
    if is_seq {
        let scanned_rows =
            node.actual_rows.unwrap_or(node.plan_rows) + node.rows_removed_by_filter.unwrap_or(0.0);
        let removed = node.rows_removed_by_filter.unwrap_or(0.0);
        if (!has_actual && node.node_type == "SCAN")
            || scanned_rows >= 5_000.0
            || self_pct >= 25.0
            || removed >= 5_000.0
        {
            let sev = if self_pct >= 40.0 || removed >= 50_000.0 {
                Severity::Critical
            } else {
                Severity::Warning
            };
            diagnostics.push(Diagnostic {
                node_id: node.id,
                severity: sev,
                kind: "seq-scan".to_string(),
                title: format!("Full table scan on {}", node.label()),
                detail: if removed > 0.0 {
                    format!(
                        "Scanned ~{:.0} rows and discarded {:.0} rows by filter ({:.1}% of total plan weight).",
                        scanned_rows, removed, self_pct
                    )
                } else {
                    format!(
                        "Full scan accounts for {:.1}% of total plan weight ({:.2} {}).",
                        self_pct,
                        node.self_ms,
                        if has_actual { "ms" } else { "cost" }
                    )
                },
                suggestion: None,
                impact_ms: node.self_ms,
            });
        }
    }

    // 3 & 4. Extended advisor diagnostics (non-sargable filters, Nested Loop >= 100, Sort/Hash spills)
    collect_advisor_diagnostics(node, self_pct, self_temp, diagnostics);

    // 5. Heavy shared buffer reads (cold cache / I/O bound)
    if self_read >= 1_000 && self_read > self_hit {
        diagnostics.push(Diagnostic {
            node_id: node.id,
            severity: Severity::Warning,
            kind: "cold-io".to_string(),
            title: format!(
                "High physical disk/OS-cache reads ({} blocks) at {}",
                self_read,
                node.label()
            ),
            detail: format!(
                "Shared Hit: {} blocks vs Shared Read: {} blocks (~{:.1} MB read from storage/OS cache).",
                self_hit,
                self_read,
                (self_read as f64 * 8.0) / 1024.0
            ),
            suggestion: Some("Reduce touched pages with a covering index or partial index to keep working set in shared_buffers.".to_string()),
            impact_ms: node.self_ms,
        });
    }

    let child_cap = node.child_limit_cap(limit_cap);
    for child in &node.children {
        collect_stats(
            child,
            is_pg,
            has_actual,
            root_weight,
            misestimate_threshold,
            child_cap,
            hotspots,
            diagnostics,
            max_misestimate_ratio,
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::analyze_str;

    #[test]
    fn limit_capped_index_scan_is_not_flagged_as_row_misestimate() {
        let after = include_str!("../../../fixtures/pg_after.json");
        let after_rep = analyze_str(after, 10.0).unwrap();
        assert!(
            after_rep.max_misestimate_ratio < 5.0,
            "expected max_misestimate_ratio < 5.0 for Limit-capped pg_after.json, got {}",
            after_rep.max_misestimate_ratio
        );
        assert!(
            !after_rep
                .diagnostics
                .iter()
                .any(|d| d.kind == "row-misestimate"),
            "expected zero row-misestimate diagnostics on pg_after.json, got {:?}",
            after_rep.diagnostics
        );

        let before = include_str!("../../../fixtures/pg_before.json");
        let before_rep = analyze_str(before, 10.0).unwrap();
        assert!(
            before_rep.max_misestimate_ratio >= 142_000.0,
            "expected pg_before.json to still catch 142000x under-estimate on Seq Scan, got {}",
            before_rep.max_misestimate_ratio
        );
        assert!(
            before_rep
                .diagnostics
                .iter()
                .any(|d| d.kind == "row-misestimate" && d.title.contains("Seq Scan")),
            "expected row-misestimate diagnostic on Seq Scan in pg_before.json"
        );
        assert!(
            !before_rep
                .diagnostics
                .iter()
                .any(|d| d.kind == "row-misestimate" && d.title.contains("Sort")),
            "expected Sort under Limit in pg_before.json not to be flagged as row-misestimate, got {:?}",
            before_rep.diagnostics
        );
    }
}
