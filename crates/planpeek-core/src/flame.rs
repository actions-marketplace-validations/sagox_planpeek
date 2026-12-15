use crate::model::{AnalysisReport, PlanNode};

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
    collect_rects(&report.root, 0, pad, inner_w, total_weight, &mut rects);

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

fn collect_rects(
    node: &PlanNode,
    depth: usize,
    x: f64,
    w: f64,
    total_weight: f64,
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
        misestimate: node.misestimate_ratio().map(|(r, _)| r),
        shared_hit: node.shared_hit,
        shared_read: node.shared_read,
    });

    if node.children.is_empty() {
        return;
    }

    let child_sum: f64 = node
        .children
        .iter()
        .map(|c| c.inclusive_ms.max(0.0001))
        .sum();
    let denom = child_sum.max(node.inclusive_ms).max(0.0001);
    let mut cursor_x = x;
    for child in &node.children {
        let cw = (child.inclusive_ms.max(0.0001) / denom) * w;
        collect_rects(child, depth + 1, cursor_x, cw, total_weight, out);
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
    use crate::analyze_str;

    #[test]
    fn renders_valid_svg_flamegraph() {
        let plan = r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"orders","Startup Cost":0,"Total Cost":500,"Plan Rows":10,"Actual Total Time":120.5,"Actual Rows":100000,"Actual Loops":1},"Execution Time":121.0}]"#;
        let report = analyze_str(plan, 10.0).unwrap();
        let svg = render_flamegraph_svg(&report, 1000);
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("Seq Scan on orders"));
        assert!(svg.contains("</svg>"));
    }
}
