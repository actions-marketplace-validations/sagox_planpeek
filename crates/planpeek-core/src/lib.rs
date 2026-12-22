pub mod advisor;
pub mod analyzer;
pub mod diff;
pub mod flame;
pub mod json;
pub mod model;
pub mod parser;
pub mod scanner;
pub mod share;

pub use analyzer::analyze_parsed;
pub use diff::diff_reports;
pub use flame::{render_diff_svg, render_flamegraph_svg};
pub use model::{AnalysisReport, DiffReport};
pub use parser::parse_plan;
pub use scanner::{scan_path, scan_sql_str, ScanIssue, ScanReport};

pub fn analyze_str(input: &str, misestimate_threshold: f64) -> Result<AnalysisReport, String> {
    let parsed = parse_plan(input)?;
    Ok(analyze_parsed(parsed, misestimate_threshold))
}

pub fn diff_strs(
    before: &str,
    after: &str,
    misestimate_threshold: f64,
    regression_pct_threshold: f64,
) -> Result<DiffReport, String> {
    let before_rep = analyze_str(before, misestimate_threshold)?;
    let after_rep = analyze_str(after, misestimate_threshold)?;
    Ok(diff_reports(
        &before_rep,
        &after_rep,
        regression_pct_threshold,
    ))
}
