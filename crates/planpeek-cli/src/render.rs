use planpeek_core::model::{AnalysisReport, DiffReport, Severity};
use planpeek_core::ScanReport;

pub fn render_analysis_text(rep: &AnalysisReport, share_url: Option<&str>) -> String {
    let mut out = String::new();
    let unit = if rep.has_actual { "ms" } else { "cost" };
    out.push_str(&format!(
        "planpeek — {} | total: {:.2} {} | nodes: {} | max row skew: {:.1}x | buffers hit={} read={}\n",
        rep.engine.display_name(),
        rep.total_ms,
        unit,
        rep.node_count,
        rep.max_misestimate_ratio,
        rep.total_shared_hit,
        rep.total_shared_read
    ));

    if let (Some(p), Some(e)) = (rep.planning_time_ms, rep.execution_time_ms) {
        out.push_str(&format!("Planning: {p:.2} ms | Execution: {e:.2} ms\n"));
    }

    out.push_str("\nTop Hotspots (by self time):\n");
    for h in rep.hotspots.iter().take(6) {
        let rows_str = match h.actual_rows {
            Some(ar) => format!("est={:.0} act={:.0}", h.plan_rows, ar),
            None => format!("est={:.0}", h.plan_rows),
        };
        let skew = match h.misestimate_ratio {
            Some(r) if r >= 10.0 => format!(" [{r:.0}x skew]"),
            _ => String::new(),
        };
        out.push_str(&format!(
            "  - {:<36} self={:>7.2} {} ({:>5.1}%)  {}  loops={:.0}{}\n",
            h.label, h.self_ms, unit, h.self_pct, rows_str, h.actual_loops, skew
        ));
    }

    if !rep.diagnostics.is_empty() {
        out.push_str("\nDiagnostics:\n");
        for d in &rep.diagnostics {
            let tag = match d.severity {
                Severity::Critical => "[CRIT]",
                Severity::Warning => "[WARN]",
                Severity::Info => "[INFO]",
            };
            out.push_str(&format!("  {tag} {}\n", d.title));
            out.push_str(&format!("         {}\n", d.detail));
            if let Some(sug) = &d.suggestion {
                out.push_str(&format!("         Fix: {sug}\n"));
            }
        }
    }

    if !rep.index_suggestions.is_empty() {
        out.push_str("\nIndex Candidates (heuristic DDL — verify pg_stats/existing indexes):\n");
        for s in &rep.index_suggestions {
            out.push_str(&format!("  {}\n", s.ddl));
        }
    }

    if let Some(url) = share_url {
        out.push_str(&format!(
            "\nInteractive Flamegraph (zero-upload #fragment):\n  {url}\n"
        ));
    }

    out
}

pub fn render_analysis_markdown(rep: &AnalysisReport, share_url: Option<&str>) -> String {
    let mut out = String::new();
    let unit = if rep.has_actual { "ms" } else { "cost" };
    out.push_str(&format!(
        "### planpeek Analysis (`{}`)\n\n",
        rep.engine.display_name()
    ));
    out.push_str(&format!(
        "- **Total:** `{:.2} {}` ({} nodes)\n- **Max Row Skew:** `{:.1}x`\n- **Buffers:** `hit={}` · `read={}`\n\n",
        rep.total_ms, unit, rep.node_count, rep.max_misestimate_ratio, rep.total_shared_hit, rep.total_shared_read
    ));

    out.push_str("| Node | Self | % | Est Rows | Actual Rows |\n|---|---:|---:|---:|---:|\n");
    for h in rep.hotspots.iter().take(6) {
        let act = h
            .actual_rows
            .map(|r| format!("{r:.0}"))
            .unwrap_or_else(|| "n/a".to_string());
        out.push_str(&format!(
            "| `{}` | `{:.2} {}` | `{:.1}%` | `{:.0}` | `{}` |\n",
            h.label, h.self_ms, unit, h.self_pct, h.plan_rows, act
        ));
    }

    if !rep.index_suggestions.is_empty() {
        out.push_str("\n**Suggested Index Candidates:**\n```sql\n");
        for s in &rep.index_suggestions {
            out.push_str(&format!("{}\n", s.ddl));
        }
        out.push_str("```\n");
    }

    if let Some(url) = share_url {
        out.push_str(&format!(
            "\n[Open interactive flamegraph (zero server upload)]({url})\n"
        ));
    }
    out
}

pub fn render_diff_text(diff: &DiffReport, share_url: Option<&str>) -> String {
    let mut out = String::new();
    out.push_str(&format!("planpeek diff — {}\n", diff.summary));
    out.push_str(&format!(
        "Cost: {:.1} -> {:.1} | Shared Read: {} -> {} | Max Row Skew: {:.1}x -> {:.1}x\n\n",
        diff.before_cost,
        diff.after_cost,
        diff.before_shared_read,
        diff.after_shared_read,
        diff.before_max_misestimate,
        diff.after_max_misestimate
    ));
    out.push_str("Node Changes:\n");
    for n in diff.node_diffs.iter().take(10) {
        let b = n
            .before_ms
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "-".to_string());
        let a = n
            .after_ms
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "-".to_string());
        out.push_str(&format!(
            "  [{:<9}] {:<36} before={:<8} after={:<8} delta={:+.2} ms\n",
            n.status, n.label, b, a, n.delta_ms
        ));
    }
    if !diff.remaining_suggestions.is_empty() {
        out.push_str("\nRemaining Index Candidates (after plan):\n");
        for s in &diff.remaining_suggestions {
            out.push_str(&format!("  {}\n", s.ddl));
        }
    }
    if let Some(url) = share_url {
        out.push_str(&format!(
            "\nInteractive Flamegraph (after plan):\n  {url}\n"
        ));
    }
    out
}

pub fn render_diff_markdown(diff: &DiffReport, share_url: Option<&str>) -> String {
    let mut out = String::new();
    let badge = if diff.regression_detected {
        "REGRESSION"
    } else if diff.delta_ms < -0.01 {
        "IMPROVED"
    } else {
        "OK"
    };
    out.push_str(&format!("### planpeek Plan Diff [{badge}]\n\n"));
    out.push_str(&format!("**{}**\n\n", diff.summary));
    out.push_str("| Metric | Before | After | Delta |\n|---|---:|---:|---:|\n");
    out.push_str(&format!(
        "| Execution Time | `{:.2} ms` | `{:.2} ms` | `{:+.2} ms ({:+.1}%)` |\n",
        diff.before_ms, diff.after_ms, diff.delta_ms, diff.delta_pct
    ));
    out.push_str(&format!(
        "| Planner Cost | `{:.1}` | `{:.1}` | `{:+.1}` |\n",
        diff.before_cost,
        diff.after_cost,
        diff.after_cost - diff.before_cost
    ));
    out.push_str(&format!(
        "| Shared Read Blocks | `{}` | `{}` | `{:+}` |\n",
        diff.before_shared_read,
        diff.after_shared_read,
        diff.after_shared_read as i64 - diff.before_shared_read as i64
    ));
    out.push_str(&format!(
        "| Max Row Skew | `{:.1}x` | `{:.1}x` | — |\n",
        diff.before_max_misestimate, diff.after_max_misestimate
    ));

    if !diff.remaining_suggestions.is_empty() {
        out.push_str(
            "\n<details><summary>CREATE INDEX candidates on after plan</summary>\n\n```sql\n",
        );
        for s in &diff.remaining_suggestions {
            out.push_str(&format!("{}\n", s.ddl));
        }
        out.push_str("```\n\n</details>\n");
    }

    if let Some(url) = share_url {
        out.push_str(&format!(
            "\n[Inspect interactive WASM flamegraph (zero server upload)]({url})\n"
        ));
    }
    out
}

pub fn render_scan_text(rep: &ScanReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "planpeek scan — {} | files: {} | statements: {} | issues: {} (crit={} warn={} info={})\n",
        rep.root_path,
        rep.files_scanned,
        rep.statements_scanned,
        rep.issues.len(),
        rep.critical_count,
        rep.warning_count,
        rep.info_count
    ));

    if rep.issues.is_empty() {
        out.push_str("\nNo SQL, schema, or migration safety issues detected.\n");
        return out;
    }

    out.push_str("\nFindings:\n");
    for issue in &rep.issues {
        let tag = match issue.severity {
            Severity::Critical => "[CRIT]",
            Severity::Warning => "[WARN]",
            Severity::Info => "[INFO]",
        };
        out.push_str(&format!(
            "  {tag} {}:{} ({}) — {}\n",
            issue.file, issue.line, issue.rule, issue.title
        ));
        out.push_str(&format!("         {}\n", issue.detail));
        if let Some(sug) = &issue.suggestion {
            out.push_str(&format!("         Fix: {sug}\n"));
        }
    }

    if !rep.suggested_indexes.is_empty() {
        out.push_str("\nCopyable Safe Index DDL:\n");
        for ddl in &rep.suggested_indexes {
            out.push_str(&format!("  {ddl}\n"));
        }
    }
    out
}

pub fn render_scan_markdown(rep: &ScanReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "### planpeek SQL & Migration Audit (`{}`)\n\n",
        rep.root_path
    ));
    out.push_str(&format!(
        "- **Files Scanned:** `{}` (`{}` statements/models)\n- **Issues:** `{}` (`{}` critical, `{}` warning)\n\n",
        rep.files_scanned,
        rep.statements_scanned,
        rep.issues.len(),
        rep.critical_count,
        rep.warning_count
    ));

    if rep.issues.is_empty() {
        out.push_str("All scanned SQL, schema, and migration files passed without issues.\n");
        return out;
    }

    out.push_str("| Severity | Location | Rule | Finding | Fix |\n|---|---|---|---|---|\n");
    for issue in &rep.issues {
        let fix = issue
            .suggestion
            .as_deref()
            .unwrap_or("—")
            .replace('|', "\\|");
        let title = issue.title.replace('|', "\\|");
        out.push_str(&format!(
            "| `{}` | `{}:{}` | `{}` | {} | `{}` |\n",
            issue.severity.as_str().to_ascii_uppercase(),
            issue.file,
            issue.line,
            issue.rule,
            title,
            fix
        ));
    }

    if !rep.suggested_indexes.is_empty() {
        out.push_str("\n**Suggested Safe Index DDL:**\n```sql\n");
        for ddl in &rep.suggested_indexes {
            out.push_str(&format!("{ddl}\n"));
        }
        out.push_str("```\n");
    }
    out
}
