use crate::model::{AnalysisReport, DiffReport, PlanNode};

struct FlameRect {
    depth: usize,
    x: f64,
    w: f64,
    label: String,
    node_type: String,
    self_ms: f64,
    inclusive_ms: f64,
    pct: f64,
    est_rows: f64,
    actual_rows: Option<f64>,
    loops: f64,
    misestimate: Option<f64>,
    shared_hit: u64,
    shared_read: u64,
}

pub fn render_flamegraph_svg(report: &AnalysisReport, width: u32) -> String {
    let svg_w = width.max(640) as f64;
    let pad = 16.0;
    let inner_w = svg_w - pad * 2.0;
    let row_h = 28.0;
    let row_gap = 3.0;
    let header_h = 52.0;
    let footer_h = 28.0;

    let total_weight = report.root.inclusive_ms.max(0.001);
    let mut rects = Vec::new();
    collect_rects(
        &report.root,
        0,
        pad,
        inner_w,
        total_weight,
        None,
        &mut rects,
    );

    let max_depth = rects.iter().map(|r| r.depth).max().unwrap_or(0);
    let body_h = (max_depth as f64 + 1.0) * (row_h + row_gap);
    let svg_h = header_h + body_h + footer_h + pad;

    let unit = if report.has_actual { "ms" } else { "cost" };
    let title_metric = format!("{:.2} {}", report.total_ms, unit);

    let mut out = String::new();
    out.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {svg_w:.0} {svg_h:.0}" width="100%" role="img" aria-label="planpeek SQL EXPLAIN Flamegraph">"##
    ));
    out.push('\n');
    out.push_str(
        r##"<style>
  .bg { fill: #0d1117; }
  .title { fill: #e6edf3; font: 600 15px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .subtitle { fill: #8b949e; font: 12px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .frame-text { fill: #0d1117; font: 600 11px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; pointer-events: none; }
  .frame-rect { stroke: #0d1117; stroke-width: 1; rx: 3; ry: 3; transition: opacity 0.12s; }
  .frame-rect:hover { opacity: 0.85; stroke: #ffffff; stroke-width: 1.5; }
</style>
"##,
    );
    out.push_str(&format!(
        r##"<rect class="bg" x="0" y="0" width="{svg_w:.0}" height="{svg_h:.0}" rx="8" />"##
    ));
    out.push('\n');
    out.push_str(&format!(
        r##"<text class="title" x="{pad}" y="26">planpeek Flamegraph — {} ({})</text>"##,
        escape_xml(report.engine.display_name()),
        escape_xml(&title_metric)
    ));
    out.push('\n');
    out.push_str(&format!(
        r##"<text class="subtitle" x="{pad}" y="44">{} nodes · max row skew {:.1}x · buffers hit={} read={}</text>"##,
        report.node_count,
        report.max_misestimate_ratio,
        report.total_shared_hit,
        report.total_shared_read
    ));
    out.push('\n');

    // Render top-down (root at top, children stacked below for clear SQL operator hierarchy)
    for r in &rects {
        let y = header_h + (r.depth as f64) * (row_h + row_gap);
        let fill = frame_color(r);
        let w = r.w.max(2.0);
        let actual_str = match r.actual_rows {
            Some(ar) => format!("{ar:.0}"),
            None => "n/a".to_string(),
        };
        let skew_str = match r.misestimate {
            Some(m) if m >= 10.0 => format!(" | ROW SKEW: {m:.0}x"),
            _ => String::new(),
        };
        let tooltip = format!(
            "{} | self: {:.2} {} ({:.1}%) | total: {:.2} {} | est rows: {:.0} | actual rows: {} | loops: {:.0} | hit={} read={}{}",
            r.label,
            r.self_ms,
            unit,
            r.pct,
            r.inclusive_ms,
            unit,
            r.est_rows,
            actual_str,
            r.loops,
            r.shared_hit,
            r.shared_read,
            skew_str
        );

        out.push_str(&format!(
            r#"<g><title>{}</title><rect class="frame-rect" x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{}" />"#,
            escape_xml(&tooltip),
            r.x,
            y,
            w,
            row_h,
            fill
        ));

        if w >= 60.0 {
            let max_chars = ((w - 10.0) / 6.8).floor() as usize;
            let text = format!("{} ({:.1}%)", r.label, r.pct);
            let clipped = clip_text(&text, max_chars);
            out.push_str(&format!(
                r#"<text class="frame-text" x="{:.2}" y="{:.2}">{}</text>"#,
                r.x + 6.0,
                y + 18.0,
                escape_xml(&clipped)
            ));
        }
        out.push_str("</g>\n");
    }

    let footer_y = svg_h - 10.0;
    out.push_str(&format!(
        r##"<text class="subtitle" x="{pad}" y="{footer_y:.1}">Color key: Red = critical hotspot / >100x row skew · Amber = Seq Scan / warm node · Teal = healthy index/fast op</text>"##
    ));
    out.push_str("\n</svg>\n");
    out
}

pub fn render_diff_svg(diff: &DiffReport, width: u32) -> String {
    let svg_w = width.max(760) as f64;
    let pad = 20.0;
    let inner_w = svg_w - pad * 2.0;

    let visible_nodes: Vec<_> = diff.node_diffs.iter().take(8).collect();
    let header_h = 62.0;
    let kpi_h = 64.0;
    let total_bar_h = 64.0;
    let node_section_head_h = 26.0;
    let row_h = 34.0;
    let row_gap = 6.0;
    let nodes_h = (visible_nodes.len().max(1) as f64) * (row_h + row_gap);
    let footer_h = 28.0;
    let svg_h =
        header_h + kpi_h + total_bar_h + node_section_head_h + nodes_h + footer_h + pad + 8.0;

    let mut out = String::new();
    out.push_str(&format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {svg_w:.0} {svg_h:.0}" width="100%" role="img" aria-label="planpeek SQL EXPLAIN Plan Diff">"##
    ));
    out.push('\n');
    out.push_str(
        r##"<style>
  .diff-bg { fill: #0d1117; }
  .diff-card { fill: #161b22; stroke: #30363d; stroke-width: 1; }
  .diff-track { fill: #1f2630; }
  .diff-title { fill: #e6edf3; font: 600 15px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .diff-subtitle { fill: #8b949e; font: 12px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .diff-kpi-label { fill: #8b949e; font: 600 10px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; text-transform: uppercase; }
  .diff-kpi-val { fill: #e6edf3; font: 700 15px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .diff-node-label { fill: #e6edf3; font: 600 11.5px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .diff-node-meta { fill: #8b949e; font: 11px ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace; }
  .diff-good { fill: #4ecdc4; }
  .diff-bad { fill: #ff6b6b; }
  .diff-warn { fill: #f7b267; }
  .diff-muted { fill: #6e7681; }
</style>
"##,
    );

    out.push_str(&format!(
        r##"<rect class="diff-bg" fill="#0d1117" x="0" y="0" width="{svg_w:.0}" height="{svg_h:.0}" rx="8" />"##
    ));
    out.push('\n');

    out.push_str(&format!(
        r##"<text class="diff-title" fill="#e6edf3" x="{pad}" y="28">planpeek Plan Diff — {}</text>"##,
        escape_xml(&diff.summary)
    ));
    out.push('\n');
    out.push_str(&format!(
        r##"<text class="diff-subtitle" fill="#8b949e" x="{pad}" y="47">Cost: {:.1} -&gt; {:.1} · Shared Read: {} -&gt; {} · Max Row Skew: {:.1}x -&gt; {:.1}x</text>"##,
        diff.before_cost,
        diff.after_cost,
        diff.before_shared_read,
        diff.after_shared_read,
        diff.before_max_misestimate,
        diff.after_max_misestimate
    ));
    out.push('\n');

    // 4 KPI Cards
    let card_gap = 10.0;
    let card_w = (inner_w - card_gap * 3.0) / 4.0;
    let kpi_y = header_h;
    let delta_color = if diff.regression_detected {
        "#ff6b6b"
    } else if diff.delta_ms < -0.01 {
        "#4ecdc4"
    } else {
        "#e6edf3"
    };
    let delta_str = if diff.delta_ms < -0.01 && diff.before_ms > 0.001 {
        let speedup = diff.before_ms / diff.after_ms.max(0.001);
        format!("{:.1}% ({:.1}x)", diff.delta_pct, speedup)
    } else {
        format!("{:+.1}%", diff.delta_pct)
    };
    let read_delta = diff.after_shared_read as i64 - diff.before_shared_read as i64;
    let read_color = if read_delta < 0 {
        "#4ecdc4"
    } else if read_delta > 0 {
        "#ff6b6b"
    } else {
        "#e6edf3"
    };

    let kpis = [
        ("BEFORE", format!("{:.2} ms", diff.before_ms), "#f7b267"),
        ("AFTER", format!("{:.2} ms", diff.after_ms), "#4ecdc4"),
        ("DELTA / SPEEDUP", delta_str, delta_color),
        ("SHARED READ DELTA", format!("{:+}", read_delta), read_color),
    ];

    for (idx, (label, val, color)) in kpis.iter().enumerate() {
        let cx = pad + (idx as f64) * (card_w + card_gap);
        out.push_str(&format!(
            r##"<rect class="diff-card" fill="#161b22" stroke="#30363d" x="{cx:.1}" y="{kpi_y:.1}" width="{card_w:.1}" height="54" rx="6" />"##
        ));
        out.push_str(&format!(
            r##"<text class="diff-kpi-label" fill="#8b949e" x="{:.1}" y="{:.1}">{}</text>"##,
            cx + 12.0,
            kpi_y + 20.0,
            escape_xml(label)
        ));
        out.push_str(&format!(
            r##"<text class="diff-kpi-val" fill="{color}" x="{:.1}" y="{:.1}">{}</text>"##,
            cx + 12.0,
            kpi_y + 42.0,
            escape_xml(val)
        ));
        out.push('\n');
    }

    // Overall Before vs After Comparison Bars
    let tot_y = kpi_y + kpi_h + 4.0;
    let label_col_w = 150.0;
    let bar_max_w = inner_w - label_col_w - 110.0;
    let tot_max = diff.before_ms.max(diff.after_ms).max(0.001);
    let bw = ((diff.before_ms / tot_max) * bar_max_w).max(4.0);
    let aw = ((diff.after_ms / tot_max) * bar_max_w).max(4.0);
    let after_fill = if diff.regression_detected {
        "#ff6b6b"
    } else {
        "#4ecdc4"
    };

    out.push_str(&format!(
        r##"<text class="diff-node-label" fill="#e6edf3" x="{pad:.1}" y="{:.1}">Total Before</text>"##,
        tot_y + 13.0
    ));
    out.push_str(&format!(
        r##"<rect class="diff-track" fill="#1f2630" x="{:.1}" y="{tot_y:.1}" width="{bar_max_w:.1}" height="16" rx="3" />"##,
        pad + label_col_w
    ));
    out.push_str(&format!(
        r##"<rect fill="#f7b267" x="{:.1}" y="{tot_y:.1}" width="{bw:.1}" height="16" rx="3" />"##,
        pad + label_col_w
    ));
    out.push_str(&format!(
        r##"<text class="diff-node-meta" fill="#8b949e" x="{:.1}" y="{:.1}">{:.2} ms</text>"##,
        pad + label_col_w + bar_max_w + 10.0,
        tot_y + 12.0,
        diff.before_ms
    ));
    out.push('\n');

    let tot_y2 = tot_y + 24.0;
    out.push_str(&format!(
        r##"<text class="diff-node-label" fill="#e6edf3" x="{pad:.1}" y="{:.1}">Total After</text>"##,
        tot_y2 + 13.0
    ));
    out.push_str(&format!(
        r##"<rect class="diff-track" fill="#1f2630" x="{:.1}" y="{tot_y2:.1}" width="{bar_max_w:.1}" height="16" rx="3" />"##,
        pad + label_col_w
    ));
    out.push_str(&format!(
        r##"<rect fill="{after_fill}" x="{:.1}" y="{tot_y2:.1}" width="{aw:.1}" height="16" rx="3" />"##,
        pad + label_col_w
    ));
    out.push_str(&format!(
        r##"<text class="diff-node-meta" fill="{after_fill}" x="{:.1}" y="{:.1}">{:.2} ms ({:+.1}%)</text>"##,
        pad + label_col_w + bar_max_w + 10.0,
        tot_y2 + 12.0,
        diff.after_ms,
        diff.delta_pct
    ));
    out.push('\n');

    // Operator Node Delta Rows
    let sec_y = tot_y + total_bar_h;
    out.push_str(&format!(
        r##"<text class="diff-kpi-label" fill="#8b949e" x="{pad:.1}" y="{:.1}">TOP CHANGED PLAN OPERATORS (BEFORE VS AFTER SELF TIME)</text>"##,
        sec_y + 14.0
    ));
    out.push('\n');

    let node_max = visible_nodes
        .iter()
        .map(|n| n.before_ms.unwrap_or(0.0).max(n.after_ms.unwrap_or(0.0)))
        .fold(0.001_f64, f64::max);
    let node_label_w = 270.0;
    let node_val_w = 195.0;
    let node_bar_w = (inner_w - node_label_w - node_val_w).max(120.0);

    for (idx, n) in visible_nodes.iter().enumerate() {
        let ry = sec_y + node_section_head_h + (idx as f64) * (row_h + row_gap);
        let status_color = match n.status.as_str() {
            "improved" | "removed" => "#4ecdc4",
            "regressed" => "#ff6b6b",
            "added" => {
                if diff.regression_detected {
                    "#ff6b6b"
                } else {
                    "#7dd3fc"
                }
            }
            _ => "#8b949e",
        };
        let b_ms = n.before_ms.unwrap_or(0.0);
        let a_ms = n.after_ms.unwrap_or(0.0);
        let b_bar = if n.before_ms.is_some() {
            ((b_ms / node_max) * node_bar_w).max(3.0)
        } else {
            0.0
        };
        let a_bar = if n.after_ms.is_some() {
            ((a_ms / node_max) * node_bar_w).max(3.0)
        } else {
            0.0
        };
        let label_text = clip_text(
            &format!("[{}] {}", n.status.to_ascii_uppercase(), n.label),
            35,
        );
        let b_txt = n
            .before_ms
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "-".to_string());
        let a_txt = n
            .after_ms
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "-".to_string());
        let val_txt = format!("{b_txt} -> {a_txt} ms ({:+.2})", n.delta_ms);

        out.push_str(&format!(
            r##"<g><title>{}: before {} ms, after {} ms, delta {:+.2} ms</title>"##,
            escape_xml(&n.label),
            escape_xml(&b_txt),
            escape_xml(&a_txt),
            n.delta_ms
        ));
        out.push_str(&format!(
            r##"<rect class="diff-card" fill="#161b22" stroke="#30363d" x="{pad:.1}" y="{ry:.1}" width="{inner_w:.1}" height="{row_h:.1}" rx="4" />"##
        ));
        out.push_str(&format!(
            r##"<text class="diff-node-label" fill="{status_color}" x="{:.1}" y="{:.1}">{}</text>"##,
            pad + 10.0,
            ry + 21.0,
            escape_xml(&label_text)
        ));

        let bx = pad + node_label_w;
        out.push_str(&format!(
            r##"<rect class="diff-track" fill="#1f2630" x="{bx:.1}" y="{:.1}" width="{node_bar_w:.1}" height="9" rx="2" />"##,
            ry + 6.0
        ));
        if b_bar > 0.0 {
            out.push_str(&format!(
                r##"<rect fill="#f7b267" x="{bx:.1}" y="{:.1}" width="{b_bar:.1}" height="9" rx="2" />"##,
                ry + 6.0
            ));
        }
        out.push_str(&format!(
            r##"<rect class="diff-track" fill="#1f2630" x="{bx:.1}" y="{:.1}" width="{node_bar_w:.1}" height="9" rx="2" />"##,
            ry + 19.0
        ));
        if a_bar > 0.0 {
            out.push_str(&format!(
                r##"<rect fill="{status_color}" x="{bx:.1}" y="{:.1}" width="{a_bar:.1}" height="9" rx="2" />"##,
                ry + 19.0
            ));
        }

        out.push_str(&format!(
            r##"<text class="diff-node-meta" fill="{status_color}" x="{:.1}" y="{:.1}">{}</text></g>"##,
            bx + node_bar_w + 12.0,
            ry + 21.0,
            escape_xml(&val_txt)
        ));
        out.push('\n');
    }

    let footer_y = svg_h - 10.0;
    out.push_str(&format!(
        r##"<text class="diff-subtitle" fill="#8b949e" x="{pad:.1}" y="{footer_y:.1}">Color key: Amber = Before baseline · Teal = Improved / removed bottleneck · Red = Regressed / added cost</text>"##
    ));
    out.push_str("\n</svg>\n");
    out
}

fn collect_rects(
    node: &PlanNode,
    depth: usize,
    x: f64,
    w: f64,
    total_weight: f64,
    limit_cap: Option<f64>,
    out: &mut Vec<FlameRect>,
) {
    let pct = if total_weight > 0.0 {
        (node.inclusive_ms / total_weight) * 100.0
    } else {
        0.0
    };
    out.push(FlameRect {
        depth,
        x,
        w,
        label: node.label(),
        node_type: node.node_type.clone(),
        self_ms: node.self_ms,
        inclusive_ms: node.inclusive_ms,
        pct,
        est_rows: node.plan_rows,
        actual_rows: node.actual_rows,
        loops: node.actual_loops,
        misestimate: node.effective_misestimate_ratio(limit_cap).map(|(r, _)| r),
        shared_hit: node.shared_hit,
        shared_read: node.shared_read,
    });

    if node.children.is_empty() {
        return;
    }

    let child_cap = node.child_limit_cap(limit_cap);
    let child_sum: f64 = node
        .children
        .iter()
        .map(|c| c.inclusive_ms.max(0.0001))
        .sum();
    let denom = child_sum.max(node.inclusive_ms).max(0.0001);
    let mut cursor_x = x;
    for child in &node.children {
        let cw = (child.inclusive_ms.max(0.0001) / denom) * w;
        collect_rects(child, depth + 1, cursor_x, cw, total_weight, child_cap, out);
        cursor_x += cw;
    }
}

fn frame_color(r: &FlameRect) -> &'static str {
    let skew = r.misestimate.unwrap_or(1.0);
    let is_seq = r.node_type.contains("Seq Scan") || r.node_type == "SCAN";
    if skew >= 100.0 || (r.pct >= 45.0 && is_seq) {
        "#ff6b6b"
    } else if skew >= 10.0 || is_seq || r.pct >= 35.0 {
        "#f7b267"
    } else if r.node_type.contains("Index") || r.node_type == "SEARCH" {
        "#4ecdc4"
    } else {
        "#7dd3fc"
    }
}

fn clip_text(s: &str, max_chars: usize) -> String {
    if max_chars <= 3 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars - 1).collect();
        format!("{head}…")
    }
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze_str, diff_strs};

    #[test]
    fn renders_valid_svg_flamegraph() {
        let plan = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"orders","Startup Cost":0,"Total Cost":500,"Plan Rows":10,"Actual Total Time":120.5,"Actual Rows":100000,"Actual Loops":1},"Execution Time":121.0}]"#;
        let report = analyze_str(plan, 10.0).unwrap();
        let svg = render_flamegraph_svg(&report, 1000);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("Seq Scan on orders"));
        assert!(svg.contains("</svg>"));
    }

    #[test]
    fn renders_valid_diff_svg() {
        let before = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"orders","Startup Cost":0,"Total Cost":500,"Plan Rows":10,"Actual Total Time":120.5,"Actual Rows":100000,"Actual Loops":1},"Execution Time":121.0}]"#;
        let after = r#"[{"Plan":{"Node Type":"Index Scan","Index Name":"idx_orders","Relation Name":"orders","Startup Cost":0.4,"Total Cost":12,"Plan Rows":100,"Actual Total Time":1.2,"Actual Rows":100,"Actual Loops":1},"Execution Time":1.3}]"#;
        let diff = diff_strs(before, after, 10.0, 10.0).unwrap();
        let svg = render_diff_svg(&diff, 1100);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("planpeek Plan Diff"));
        assert!(svg.contains("Seq Scan on orders"));
        assert!(svg.contains("Index Scan on orders"));
        assert!(svg.contains("</svg>"));
    }

    #[test]
    fn limit_capped_svgs_omit_false_row_skew() {
        let before = include_str!("../../../fixtures/pg_before.json");
        let after = include_str!("../../../fixtures/pg_after.json");

        let after_rep = analyze_str(after, 10.0).unwrap();
        let after_svg = render_flamegraph_svg(&after_rep, 1200);
        assert!(!after_svg.contains("ROW SKEW"));
        assert!(after_svg.contains("max row skew 1.0x"));

        let diff = diff_strs(before, after, 10.0, 10.0).unwrap();
        let diff_svg = render_diff_svg(&diff, 1200);
        assert!(diff_svg.contains("Max Row Skew: 142000.0x -&gt; 1.0x"));
    }
}
