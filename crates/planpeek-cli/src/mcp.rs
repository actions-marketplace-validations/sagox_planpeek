use std::io::{self, BufRead, Write};
use std::path::Path;

use planpeek_core::json::{escape_json_str, parse_json, JsonValue};
use planpeek_core::{
    analyze_str, diff_strs, render_diff_svg, render_flamegraph_svg, scan_path, scan_sql_str,
};

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Framing {
    Newline,
    ContentLength,
}

pub fn run_mcp_stdio() -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = io::BufWriter::new(stdout.lock());

    while let Some((msg, framing)) = read_message(&mut reader)? {
        if msg.trim().is_empty() {
            continue;
        }
        if let Some(resp) = handle_rpc_message(&msg) {
            write_message(&mut writer, &resp, framing)?;
        }
    }
    Ok(())
}

fn read_message<R: BufRead>(reader: &mut R) -> Result<Option<(String, Framing)>, String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            let len: usize = rest
                .trim()
                .parse()
                .map_err(|_| "invalid Content-Length header".to_string())?;
            // Consume remaining headers until empty line
            loop {
                let mut h = String::new();
                let hn = reader.read_line(&mut h).map_err(|e| e.to_string())?;
                if hn == 0 || h.trim().is_empty() {
                    break;
                }
            }
            let mut buf = vec![0u8; len];
            reader.read_exact(&mut buf).map_err(|e| e.to_string())?;
            let body = String::from_utf8(buf).map_err(|e| e.to_string())?;
            return Ok(Some((body, Framing::ContentLength)));
        }
        return Ok(Some((trimmed.to_string(), Framing::Newline)));
    }
}

fn write_message<W: Write>(writer: &mut W, body: &str, framing: Framing) -> Result<(), String> {
    match framing {
        Framing::ContentLength => {
            write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)
                .map_err(|e| e.to_string())?;
        }
        Framing::Newline => {
            writeln!(writer, "{body}").map_err(|e| e.to_string())?;
        }
    }
    writer.flush().map_err(|e| e.to_string())
}

fn negotiate_protocol_version(params: Option<&JsonValue>) -> &'static str {
    let requested = params.and_then(|p| p.get_str("protocolVersion"));
    if let Some(req) = requested {
        for &v in SUPPORTED_PROTOCOL_VERSIONS {
            if v == req {
                return v;
            }
        }
    }
    DEFAULT_PROTOCOL_VERSION
}

pub fn handle_rpc_message(raw: &str) -> Option<String> {
    let val = match parse_json(raw) {
        Ok(v) => v,
        Err(e) => {
            return Some(rpc_error("null", -32700, &format!("Parse error: {e}")));
        }
    };

    let id_str = match val.get("id") {
        Some(JsonValue::Number(n)) => format!("{}", *n as i64),
        Some(JsonValue::String(s)) => escape_json_str(s),
        _ => "null".to_string(),
    };
    let is_notification = val.get("id").is_none() || matches!(val.get("id"), Some(JsonValue::Null));

    let method = val.get_str("method").unwrap_or("");
    if is_notification && method.starts_with("notifications/") {
        return None;
    }

    match method {
        "initialize" => {
            let proto = negotiate_protocol_version(val.get("params"));
            Some(format!(
                concat!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{",
                    "\"protocolVersion\":{},",
                    "\"capabilities\":{{\"tools\":{{}}}},",
                    "\"serverInfo\":{{\"name\":\"planpeek\",\"version\":\"{}\"}}",
                    "}}}}"
                ),
                id_str,
                escape_json_str(proto),
                env!("CARGO_PKG_VERSION")
            ))
        }
        "ping" => Some(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{}}}}",
            id_str
        )),
        "tools/list" => Some(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"tools\":[{}]}}}}",
            id_str,
            tools_schema()
        )),
        "tools/call" => {
            let params = val.get("params");
            let tool_name = params.and_then(|p| p.get_str("name")).unwrap_or("");
            let args = params.and_then(|p| p.get("arguments"));
            Some(call_tool(&id_str, tool_name, args))
        }
        _ => {
            if is_notification {
                None
            } else {
                Some(rpc_error(&id_str, -32601, "Method not found"))
            }
        }
    }
}

fn tools_schema() -> &'static str {
    concat!(
        r#"{"name":"analyze_explain_plan","description":"Offline SQL EXPLAIN ANALYZE diagnostics (PostgreSQL JSON/text, SQLite EXPLAIN QUERY PLAN, DuckDB JSON). Computes node exclusive/inclusive timings, detects row misestimates, non-sargable filters, Nested Loop amplification, Sort/Hash spills, and generates CREATE INDEX CONCURRENTLY DDL.","inputSchema":{"type":"object","properties":{"plan":{"type":"string","description":"Raw EXPLAIN / EXPLAIN ANALYZE output"},"threshold_ratio":{"type":"number","description":"Row misestimate ratio threshold (default 10)"}},"required":["plan"]}},"#,
        r#"{"name":"diff_explain_plans","description":"Compare before and after SQL EXPLAIN plans to quantify latency, cost, buffer reads, and scan strategy regressions.","inputSchema":{"type":"object","properties":{"before":{"type":"string","description":"Baseline EXPLAIN output"},"after":{"type":"string","description":"Candidate EXPLAIN output"}},"required":["before","after"]}},"#,
        r#"{"name":"suggest_indexes","description":"Extract copyable CREATE INDEX CONCURRENTLY DDL candidates from sequential scan filters and sort keys.","inputSchema":{"type":"object","properties":{"plan":{"type":"string","description":"Raw EXPLAIN / EXPLAIN ANALYZE output"}},"required":["plan"]}},"#,
        r#"{"name":"generate_flamegraph_svg","description":"Render a self-contained SVG flamegraph for a SQL EXPLAIN plan.","inputSchema":{"type":"object","properties":{"plan":{"type":"string","description":"Raw EXPLAIN / EXPLAIN ANALYZE output"},"width":{"type":"integer","description":"SVG width in pixels (default 1100)"}},"required":["plan"]}},"#,
        r#"{"name":"generate_diff_svg","description":"Render a self-contained side-by-side visual Diff SVG comparing before and after SQL EXPLAIN plans.","inputSchema":{"type":"object","properties":{"before":{"type":"string","description":"Baseline EXPLAIN output"},"after":{"type":"string","description":"Candidate EXPLAIN output"},"width":{"type":"integer","description":"SVG width in pixels (default 1100)"}},"required":["before","after"]}},"#,
        r#"{"name":"scan_sql_migrations","description":"Zero-config offline auditor for *.sql, *.prisma, and migration files (or inline SQL). Detects non-sargable predicates, missing FK indexes, blocking DDL locks (CREATE INDEX without CONCURRENTLY, unsafe NOT NULL, ALTER TYPE), unbounded OFFSET, and SELECT *.","inputSchema":{"type":"object","properties":{"path":{"type":"string","description":"Directory or file path to scan (default '.')"},"sql":{"type":"string","description":"Optional inline SQL or Prisma schema content to audit without reading disk"},"strict":{"type":"boolean","description":"Fail with isError=true if any issue is found"},"max_issues":{"type":"integer","description":"Fail with isError=true if issue count exceeds this limit"}}}}"#
    )
}

fn call_tool(id_str: &str, name: &str, args: Option<&JsonValue>) -> String {
    match name {
        "analyze_explain_plan" => {
            let plan = args.and_then(|a| a.get_str("plan")).unwrap_or("");
            let threshold = args
                .and_then(|a| a.get_f64("threshold_ratio"))
                .unwrap_or(10.0);
            match analyze_str(plan, threshold) {
                Ok(rep) => tool_ok(id_str, &rep.to_json()),
                Err(e) => tool_err(id_str, &e),
            }
        }
        "diff_explain_plans" => {
            let before = args.and_then(|a| a.get_str("before")).unwrap_or("");
            let after = args.and_then(|a| a.get_str("after")).unwrap_or("");
            match diff_strs(before, after, 10.0, 10.0) {
                Ok(diff) => tool_ok(id_str, &diff.to_json()),
                Err(e) => tool_err(id_str, &e),
            }
        }
        "suggest_indexes" => {
            let plan = args.and_then(|a| a.get_str("plan")).unwrap_or("");
            match analyze_str(plan, 10.0) {
                Ok(rep) => {
                    let ddls: Vec<String> = rep
                        .index_suggestions
                        .iter()
                        .map(|s| format!("-- {}\n{}", s.rationale, s.ddl))
                        .collect();
                    let text = if ddls.is_empty() {
                        "No missing index candidates detected from plan filters/sorts.".to_string()
                    } else {
                        ddls.join("\n\n")
                    };
                    tool_ok(id_str, &text)
                }
                Err(e) => tool_err(id_str, &e),
            }
        }
        "generate_flamegraph_svg" => {
            let plan = args.and_then(|a| a.get_str("plan")).unwrap_or("");
            let width = args.and_then(|a| a.get_u64("width")).unwrap_or(1100) as u32;
            match analyze_str(plan, 10.0) {
                Ok(rep) => tool_ok(id_str, &render_flamegraph_svg(&rep, width)),
                Err(e) => tool_err(id_str, &e),
            }
        }
        "generate_diff_svg" => {
            let before = args.and_then(|a| a.get_str("before")).unwrap_or("");
            let after = args.and_then(|a| a.get_str("after")).unwrap_or("");
            let width = args.and_then(|a| a.get_u64("width")).unwrap_or(1100) as u32;
            match diff_strs(before, after, 10.0, 10.0) {
                Ok(diff) => tool_ok(id_str, &render_diff_svg(&diff, width)),
                Err(e) => tool_err(id_str, &e),
            }
        }
        "scan_sql_migrations" => {
            let strict = args
                .and_then(|a| a.get("strict"))
                .and_then(|v| match v {
                    JsonValue::Bool(b) => Some(*b),
                    _ => None,
                })
                .unwrap_or(false);
            let max_issues = args
                .and_then(|a| a.get_u64("max_issues"))
                .map(|n| n as usize);
            let rep_res = if let Some(inline_sql) = args.and_then(|a| a.get_str("sql")) {
                Ok(scan_sql_str("inline.sql", inline_sql))
            } else {
                let p = args.and_then(|a| a.get_str("path")).unwrap_or(".");
                scan_path(Path::new(p))
            };
            match rep_res {
                Ok(rep) => {
                    let over_limit = max_issues.is_some_and(|m| rep.issues.len() > m);
                    if (strict && !rep.issues.is_empty()) || over_limit {
                        tool_err(id_str, &rep.to_json())
                    } else {
                        tool_ok(id_str, &rep.to_json())
                    }
                }
                Err(e) => tool_err(id_str, &e),
            }
        }
        _ => rpc_error(id_str, -32602, &format!("Unknown tool: {name}")),
    }
}

fn tool_ok(id_str: &str, text: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":false}}}}",
        id_str,
        escape_json_str(text)
    )
}

fn tool_err(id_str: &str, err: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":true}}}}",
        id_str,
        escape_json_str(err)
    )
}

fn rpc_error(id_str: &str, code: i32, msg: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{},\"error\":{{\"code\":{},\"message\":{}}}}}",
        id_str,
        code,
        escape_json_str(msg)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_initialize_list_and_call_work() {
        for v in ["2025-11-25", "2025-03-26", "2024-11-05"] {
            let init = format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"{v}"}}}}"#
            );
            let resp = handle_rpc_message(&init).unwrap();
            assert!(resp.contains(&format!("\"protocolVersion\":\"{v}\"")));
            assert!(resp.contains("\"planpeek\""));
        }

        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let list_resp = handle_rpc_message(list).unwrap();
        assert!(list_resp.contains("analyze_explain_plan"));
        assert!(list_resp.contains("diff_explain_plans"));
        assert!(list_resp.contains("generate_diff_svg"));
        assert!(list_resp.contains("scan_sql_migrations"));

        let call = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"analyze_explain_plan","arguments":{"plan":"Seq Scan on orders (cost=0.00..500.00 rows=5 width=32) (actual time=0.10..95.00 rows=50000 loops=1)\n  Filter: (status = 'open'::text)"}}}"#;
        let call_resp = handle_rpc_message(call).unwrap();
        assert!(call_resp.contains("\"isError\":false"));
        assert!(call_resp.contains("CREATE INDEX CONCURRENTLY"));

        let scan_call = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"scan_sql_migrations","arguments":{"sql":"CREATE INDEX idx_u ON users(email);\nSELECT * FROM users WHERE LOWER(email) = 'a@b.com';"}}}"#;
        let scan_resp = handle_rpc_message(scan_call).unwrap();
        assert!(scan_resp.contains("\"isError\":false"));
        assert!(scan_resp.contains("blocking-create-index"));
        assert!(scan_resp.contains("non-sargable-predicate"));
    }
}
