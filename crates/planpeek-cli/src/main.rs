mod mcp;
mod render;

use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::Path;
use std::process::ExitCode;

use planpeek_core::share::{build_share_url, DEFAULT_PLAYGROUND_BASE};
use planpeek_core::{analyze_str, diff_strs, render_diff_svg, render_flamegraph_svg, scan_path};

use crate::render::{
    render_analysis_markdown, render_analysis_text, render_diff_markdown, render_diff_text,
    render_scan_markdown, render_scan_text,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn print_help() {
    print!(
        r#"planpeek {VERSION} — Zero-upload SQL EXPLAIN flamegraph, diff SVG, migration auditor & index advisor

USAGE:
  pbpaste | planpeek                         Auto-detect piped plan & analyze
  planpeek [analyze] <file|-> [OPTIONS]      Diagnose bottlenecks, row skew & index DDL
  planpeek scan [path] [OPTIONS]             Audit *.sql, *.prisma & migrations offline
  planpeek flame <file|-> [OPTIONS]          Render self-contained SVG flamegraph
  planpeek diff <before> <after> [OPTIONS]   Compare plans, write diff SVG & gate CI
  planpeek check <file|-> [OPTIONS]          Enforce latency/skew/scan gates in CI
  planpeek mcp                               Run offline MCP 2.x stdio server
  planpeek completion <bash|zsh|fish>        Print shell completions

OPTIONS:
  --format <text|json|markdown|svg>          Output format (default: text)
  --threshold-ratio <N>                      Row misestimate threshold (default: 10)
  --out <path>                               Write flamegraph or diff SVG to file
  --width <px>                               SVG width in pixels (default: 1200)
  --share-url                                Print zero-upload #plan= playground URL
  --fail-on-regression <pct>                 Exit 2 if diff latency increases > pct% (default: 10)
  --strict                                   scan: exit 2 if any issue is found
  --fail-on-warn                             scan: exit 2 if warnings or critical issues exist
  --max-issues <N>                           scan: exit 2 if total issues exceed N
  --max-ms <N>                               check: fail if total execution exceeds N ms
  --max-misestimate <N>                      check: fail if max row skew >= N
  --no-seq-scan-over <rows>                  check: fail if Seq Scan scans > rows
  -h, --help                                 Show help
  -V, --version                              Show version
"#
    );
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        if io::stdin().is_terminal() {
            print_help();
            return Ok(ExitCode::SUCCESS);
        }
        return cmd_analyze(&args);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_help();
            Ok(ExitCode::SUCCESS)
        }
        "-V" | "--version" | "version" => {
            println!("planpeek {VERSION}");
            Ok(ExitCode::SUCCESS)
        }
        "analyze" => cmd_analyze(&args[1..]),
        "scan" => cmd_scan(&args[1..]),
        "flame" | "flamegraph" => cmd_flame(&args[1..]),
        "diff" => cmd_diff(&args[1..]),
        "check" => cmd_check(&args[1..]),
        "mcp" => {
            mcp::run_mcp_stdio()?;
            Ok(ExitCode::SUCCESS)
        }
        "completion" => cmd_completion(&args[1..]),
        _ => cmd_analyze(&args),
    }
}

fn read_input(target: Option<&str>) -> Result<String, String> {
    match target {
        None | Some("-") => {
            let mut buf = String::new();
            io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| format!("failed to read stdin: {e}"))?;
            Ok(buf)
        }
        Some(path) => fs::read_to_string(path).map_err(|e| format!("failed to read '{path}': {e}")),
    }
}

fn cmd_analyze(args: &[String]) -> Result<ExitCode, String> {
    let mut input_path: Option<String> = None;
    let mut format = "text".to_string();
    let mut threshold = 10.0f64;
    let mut share_url = false;
    let mut width = 1200u32;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" | "-f" => {
                i += 1;
                format = args
                    .get(i)
                    .ok_or("--format requires a value")?
                    .to_ascii_lowercase();
            }
            "--threshold-ratio" => {
                i += 1;
                threshold = args
                    .get(i)
                    .ok_or("--threshold-ratio requires a number")?
                    .parse()
                    .map_err(|_| "invalid --threshold-ratio")?;
            }
            "--width" => {
                i += 1;
                width = args
                    .get(i)
                    .ok_or("--width requires a number")?
                    .parse()
                    .map_err(|_| "invalid --width")?;
            }
            "--share-url" => share_url = true,
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown flag '{flag}'"));
            }
            pos => {
                if input_path.is_none() {
                    input_path = Some(pos.to_string());
                } else {
                    return Err(format!("unexpected argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let raw = read_input(input_path.as_deref())?;
    let report = analyze_str(&raw, threshold)?;
    let url = if share_url {
        Some(build_share_url(DEFAULT_PLAYGROUND_BASE, &raw))
    } else {
        None
    };

    match format.as_str() {
        "text" => print!("{}", render_analysis_text(&report, url.as_deref())),
        "json" => println!(
            "{}",
            attach_share_url_json(report.to_json(), url.as_deref())
        ),
        "markdown" | "md" => print!("{}", render_analysis_markdown(&report, url.as_deref())),
        "svg" => print!("{}", render_flamegraph_svg(&report, width)),
        other => return Err(format!("unsupported format '{other}'")),
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_scan(args: &[String]) -> Result<ExitCode, String> {
    let mut target_path: Option<String> = None;
    let mut format = "text".to_string();
    let mut strict = false;
    let mut fail_on_warn = false;
    let mut max_issues: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" | "-f" => {
                i += 1;
                format = args
                    .get(i)
                    .ok_or("--format requires a value")?
                    .to_ascii_lowercase();
            }
            "--strict" => strict = true,
            "--fail-on-warn" => fail_on_warn = true,
            "--max-issues" => {
                i += 1;
                max_issues = Some(
                    args.get(i)
                        .ok_or("--max-issues requires an integer")?
                        .parse()
                        .map_err(|_| "invalid --max-issues")?,
                );
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown flag '{flag}'"));
            }
            pos => {
                if target_path.is_none() {
                    target_path = Some(pos.to_string());
                } else {
                    return Err(format!("unexpected argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let path_str = target_path.unwrap_or_else(|| ".".to_string());
    let report = scan_path(Path::new(&path_str))?;

    match format.as_str() {
        "text" => print!("{}", render_scan_text(&report)),
        "json" => println!("{}", report.to_json()),
        "markdown" | "md" => print!("{}", render_scan_markdown(&report)),
        other => return Err(format!("unsupported format '{other}'")),
    }

    let mut failed = false;
    if strict && !report.issues.is_empty() {
        eprintln!(
            "SCAN FAILED (--strict): {} issue(s) detected",
            report.issues.len()
        );
        failed = true;
    }
    if fail_on_warn && (report.critical_count + report.warning_count) > 0 {
        eprintln!(
            "SCAN FAILED (--fail-on-warn): {} critical, {} warning issue(s) detected",
            report.critical_count, report.warning_count
        );
        failed = true;
    }
    if let Some(limit) = max_issues {
        if report.issues.len() > limit {
            eprintln!(
                "SCAN FAILED (--max-issues {limit}): found {} issue(s)",
                report.issues.len()
            );
            failed = true;
        }
    }

    if failed {
        Ok(ExitCode::from(2))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn attach_share_url_json(json: String, url: Option<&str>) -> String {
    match url {
        Some(u) if json.ends_with('}') => format!(
            "{},\"share_url\":{}}}",
            &json[..json.len() - 1],
            planpeek_core::json::escape_json_str(u)
        ),
        _ => json,
    }
}

fn cmd_flame(args: &[String]) -> Result<ExitCode, String> {
    let mut input_path: Option<String> = None;
    let mut out_path: Option<String> = None;
    let mut width = 1200u32;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" | "-o" => {
                i += 1;
                out_path = Some(args.get(i).ok_or("--out requires a path")?.clone());
            }
            "--width" => {
                i += 1;
                width = args
                    .get(i)
                    .ok_or("--width requires a number")?
                    .parse()
                    .map_err(|_| "invalid --width")?;
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown flag '{flag}'"));
            }
            pos => {
                if input_path.is_none() {
                    input_path = Some(pos.to_string());
                } else {
                    return Err(format!("unexpected argument '{pos}'"));
                }
            }
        }
        i += 1;
    }

    let raw = read_input(input_path.as_deref())?;
    let report = analyze_str(&raw, 10.0)?;
    let svg = render_flamegraph_svg(&report, width);

    if let Some(path) = out_path {
        fs::write(&path, svg.as_bytes()).map_err(|e| format!("failed to write '{path}': {e}"))?;
        eprintln!("Wrote flamegraph SVG to {path}");
    } else {
        print!("{svg}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_diff(args: &[String]) -> Result<ExitCode, String> {
    let mut files: Vec<String> = Vec::new();
    let mut format = "text".to_string();
    let mut fail_pct: Option<f64> = None;
    let mut out_path: Option<String> = None;
    let mut width = 1200u32;
    let mut share_url = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" | "-f" => {
                i += 1;
                format = args
                    .get(i)
                    .ok_or("--format requires a value")?
                    .to_ascii_lowercase();
            }
            "--out" | "-o" => {
                i += 1;
                out_path = Some(args.get(i).ok_or("--out requires a path")?.clone());
            }
            "--width" => {
                i += 1;
                width = args
                    .get(i)
                    .ok_or("--width requires a number")?
                    .parse()
                    .map_err(|_| "invalid --width")?;
            }
            "--fail-on-regression" => {
                i += 1;
                let pct: f64 = args
                    .get(i)
                    .ok_or("--fail-on-regression requires a percentage")?
                    .parse()
                    .map_err(|_| "invalid --fail-on-regression")?;
                fail_pct = Some(pct);
            }
            "--share-url" => share_url = true,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown flag '{flag}'"));
            }
            pos => files.push(pos.to_string()),
        }
        i += 1;
    }

    if files.len() != 2 {
        return Err(
            "diff requires exactly two plan files: `planpeek diff <before> <after>`".to_string(),
        );
    }

    let before_raw =
        fs::read_to_string(&files[0]).map_err(|e| format!("failed to read '{}': {e}", files[0]))?;
    let after_raw =
        fs::read_to_string(&files[1]).map_err(|e| format!("failed to read '{}': {e}", files[1]))?;

    let threshold_pct = fail_pct.unwrap_or(10.0);
    let diff = diff_strs(&before_raw, &after_raw, 10.0, threshold_pct)?;
    let url = if share_url {
        Some(build_share_url(DEFAULT_PLAYGROUND_BASE, &after_raw))
    } else {
        None
    };

    if let Some(path) = &out_path {
        let svg = render_diff_svg(&diff, width);
        fs::write(path, svg.as_bytes()).map_err(|e| format!("failed to write '{path}': {e}"))?;
        eprintln!("Wrote diff SVG to {path}");
    }

    match format.as_str() {
        "text" => print!("{}", render_diff_text(&diff, url.as_deref())),
        "json" => println!("{}", attach_share_url_json(diff.to_json(), url.as_deref())),
        "markdown" | "md" => print!("{}", render_diff_markdown(&diff, url.as_deref())),
        "svg" => {
            if out_path.is_none() {
                print!("{}", render_diff_svg(&diff, width));
            }
        }
        other => return Err(format!("unsupported format '{other}'")),
    }

    if fail_pct.is_some() && diff.regression_detected {
        Ok(ExitCode::from(2))
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

fn cmd_check(args: &[String]) -> Result<ExitCode, String> {
    let mut input_path: Option<String> = None;
    let mut max_ms: Option<f64> = None;
    let mut max_misestimate: Option<f64> = None;
    let mut no_seq_scan_over: Option<f64> = None;
    let mut format = "text".to_string();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--max-ms" => {
                i += 1;
                max_ms = Some(
                    args.get(i)
                        .ok_or("--max-ms requires a number")?
                        .parse()
                        .map_err(|_| "invalid --max-ms")?,
                );
            }
            "--max-misestimate" => {
                i += 1;
                max_misestimate = Some(
                    args.get(i)
                        .ok_or("--max-misestimate requires a number")?
                        .parse()
                        .map_err(|_| "invalid --max-misestimate")?,
                );
            }
            "--no-seq-scan-over" => {
                i += 1;
                no_seq_scan_over = Some(
                    args.get(i)
                        .ok_or("--no-seq-scan-over requires a row count")?
                        .parse()
                        .map_err(|_| "invalid --no-seq-scan-over")?,
                );
            }
            "--format" | "-f" => {
                i += 1;
                format = args
                    .get(i)
                    .ok_or("--format requires a value")?
                    .to_ascii_lowercase();
            }
            flag if flag.starts_with('-') && flag != "-" => {
                return Err(format!("unknown flag '{flag}'"));
            }
            pos => input_path = Some(pos.to_string()),
        }
        i += 1;
    }

    let raw = read_input(input_path.as_deref())?;
    let report = analyze_str(&raw, 10.0)?;
    let mut failures: Vec<String> = Vec::new();

    if let Some(limit) = max_ms {
        if report.has_actual && report.total_ms > limit {
            failures.push(format!(
                "execution time {:.2} ms exceeds --max-ms {:.2} ms",
                report.total_ms, limit
            ));
        }
    }
    if let Some(limit) = max_misestimate {
        if report.max_misestimate_ratio >= limit {
            failures.push(format!(
                "max row skew {:.1}x exceeds --max-misestimate {:.1}x",
                report.max_misestimate_ratio, limit
            ));
        }
    }
    if let Some(row_limit) = no_seq_scan_over {
        for h in &report.hotspots {
            if h.node_type.contains("Seq Scan") || h.node_type == "SCAN" {
                let rows = h.actual_rows.unwrap_or(h.plan_rows);
                if rows > row_limit {
                    failures.push(format!(
                        "{} scanned {:.0} rows (limit {:.0})",
                        h.label, rows, row_limit
                    ));
                }
            }
        }
    }

    match format.as_str() {
        "json" => println!("{}", report.to_json()),
        "markdown" | "md" => print!("{}", render_analysis_markdown(&report, None)),
        _ => print!("{}", render_analysis_text(&report, None)),
    }

    if failures.is_empty() {
        Ok(ExitCode::SUCCESS)
    } else {
        for f in &failures {
            eprintln!("CHECK FAILED: {f}");
        }
        Ok(ExitCode::from(2))
    }
}

fn cmd_completion(args: &[String]) -> Result<ExitCode, String> {
    let shell = args
        .first()
        .map(|s| s.as_str())
        .ok_or("usage: planpeek completion <bash|zsh|fish>")?;
    match shell {
        "bash" => print!(
            r#"_planpeek() {{
  local cur="${{COMP_WORDS[COMP_CWORD]}}"
  if [[ $COMP_CWORD -eq 1 ]]; then
    COMPREPLY=( $(compgen -W "analyze scan flame diff check mcp completion help version" -- "$cur") )
  else
    COMPREPLY=( $(compgen -W "--format --threshold-ratio --out --width --share-url --fail-on-regression --strict --fail-on-warn --max-issues --max-ms --max-misestimate --no-seq-scan-over --help --version" -- "$cur") )
  fi
}}
complete -F _planpeek planpeek
"#
        ),
        "zsh" => print!(
            r#"#compdef planpeek
_arguments '1:command:(analyze scan flame diff check mcp completion help version)' '*:option:(--format --threshold-ratio --out --width --share-url --fail-on-regression --strict --fail-on-warn --max-issues --max-ms --max-misestimate --no-seq-scan-over --help --version)'
"#
        ),
        "fish" => print!(
            r#"complete -c planpeek -n '__fish_use_subcommand' -a 'analyze scan flame diff check mcp completion help version'
complete -c planpeek -l format -s f -r
complete -c planpeek -l out -s o -r
complete -c planpeek -l share-url
complete -c planpeek -l fail-on-regression -r
complete -c planpeek -l strict
complete -c planpeek -l fail-on-warn
complete -c planpeek -l max-issues -r
"#
        ),
        other => {
            return Err(format!(
                "unsupported shell '{other}' (expected bash, zsh, or fish)"
            ))
        }
    }
    Ok(ExitCode::SUCCESS)
}
