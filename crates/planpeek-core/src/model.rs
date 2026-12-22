use crate::json::escape_json_str;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    PostgresJson,
    PostgresText,
    Sqlite,
    DuckDb,
}

impl EngineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EngineKind::PostgresJson => "postgresql-json",
            EngineKind::PostgresText => "postgresql-text",
            EngineKind::Sqlite => "sqlite",
            EngineKind::DuckDb => "duckdb-json",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            EngineKind::PostgresJson => "PostgreSQL (JSON)",
            EngineKind::PostgresText => "PostgreSQL (Text)",
            EngineKind::Sqlite => "SQLite",
            EngineKind::DuckDb => "DuckDB (JSON)",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanNode {
    pub id: usize,
    pub node_type: String,
    pub relation: Option<String>,
    pub alias: Option<String>,
    pub index_name: Option<String>,
    pub startup_cost: f64,
    pub total_cost: f64,
    pub plan_rows: f64,
    pub actual_startup_time_ms: Option<f64>,
    pub actual_total_time_ms: Option<f64>,
    pub actual_rows: Option<f64>,
    pub actual_loops: f64,
    pub inclusive_ms: f64,
    pub self_ms: f64,
    pub shared_hit: u64,
    pub shared_read: u64,
    pub shared_dirtied: u64,
    pub shared_written: u64,
    pub temp_read: u64,
    pub temp_written: u64,
    pub rows_removed_by_filter: Option<f64>,
    pub filter: Option<String>,
    pub index_cond: Option<String>,
    pub join_filter: Option<String>,
    pub hash_cond: Option<String>,
    pub merge_cond: Option<String>,
    pub recheck_cond: Option<String>,
    pub sort_key: Vec<String>,
    pub sort_method: Option<String>,
    pub sort_space_type: Option<String>,
    pub sort_space_used_kb: Option<u64>,
    pub strategy: Option<String>,
    pub join_type: Option<String>,
    pub hash_batches: Option<u64>,
    pub peak_memory_kb: Option<u64>,
    pub parallel_aware: bool,
    pub detail: Option<String>,
    pub children: Vec<PlanNode>,
}

impl Default for PlanNode {
    fn default() -> Self {
        Self {
            id: 0,
            node_type: String::new(),
            relation: None,
            alias: None,
            index_name: None,
            startup_cost: 0.0,
            total_cost: 0.0,
            plan_rows: 0.0,
            actual_startup_time_ms: None,
            actual_total_time_ms: None,
            actual_rows: None,
            actual_loops: 1.0,
            inclusive_ms: 0.0,
            self_ms: 0.0,
            shared_hit: 0,
            shared_read: 0,
            shared_dirtied: 0,
            shared_written: 0,
            temp_read: 0,
            temp_written: 0,
            rows_removed_by_filter: None,
            filter: None,
            index_cond: None,
            join_filter: None,
            hash_cond: None,
            merge_cond: None,
            recheck_cond: None,
            sort_key: Vec::new(),
            sort_method: None,
            sort_space_type: None,
            sort_space_used_kb: None,
            strategy: None,
            join_type: None,
            hash_batches: None,
            peak_memory_kb: None,
            parallel_aware: false,
            detail: None,
            children: Vec::new(),
        }
    }
}

impl PlanNode {
    pub fn label(&self) -> String {
        match (&self.relation, &self.index_name) {
            (Some(rel), Some(idx)) => format!("{} on {} ({})", self.node_type, rel, idx),
            (Some(rel), None) => format!("{} on {}", self.node_type, rel),
            (None, Some(idx)) => format!("{} ({})", self.node_type, idx),
            (None, None) => self.node_type.clone(),
        }
    }

    pub fn misestimate_ratio(&self) -> Option<(f64, bool)> {
        let actual = self.actual_rows?;
        let est = self.plan_rows.max(1.0);
        let act = actual.max(1.0);
        if act >= est {
            Some((act / est, false)) // false = under-estimated
        } else {
            Some((est / act, true)) // true = over-estimated
        }
    }

    pub fn effective_misestimate_ratio(&self, limit_cap: Option<f64>) -> Option<(f64, bool)> {
        let (ratio, is_over) = self.misestimate_ratio()?;
        if is_over {
            if let Some(cap) = limit_cap {
                let actual = self.actual_rows?;
                if actual <= cap * self.actual_loops.max(1.0) {
                    return None;
                }
            }
        }
        Some((ratio, is_over))
    }

    pub fn child_limit_cap(&self, current_cap: Option<f64>) -> Option<f64> {
        if matches!(self.node_type.as_str(), "Limit" | "LIMIT") {
            let cap = self.actual_rows.or(Some(self.plan_rows));
            match (current_cap, cap) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (None, b) => b,
                (a, None) => a,
            }
        } else if matches!(
            self.node_type.as_str(),
            "Sort"
                | "Materialize"
                | "Hash"
                | "Aggregate"
                | "HashAggregate"
                | "GroupAggregate"
                | "MixedAggregate"
                | "WindowAgg"
                | "Unique"
                | "SetOp"
                | "CTE Scan"
                | "Memoize"
                | "SORT"
                | "TOP_N"
                | "ORDER_BY"
                | "HASH_GROUP_BY"
                | "UNGROUPED_AGGREGATE"
                | "PERFECT_HASH_GROUP_BY"
                | "WINDOW"
        ) {
            None
        } else {
            current_cap
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedPlan {
    pub engine: EngineKind,
    pub has_actual: bool,
    pub planning_time_ms: Option<f64>,
    pub execution_time_ms: Option<f64>,
    pub root: PlanNode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnostic {
    pub node_id: usize,
    pub severity: Severity,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub suggestion: Option<String>,
    pub impact_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IndexSuggestion {
    pub table: String,
    pub columns: Vec<String>,
    pub ddl: String,
    pub rationale: String,
    pub node_id: usize,
    pub self_ms: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeMetric {
    pub id: usize,
    pub label: String,
    pub node_type: String,
    pub relation: Option<String>,
    pub self_ms: f64,
    pub inclusive_ms: f64,
    pub self_pct: f64,
    pub plan_rows: f64,
    pub actual_rows: Option<f64>,
    pub actual_loops: f64,
    pub misestimate_ratio: Option<f64>,
    pub shared_hit: u64,
    pub shared_read: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisReport {
    pub engine: EngineKind,
    pub has_actual: bool,
    pub total_ms: f64,
    pub planning_time_ms: Option<f64>,
    pub execution_time_ms: Option<f64>,
    pub total_cost: f64,
    pub node_count: usize,
    pub total_shared_hit: u64,
    pub total_shared_read: u64,
    pub max_misestimate_ratio: f64,
    pub root: PlanNode,
    pub hotspots: Vec<NodeMetric>,
    pub diagnostics: Vec<Diagnostic>,
    pub index_suggestions: Vec<IndexSuggestion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NodeDiff {
    pub label: String,
    pub before_ms: Option<f64>,
    pub after_ms: Option<f64>,
    pub delta_ms: f64,
    pub before_rows: Option<f64>,
    pub after_rows: Option<f64>,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffReport {
    pub before_engine: EngineKind,
    pub after_engine: EngineKind,
    pub before_ms: f64,
    pub after_ms: f64,
    pub delta_ms: f64,
    pub delta_pct: f64,
    pub before_cost: f64,
    pub after_cost: f64,
    pub before_shared_read: u64,
    pub after_shared_read: u64,
    pub before_max_misestimate: f64,
    pub after_max_misestimate: f64,
    pub regression_detected: bool,
    pub summary: String,
    pub node_diffs: Vec<NodeDiff>,
    pub remaining_suggestions: Vec<IndexSuggestion>,
}

fn opt_f64_json(v: Option<f64>) -> String {
    match v {
        Some(n) if n.is_finite() => format!("{n:.3}"),
        _ => "null".to_string(),
    }
}

fn opt_str_json(v: Option<&str>) -> String {
    match v {
        Some(s) => escape_json_str(s),
        None => "null".to_string(),
    }
}

impl PlanNode {
    pub fn to_json(&self) -> String {
        let children_json: Vec<String> = self.children.iter().map(|c| c.to_json()).collect();
        let sort_key_json: Vec<String> = self.sort_key.iter().map(|k| escape_json_str(k)).collect();
        format!(
            concat!(
                "{{\"id\":{},\"node_type\":{},\"label\":{},\"relation\":{},\"alias\":{},\"index_name\":{},",
                "\"startup_cost\":{:.3},\"total_cost\":{:.3},\"plan_rows\":{:.3},",
                "\"actual_total_time_ms\":{},\"actual_rows\":{},\"actual_loops\":{:.3},",
                "\"inclusive_ms\":{:.3},\"self_ms\":{:.3},",
                "\"shared_hit\":{},\"shared_read\":{},\"temp_written\":{},",
                "\"rows_removed_by_filter\":{},\"filter\":{},\"index_cond\":{},\"hash_cond\":{},",
                "\"sort_key\":[{}],\"sort_method\":{},\"detail\":{},\"children\":[{}]}}"
            ),
            self.id,
            escape_json_str(&self.node_type),
            escape_json_str(&self.label()),
            opt_str_json(self.relation.as_deref()),
            opt_str_json(self.alias.as_deref()),
            opt_str_json(self.index_name.as_deref()),
            self.startup_cost,
            self.total_cost,
            self.plan_rows,
            opt_f64_json(self.actual_total_time_ms),
            opt_f64_json(self.actual_rows),
            self.actual_loops,
            self.inclusive_ms,
            self.self_ms,
            self.shared_hit,
            self.shared_read,
            self.temp_written,
            opt_f64_json(self.rows_removed_by_filter),
            opt_str_json(self.filter.as_deref()),
            opt_str_json(self.index_cond.as_deref()),
            opt_str_json(self.hash_cond.as_deref()),
            sort_key_json.join(","),
            opt_str_json(self.sort_method.as_deref()),
            opt_str_json(self.detail.as_deref()),
            children_json.join(","),
        )
    }
}

impl AnalysisReport {
    pub fn to_json(&self) -> String {
        let hotspots_json: Vec<String> = self
            .hotspots
            .iter()
            .map(|h| {
                format!(
                    "{{\"id\":{},\"label\":{},\"node_type\":{},\"relation\":{},\"self_ms\":{:.3},\"inclusive_ms\":{:.3},\"self_pct\":{:.2},\"plan_rows\":{:.3},\"actual_rows\":{},\"actual_loops\":{:.3},\"misestimate_ratio\":{},\"shared_hit\":{},\"shared_read\":{}}}",
                    h.id,
                    escape_json_str(&h.label),
                    escape_json_str(&h.node_type),
                    opt_str_json(h.relation.as_deref()),
                    h.self_ms,
                    h.inclusive_ms,
                    h.self_pct,
                    h.plan_rows,
                    opt_f64_json(h.actual_rows),
                    h.actual_loops,
                    opt_f64_json(h.misestimate_ratio),
                    h.shared_hit,
                    h.shared_read
                )
            })
            .collect();

        let diags_json: Vec<String> = self
            .diagnostics
            .iter()
            .map(|d| {
                format!(
                    "{{\"node_id\":{},\"severity\":{},\"kind\":{},\"title\":{},\"detail\":{},\"suggestion\":{},\"impact_ms\":{:.3}}}",
                    d.node_id,
                    escape_json_str(d.severity.as_str()),
                    escape_json_str(&d.kind),
                    escape_json_str(&d.title),
                    escape_json_str(&d.detail),
                    opt_str_json(d.suggestion.as_deref()),
                    d.impact_ms
                )
            })
            .collect();

        let idx_json: Vec<String> = self
            .index_suggestions
            .iter()
            .map(|s| {
                let cols: Vec<String> = s.columns.iter().map(|c| escape_json_str(c)).collect();
                format!(
                    "{{\"table\":{},\"columns\":[{}],\"ddl\":{},\"rationale\":{},\"node_id\":{},\"self_ms\":{:.3}}}",
                    escape_json_str(&s.table),
                    cols.join(","),
                    escape_json_str(&s.ddl),
                    escape_json_str(&s.rationale),
                    s.node_id,
                    s.self_ms
                )
            })
            .collect();

        format!(
            concat!(
                "{{\"engine\":{},\"engine_display\":{},\"has_actual\":{},",
                "\"total_ms\":{:.3},\"planning_time_ms\":{},\"execution_time_ms\":{},\"total_cost\":{:.3},",
                "\"node_count\":{},\"total_shared_hit\":{},\"total_shared_read\":{},\"max_misestimate_ratio\":{:.2},",
                "\"root\":{},\"hotspots\":[{}],\"diagnostics\":[{}],\"index_suggestions\":[{}]}}"
            ),
            escape_json_str(self.engine.as_str()),
            escape_json_str(self.engine.display_name()),
            self.has_actual,
            self.total_ms,
            opt_f64_json(self.planning_time_ms),
            opt_f64_json(self.execution_time_ms),
            self.total_cost,
            self.node_count,
            self.total_shared_hit,
            self.total_shared_read,
            self.max_misestimate_ratio,
            self.root.to_json(),
            hotspots_json.join(","),
            diags_json.join(","),
            idx_json.join(",")
        )
    }
}

impl DiffReport {
    pub fn to_json(&self) -> String {
        let nodes: Vec<String> = self
            .node_diffs
            .iter()
            .map(|n| {
                format!(
                    "{{\"label\":{},\"before_ms\":{},\"after_ms\":{},\"delta_ms\":{:.3},\"before_rows\":{},\"after_rows\":{},\"status\":{}}}",
                    escape_json_str(&n.label),
                    opt_f64_json(n.before_ms),
                    opt_f64_json(n.after_ms),
                    n.delta_ms,
                    opt_f64_json(n.before_rows),
                    opt_f64_json(n.after_rows),
                    escape_json_str(&n.status)
                )
            })
            .collect();
        let idx: Vec<String> = self
            .remaining_suggestions
            .iter()
            .map(|s| {
                format!(
                    "{{\"table\":{},\"ddl\":{},\"rationale\":{}}}",
                    escape_json_str(&s.table),
                    escape_json_str(&s.ddl),
                    escape_json_str(&s.rationale)
                )
            })
            .collect();

        format!(
            concat!(
                "{{\"before_engine\":{},\"after_engine\":{},",
                "\"before_ms\":{:.3},\"after_ms\":{:.3},\"delta_ms\":{:.3},\"delta_pct\":{:.2},",
                "\"before_cost\":{:.3},\"after_cost\":{:.3},",
                "\"before_shared_read\":{},\"after_shared_read\":{},",
                "\"before_max_misestimate\":{:.2},\"after_max_misestimate\":{:.2},",
                "\"regression_detected\":{},\"summary\":{},\"node_diffs\":[{}],\"remaining_suggestions\":[{}]}}"
            ),
            escape_json_str(self.before_engine.as_str()),
            escape_json_str(self.after_engine.as_str()),
            self.before_ms,
            self.after_ms,
            self.delta_ms,
            self.delta_pct,
            self.before_cost,
            self.after_cost,
            self.before_shared_read,
            self.after_shared_read,
            self.before_max_misestimate,
            self.after_max_misestimate,
            self.regression_detected,
            escape_json_str(&self.summary),
            nodes.join(","),
            idx.join(",")
        )
    }
}
