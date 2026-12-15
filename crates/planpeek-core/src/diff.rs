use std::collections::BTreeMap;

use crate::model::{AnalysisReport, DiffReport, NodeDiff, PlanNode};

pub fn diff_reports(
    before: &AnalysisReport,
    after: &AnalysisReport,
    regression_pct_threshold: f64,
) -> DiffReport {
    let before_ms = before.total_ms;
    let after_ms = after.total_ms;
    let delta_ms = after_ms - before_ms;
    let delta_pct = if before_ms > 0.0001 {
        (delta_ms / before_ms) * 100.0
    } else {
        0.0
    };

    let mut before_nodes: BTreeMap<String, (f64, Option<f64>)> = BTreeMap::new();
    flatten_nodes(&before.root, &mut before_nodes);
    let mut after_nodes: BTreeMap<String, (f64, Option<f64>)> = BTreeMap::new();
    flatten_nodes(&after.root, &mut after_nodes);

    let mut all_keys: Vec<String> = before_nodes.keys().cloned().collect();
    for k in after_nodes.keys() {
        if !before_nodes.contains_key(k) {
            all_keys.push(k.clone());
        }
    }

    let mut node_diffs = Vec::new();
    for key in all_keys {
        let b = before_nodes.get(&key).copied();
        let a = after_nodes.get(&key).copied();
        let (b_ms, b_rows) = match b {
            Some((ms, r)) => (Some(ms), r),
            None => (None, None),
        };
        let (a_ms, a_rows) = match a {
            Some((ms, r)) => (Some(ms), r),
            None => (None, None),
        };
        let d_ms = a_ms.unwrap_or(0.0) - b_ms.unwrap_or(0.0);
        let status = match (b_ms, a_ms) {
            (None, Some(_)) => "added".to_string(),
            (Some(_), None) => "removed".to_string(),
            (Some(bm), Some(am)) if am < bm * 0.90 => "improved".to_string(),
            (Some(bm), Some(am)) if am > bm * 1.10 => "regressed".to_string(),
            _ => "unchanged".to_string(),
        };
        node_diffs.push(NodeDiff {
            label: key,
            before_ms: b_ms,
            after_ms: a_ms,
            delta_ms: d_ms,
            before_rows: b_rows,
            after_rows: a_rows,
            status,
        });
    }

    node_diffs.sort_by(|a, b| {
        b.delta_ms
            .abs()
            .partial_cmp(&a.delta_ms.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let regression_detected = delta_pct > regression_pct_threshold
        || (after.total_shared_read > before.total_shared_read.saturating_mul(2)
            && after.total_shared_read > 500);

    let summary = if delta_ms < -0.01 && before_ms > 0.001 {
        let speedup = before_ms / after_ms.max(0.001);
        format!(
            "Improved: {:.2} ms -> {:.2} ms ({:+.1}%, {:.1}x faster)",
            before_ms, after_ms, delta_pct, speedup
        )
    } else if regression_detected {
        format!(
            "Regression: {:.2} ms -> {:.2} ms ({:+.1}%)",
            before_ms, after_ms, delta_pct
        )
    } else {
        format!(
            "Neutral: {:.2} ms -> {:.2} ms ({:+.1}%)",
            before_ms, after_ms, delta_pct
        )
    };

    DiffReport {
        before_engine: before.engine,
        after_engine: after.engine,
        before_ms,
        after_ms,
        delta_ms,
        delta_pct,
        before_cost: before.total_cost,
        after_cost: after.total_cost,
        before_shared_read: before.total_shared_read,
        after_shared_read: after.total_shared_read,
        before_max_misestimate: before.max_misestimate_ratio,
        after_max_misestimate: after.max_misestimate_ratio,
        regression_detected,
        summary,
        node_diffs,
        remaining_suggestions: after.index_suggestions.clone(),
    }
}

fn flatten_nodes(node: &PlanNode, map: &mut BTreeMap<String, (f64, Option<f64>)>) {
    let key = node.label();
    let entry = map.entry(key).or_insert((0.0, None));
    entry.0 += node.self_ms;
    if let Some(r) = node.actual_rows {
        entry.1 = Some(entry.1.unwrap_or(0.0) + r);
    }
    for child in &node.children {
        flatten_nodes(child, map);
    }
}
