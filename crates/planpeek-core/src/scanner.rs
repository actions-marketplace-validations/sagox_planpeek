use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::escape_json_str;
use crate::model::Severity;

#[derive(Debug, Clone, PartialEq)]
pub struct ScanIssue {
    pub file: String,
    pub line: usize,
    pub severity: Severity,
    pub rule: String,
    pub title: String,
    pub detail: String,
    pub suggestion: Option<String>,
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    pub root_path: String,
    pub files_scanned: usize,
    pub statements_scanned: usize,
    pub critical_count: usize,
    pub warning_count: usize,
    pub info_count: usize,
    pub issues: Vec<ScanIssue>,
    pub suggested_indexes: Vec<String>,
}

impl ScanReport {
    pub fn to_json(&self) -> String {
        let issues_json: Vec<String> = self
            .issues
            .iter()
            .map(|i| {
                format!(
                    "{{\"file\":{},\"line\":{},\"severity\":{},\"rule\":{},\"title\":{},\"detail\":{},\"suggestion\":{},\"snippet\":{}}}",
                    escape_json_str(&i.file),
                    i.line,
                    escape_json_str(i.severity.as_str()),
                    escape_json_str(&i.rule),
                    escape_json_str(&i.title),
                    escape_json_str(&i.detail),
                    opt_json_str(i.suggestion.as_deref()),
                    opt_json_str(i.snippet.as_deref()),
                )
            })
            .collect();
        let idx_json: Vec<String> = self
            .suggested_indexes
            .iter()
            .map(|s| escape_json_str(s))
            .collect();

        format!(
            concat!(
                "{{\"root_path\":{},\"files_scanned\":{},\"statements_scanned\":{},",
                "\"issue_count\":{},\"critical_count\":{},\"warning_count\":{},\"info_count\":{},",
                "\"issues\":[{}],\"suggested_indexes\":[{}]}}"
            ),
            escape_json_str(&self.root_path),
            self.files_scanned,
            self.statements_scanned,
            self.issues.len(),
            self.critical_count,
            self.warning_count,
            self.info_count,
            issues_json.join(","),
            idx_json.join(",")
        )
    }
}

fn opt_json_str(v: Option<&str>) -> String {
    match v {
        Some(s) => escape_json_str(s),
        None => "null".to_string(),
    }
}

#[derive(Debug, Clone)]
struct FkDef {
    file: String,
    line: usize,
    table: String,
    cols: Vec<String>,
    ref_table: String,
}

#[derive(Debug, Clone)]
struct SqlStmt {
    start_line: usize,
    text: String,
    raw_lines: Vec<(usize, String)>,
}

pub fn scan_path(path: &Path) -> Result<ScanReport, String> {
    if !path.exists() {
        return Err(format!("scan path '{}' does not exist", path.display()));
    }

    let mut files = Vec::new();
    collect_files(path, &mut files)?;
    files.sort();

    let mut loaded = Vec::with_capacity(files.len());
    for f in &files {
        if let Ok(content) = fs::read_to_string(f) {
            let rel = display_rel_path(path, f);
            loaded.push((rel, content));
        }
    }

    Ok(analyze_loaded_files(&path.display().to_string(), &loaded))
}

pub fn scan_sql_str(virtual_name: &str, content: &str) -> ScanReport {
    let loaded = vec![(virtual_name.to_string(), content.to_string())];
    analyze_loaded_files(virtual_name, &loaded)
}

fn display_rel_path(root: &Path, file: &Path) -> String {
    if root.is_file() {
        return file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("input.sql")
            .to_string();
    }
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
}

fn collect_files(current: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if current.is_file() {
        out.push(current.to_path_buf());
        return Ok(());
    }
    let entries = fs::read_dir(current)
        .map_err(|e| format!("failed to read directory '{}': {e}", current.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if p.is_dir() {
            if should_skip_dir(&name_str) {
                continue;
            }
            collect_files(&p, out)?;
        } else if p.is_file() && is_scannable_file(&p) {
            out.push(p);
        }
    }
    Ok(())
}

fn should_skip_dir(name: &str) -> bool {
    matches!(
        name,
        "target"
            | "node_modules"
            | ".git"
            | "dist"
            | "build"
            | "vendor"
            | "__pycache__"
            | ".venv"
            | ".cargo"
    )
}

fn is_scannable_file(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("sql" | "prisma" | "ddl" | "psql") => true,
        Some(_) => false,
        None => {
            // Extensionless migration files inside migrations/ or migrate/ directories
            let path_lower = path.to_string_lossy().to_ascii_lowercase();
            (path_lower.contains("/migrations/")
                || path_lower.contains("/migrate/")
                || path_lower.contains("\\migrations\\"))
                && !path_lower.ends_with(".ds_store")
        }
    }
}

fn analyze_loaded_files(root_path: &str, files: &[(String, String)]) -> ScanReport {
    let mut issues: Vec<ScanIssue> = Vec::new();
    let mut global_indexes: BTreeMap<String, Vec<Vec<String>>> = BTreeMap::new();
    let mut fk_defs: Vec<FkDef> = Vec::new();
    let mut statements_scanned = 0usize;

    for (file_name, content) in files {
        if file_name.to_ascii_lowercase().ends_with(".prisma") {
            let stmts = scan_prisma_file(file_name, content, &mut issues);
            statements_scanned += stmts;
            continue;
        }

        let stmts = split_sql_statements(content);
        statements_scanned += stmts.len();

        for stmt in &stmts {
            collect_sql_schema_metadata(file_name, stmt, &mut global_indexes, &mut fk_defs);
            audit_sql_statement(file_name, stmt, &mut issues);
        }
    }

    // Pass 2: verify every SQL foreign key has a covering leading-column index
    for fk in fk_defs {
        let covered = global_indexes
            .get(&fk.table)
            .is_some_and(|idxs| idxs.iter().any(|cols| cols.starts_with(&fk.cols)));
        if !covered {
            let cols_csv = fk.cols.join(", ");
            let idx_name = sanitize_ident(&format!("idx_{}_{}", fk.table, fk.cols.join("_")));
            let ddl = format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx_name} ON {} ({cols_csv});",
                fk.table
            );
            issues.push(ScanIssue {
                file: fk.file,
                line: fk.line,
                severity: Severity::Warning,
                rule: "missing-fk-index".to_string(),
                title: format!(
                    "Unindexed foreign key ({cols_csv}) on `{}` -> `{}`",
                    fk.table, fk.ref_table
                ),
                detail: format!(
                    "PostgreSQL does not automatically index foreign-key columns. Deleting or updating `{}` rows or joining `{}` will trigger full sequential scans or lock amplification.",
                    fk.ref_table, fk.table
                ),
                suggestion: Some(ddl),
                snippet: None,
            });
        }
    }

    issues.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.rule.cmp(&b.rule))
    });

    let mut critical_count = 0usize;
    let mut warning_count = 0usize;
    let mut info_count = 0usize;
    let mut idx_set = BTreeSet::new();

    for issue in &issues {
        match issue.severity {
            Severity::Critical => critical_count += 1,
            Severity::Warning => warning_count += 1,
            Severity::Info => info_count += 1,
        }
        if let Some(sug) = &issue.suggestion {
            if sug.starts_with("CREATE ") && sug.contains("INDEX ") {
                idx_set.insert(sug.clone());
            }
        }
    }

    ScanReport {
        root_path: root_path.to_string(),
        files_scanned: files.len(),
        statements_scanned,
        critical_count,
        warning_count,
        info_count,
        issues,
        suggested_indexes: idx_set.into_iter().collect(),
    }
}

fn strip_sql_comments(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;

    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    out.push_str("''");
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if in_double {
            if bytes[i] == b'"' {
                in_double = false;
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }

        if bytes[i] == b'\'' {
            in_single = true;
            out.push('\'');
            i += 1;
        } else if bytes[i] == b'"' {
            in_double = true;
            out.push('"');
            i += 1;
        } else if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            } else {
                i = bytes.len();
            }
        } else {
            // Preserve multi-byte UTF-8 chars cleanly
            let s = &content[i..];
            if let Some(ch) = s.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    out
}

fn split_sql_statements(content: &str) -> Vec<SqlStmt> {
    let cleaned = strip_sql_comments(content);
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut line_no = 1usize;
    let mut stmt_start_line = 1usize;
    let mut has_non_ws = false;
    let mut in_single = false;
    let mut prev_char = '\0';

    for ch in cleaned.chars() {
        if !has_non_ws && !ch.is_whitespace() && ch != ';' {
            stmt_start_line = line_no;
            has_non_ws = true;
        }

        if ch == '\'' && prev_char != '\\' {
            in_single = !in_single;
        }

        if ch == ';' && !in_single {
            let trimmed = buf.trim().to_string();
            if !trimmed.is_empty() {
                let raw_lines = numbered_lines(&trimmed, stmt_start_line);
                out.push(SqlStmt {
                    start_line: stmt_start_line,
                    text: trimmed,
                    raw_lines,
                });
            }
            buf.clear();
            has_non_ws = false;
        } else if has_non_ws {
            buf.push(ch);
        }

        if ch == '\n' {
            line_no += 1;
        }
        prev_char = ch;
    }

    let trimmed = buf.trim().to_string();
    if !trimmed.is_empty() {
        let raw_lines = numbered_lines(&trimmed, stmt_start_line);
        out.push(SqlStmt {
            start_line: stmt_start_line,
            text: trimmed,
            raw_lines,
        });
    }
    out
}

fn numbered_lines(stmt: &str, start_line: usize) -> Vec<(usize, String)> {
    stmt.lines()
        .enumerate()
        .map(|(offset, l)| (start_line + offset, l.to_string()))
        .collect()
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn norm_ident(raw: &str) -> String {
    let clean = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']');
    let no_schema = clean.rsplit('.').next().unwrap_or(clean);
    no_schema
        .trim_matches(|c| c == '"' || c == '`')
        .to_ascii_lowercase()
}

fn parse_col_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .filter_map(|part| {
            let first = part
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '(' || c == ')');
            let col = norm_ident(first);
            if col.is_empty() || col.contains('(') {
                None
            } else {
                Some(col)
            }
        })
        .collect()
}

fn collect_sql_schema_metadata(
    file: &str,
    stmt: &SqlStmt,
    indexes: &mut BTreeMap<String, Vec<Vec<String>>>,
    fks: &mut Vec<FkDef>,
) {
    let flat = normalize_ws(&stmt.text);
    let upper = flat.to_ascii_uppercase();

    // 1. CREATE [UNIQUE] INDEX [CONCURRENTLY] [IF NOT EXISTS] <idx> ON [ONLY] <table> ... (<cols>)
    if upper.starts_with("CREATE INDEX ") || upper.starts_with("CREATE UNIQUE INDEX ") {
        if let Some(on_pos) = upper.find(" ON ") {
            let after_on = flat[on_pos + 4..].trim();
            let after_on_clean = if after_on.to_ascii_uppercase().starts_with("ONLY ") {
                after_on[5..].trim()
            } else {
                after_on
            };
            let table_tok = after_on_clean
                .split(|c: char| c.is_whitespace() || c == '(')
                .next()
                .unwrap_or("");
            let table = norm_ident(table_tok);
            if !table.is_empty() {
                if let Some(paren_start) = after_on_clean.find('(') {
                    if let Some(inner) = extract_paren_body(&after_on_clean[paren_start..]) {
                        let cols = parse_col_list(&inner);
                        if !cols.is_empty() {
                            indexes.entry(table).or_default().push(cols);
                        }
                    }
                }
            }
        }
        return;
    }

    // 2. CREATE TABLE [IF NOT EXISTS] <table> ( ... )
    if upper.starts_with("CREATE TABLE ") {
        let after_kw = flat["CREATE TABLE ".len()..].trim();
        let after_if = if after_kw.to_ascii_uppercase().starts_with("IF NOT EXISTS ") {
            after_kw["IF NOT EXISTS ".len()..].trim()
        } else {
            after_kw
        };
        let table_tok = after_if
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or("");
        let table = norm_ident(table_tok);
        if table.is_empty() {
            return;
        }
        if let Some(paren_pos) = stmt.text.find('(') {
            if let Some(body) = extract_paren_body(&stmt.text[paren_pos..]) {
                let prefix_lines = stmt.text[..paren_pos].matches('\n').count();
                let body_start_line = stmt.start_line + prefix_lines;
                parse_create_table_body(file, body_start_line, &table, &body, indexes, fks);
            }
        }
        return;
    }

    // 3. ALTER TABLE [ONLY] <table> ADD [CONSTRAINT ...] FOREIGN KEY (...) REFERENCES ... / PRIMARY KEY / UNIQUE
    if upper.starts_with("ALTER TABLE ") {
        let after_kw = flat["ALTER TABLE ".len()..].trim();
        let after_only = if after_kw.to_ascii_uppercase().starts_with("ONLY ") {
            after_kw["ONLY ".len()..].trim()
        } else {
            after_kw
        };
        let table_tok = after_only.split_whitespace().next().unwrap_or("");
        let table = norm_ident(table_tok);
        if table.is_empty() {
            return;
        }
        if let Some(fk_pos) = upper.find("FOREIGN KEY") {
            let after_fk = &flat[fk_pos + "FOREIGN KEY".len()..];
            if let Some(p_idx) = after_fk.find('(') {
                if let Some(cols_raw) = extract_paren_body(&after_fk[p_idx..]) {
                    let cols = parse_col_list(&cols_raw);
                    if let Some(ref_pos) = after_fk.to_ascii_uppercase().find("REFERENCES ") {
                        let ref_tok = after_fk[ref_pos + "REFERENCES ".len()..]
                            .split(|c: char| c.is_whitespace() || c == '(')
                            .next()
                            .unwrap_or("");
                        if !cols.is_empty() {
                            fks.push(FkDef {
                                file: file.to_string(),
                                line: stmt.start_line,
                                table: table.clone(),
                                cols,
                                ref_table: norm_ident(ref_tok),
                            });
                        }
                    }
                }
            }
        }
        for kw in ["PRIMARY KEY", "UNIQUE"] {
            if let Some(kw_pos) = upper.find(kw) {
                let after = &flat[kw_pos + kw.len()..];
                if let Some(p_idx) = after.find('(') {
                    if let Some(cols_raw) = extract_paren_body(&after[p_idx..]) {
                        let cols = parse_col_list(&cols_raw);
                        if !cols.is_empty() {
                            indexes.entry(table.clone()).or_default().push(cols);
                        }
                    }
                }
            }
        }
    }
}

fn parse_create_table_body(
    file: &str,
    body_start_line: usize,
    table: &str,
    body: &str,
    indexes: &mut BTreeMap<String, Vec<Vec<String>>>,
    fks: &mut Vec<FkDef>,
) {
    let mut depth = 0i32;
    let mut in_single = false;
    let mut item_start = 0usize;
    let mut cur_line = body_start_line;
    let mut item_line = body_start_line;

    for (idx, ch) in body.char_indices() {
        if ch == '\'' {
            in_single = !in_single;
        } else if !in_single {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
            } else if ch == ',' && depth == 0 {
                let item = body[item_start..idx].trim();
                inspect_table_item(file, item_line, table, item, indexes, fks);
                item_start = idx + 1;
                item_line = cur_line;
            }
        }
        if ch == '\n' {
            cur_line += 1;
            if body[item_start..=idx].trim().is_empty() {
                item_line = cur_line;
            }
        }
    }
    let tail = body[item_start..].trim();
    if !tail.is_empty() {
        inspect_table_item(file, item_line, table, tail, indexes, fks);
    }
}

fn inspect_table_item(
    file: &str,
    line: usize,
    table: &str,
    item: &str,
    indexes: &mut BTreeMap<String, Vec<Vec<String>>>,
    fks: &mut Vec<FkDef>,
) {
    if item.is_empty() {
        return;
    }
    let flat = normalize_ws(item);
    let upper = flat.to_ascii_uppercase();

    // Table-level FOREIGN KEY
    if upper.starts_with("FOREIGN KEY")
        || (upper.starts_with("CONSTRAINT ") && upper.contains(" FOREIGN KEY"))
    {
        if let Some(fk_pos) = upper.find("FOREIGN KEY") {
            let after_fk = &flat[fk_pos + "FOREIGN KEY".len()..];
            if let Some(p_idx) = after_fk.find('(') {
                if let Some(cols_raw) = extract_paren_body(&after_fk[p_idx..]) {
                    let cols = parse_col_list(&cols_raw);
                    if let Some(ref_pos) = after_fk.to_ascii_uppercase().find("REFERENCES ") {
                        let ref_tok = after_fk[ref_pos + "REFERENCES ".len()..]
                            .split(|c: char| c.is_whitespace() || c == '(')
                            .next()
                            .unwrap_or("");
                        if !cols.is_empty() {
                            fks.push(FkDef {
                                file: file.to_string(),
                                line,
                                table: table.to_string(),
                                cols,
                                ref_table: norm_ident(ref_tok),
                            });
                        }
                    }
                }
            }
        }
        return;
    }

    // Table-level PRIMARY KEY / UNIQUE
    if upper.starts_with("PRIMARY KEY")
        || upper.starts_with("UNIQUE")
        || (upper.starts_with("CONSTRAINT ")
            && (upper.contains(" PRIMARY KEY") || upper.contains(" UNIQUE")))
    {
        if let Some(p_idx) = flat.find('(') {
            if let Some(cols_raw) = extract_paren_body(&flat[p_idx..]) {
                let cols = parse_col_list(&cols_raw);
                if !cols.is_empty() {
                    indexes.entry(table.to_string()).or_default().push(cols);
                }
            }
        }
        return;
    }

    if upper.starts_with("CHECK ")
        || upper.starts_with("CONSTRAINT ")
        || upper.starts_with("EXCLUDE ")
    {
        return;
    }

    // Column definition
    let col_tok = flat.split_whitespace().next().unwrap_or("");
    let col = norm_ident(col_tok);
    if col.is_empty() {
        return;
    }
    if upper.contains(" PRIMARY KEY") || upper.contains(" UNIQUE") {
        indexes
            .entry(table.to_string())
            .or_default()
            .push(vec![col.clone()]);
    }
    if let Some(ref_pos) = upper.find(" REFERENCES ") {
        let ref_tok = flat[ref_pos + " REFERENCES ".len()..]
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or("");
        fks.push(FkDef {
            file: file.to_string(),
            line,
            table: table.to_string(),
            cols: vec![col],
            ref_table: norm_ident(ref_tok),
        });
    }
}

fn extract_paren_body(s: &str) -> Option<String> {
    let start = s.find('(')?;
    let mut depth = 0i32;
    let mut in_single = false;
    for (idx, ch) in s[start..].char_indices() {
        if ch == '\'' {
            in_single = !in_single;
        } else if !in_single {
            if ch == '(' {
                depth += 1;
            } else if ch == ')' {
                depth -= 1;
                if depth == 0 {
                    return Some(s[start + 1..start + idx].to_string());
                }
            }
        }
    }
    None
}

fn audit_sql_statement(file: &str, stmt: &SqlStmt, issues: &mut Vec<ScanIssue>) {
    let flat = normalize_ws(&stmt.text);
    let upper = flat.to_ascii_uppercase();

    // 1. Blocking DDL: CREATE [UNIQUE] INDEX without CONCURRENTLY
    if (upper.starts_with("CREATE INDEX ") || upper.starts_with("CREATE UNIQUE INDEX "))
        && !upper.contains(" CONCURRENTLY ")
    {
        let is_unique = upper.starts_with("CREATE UNIQUE INDEX ");
        let prefix = if is_unique {
            "CREATE UNIQUE INDEX "
        } else {
            "CREATE INDEX "
        };
        let rest = flat[prefix.len()..].trim();
        let rest_no_if = if rest.to_ascii_uppercase().starts_with("IF NOT EXISTS ") {
            rest["IF NOT EXISTS ".len()..].trim()
        } else {
            rest
        };
        let fixed = format!("{prefix}CONCURRENTLY IF NOT EXISTS {rest_no_if};");
        issues.push(ScanIssue {
            file: file.to_string(),
            line: stmt.start_line,
            severity: Severity::Critical,
            rule: "blocking-create-index".to_string(),
            title: "CREATE INDEX without CONCURRENTLY blocks production writes".to_string(),
            detail: "Non-concurrent index creation acquires a SHARE lock, blocking all INSERT, UPDATE, and DELETE operations on the table for the full build duration.".to_string(),
            suggestion: Some(fixed),
            snippet: Some(clip_snippet(&flat)),
        });
    }

    // 2. Blocking DDL: ALTER TABLE ... ADD COLUMN ... NOT NULL without DEFAULT / ALTER TYPE / DROP COLUMN
    if upper.starts_with("ALTER TABLE ") {
        let table = extract_alter_table_name(&flat).unwrap_or_else(|| "table".to_string());
        if upper.contains(" ADD ") && upper.contains(" NOT NULL") && !upper.contains(" DEFAULT ") {
            issues.push(ScanIssue {
                file: file.to_string(),
                line: stmt.start_line,
                severity: Severity::Critical,
                rule: "unsafe-not-null-add".to_string(),
                title: format!("ALTER TABLE `{table}` ADD NOT NULL column without DEFAULT"),
                detail: "Adding a NOT NULL column without a DEFAULT fails on non-empty tables and acquires an ACCESS EXCLUSIVE lock. Even with a volatile DEFAULT, Postgres rewrites the table.".to_string(),
                suggestion: Some(format!(
                    "1) `ALTER TABLE {table} ADD COLUMN <col> <type>;` (nullable)  2) Backfill in batches  3) `ALTER TABLE {table} ADD CONSTRAINT chk_nn CHECK (<col> IS NOT NULL) NOT VALID; ALTER TABLE {table} VALIDATE CONSTRAINT chk_nn;`"
                )),
                snippet: Some(clip_snippet(&flat)),
            });
        }
        if upper.contains(" TYPE ")
            && (upper.contains(" ALTER COLUMN ") || upper.contains(" ALTER "))
        {
            issues.push(ScanIssue {
                file: file.to_string(),
                line: stmt.start_line,
                severity: Severity::Critical,
                rule: "blocking-alter-type".to_string(),
                title: format!("ALTER COLUMN TYPE on `{table}` acquires ACCESS EXCLUSIVE lock"),
                detail: "Changing a column type typically rewrites the entire table heap and all indexes while holding an ACCESS EXCLUSIVE lock blocking all reads and writes.".to_string(),
                suggestion: Some("Use expand-and-contract: add a new column, dual-write/backfill in batches, swap views/columns, and drop the old column later.".to_string()),
                snippet: Some(clip_snippet(&flat)),
            });
        }
        if upper.contains(" DROP COLUMN ") {
            issues.push(ScanIssue {
                file: file.to_string(),
                line: stmt.start_line,
                severity: Severity::Warning,
                rule: "blocking-drop-column".to_string(),
                title: format!("DROP COLUMN on `{table}` requires ACCESS EXCLUSIVE lock"),
                detail: "Dropping a column acquires ACCESS EXCLUSIVE lock (queued behind long transactions) and breaks running app instances still selecting that column.".to_string(),
                suggestion: Some("Set `SET lock_timeout = '2s';`, ensure application code no longer reads the column, and deploy during low traffic.".to_string()),
                snippet: Some(clip_snippet(&flat)),
            });
        }
    }

    // 3. SELECT * check (excluding COUNT(*) / MIN(*) / arithmetic)
    if let Some(line) = find_select_star_line(&stmt.raw_lines) {
        issues.push(ScanIssue {
            file: file.to_string(),
            line,
            severity: Severity::Warning,
            rule: "select-star".to_string(),
            title: "Unbounded `SELECT *` prevents Index-Only Scans".to_string(),
            detail: "Fetching all columns pulls TOAST/wide heap payloads, prevents covering Index-Only Scans, and breaks when columns are added or dropped.".to_string(),
            suggestion: Some("List only the explicit columns needed by the caller.".to_string()),
            snippet: Some(clip_snippet(&flat)),
        });
    }

    // 4. Unbounded OFFSET pagination (OFFSET >= 100)
    if let Some((line, offset_val)) = find_large_offset(&stmt.raw_lines) {
        issues.push(ScanIssue {
            file: file.to_string(),
            line,
            severity: Severity::Warning,
            rule: "unbounded-offset".to_string(),
            title: format!("Deep pagination `OFFSET {offset_val}` scans & discards {offset_val}+ rows"),
            detail: "Large OFFSET forces PostgreSQL to fetch and discard all skipped rows on every page request, degrading linearly O(N) with page depth.".to_string(),
            suggestion: Some("Switch to keyset/cursor pagination: `WHERE (created_at, id) < ($1, $2) ORDER BY created_at DESC, id DESC LIMIT 25`.".to_string()),
            snippet: Some(clip_snippet(&flat)),
        });
    }

    // 5. Non-sargable predicates in WHERE / ON
    let is_ddl_table_or_idx = upper.starts_with("CREATE TABLE ")
        || upper.starts_with("CREATE INDEX ")
        || upper.starts_with("CREATE UNIQUE INDEX ");
    if !is_ddl_table_or_idx && (upper.contains(" WHERE ") || upper.contains(" ON ")) {
        let inferred_table = infer_query_table(&flat).unwrap_or_else(|| "table".to_string());
        audit_non_sargable_lines(file, &stmt.raw_lines, &inferred_table, issues);
    }
}

fn extract_alter_table_name(flat: &str) -> Option<String> {
    let rest = flat.get("ALTER TABLE ".len()..)?.trim();
    let rest = if rest.to_ascii_uppercase().starts_with("ONLY ") {
        rest["ONLY ".len()..].trim()
    } else {
        rest
    };
    let tok = rest.split_whitespace().next()?;
    let n = norm_ident(tok);
    if n.is_empty() {
        None
    } else {
        Some(n)
    }
}

fn infer_query_table(flat: &str) -> Option<String> {
    let upper = flat.to_ascii_uppercase();
    for kw in [" FROM ", "UPDATE ", "JOIN "] {
        if let Some(pos) = upper.find(kw) {
            let tok = flat[pos + kw.len()..]
                .trim()
                .split(|c: char| c.is_whitespace() || c == '(' || c == ',')
                .next()
                .unwrap_or("");
            let t = norm_ident(tok);
            if !t.is_empty() && t != "select" && t != "only" {
                return Some(t);
            }
        }
    }
    None
}

fn find_select_star_line(lines: &[(usize, String)]) -> Option<usize> {
    for (line_no, line) in lines {
        let masked = mask_single_quoted(line);
        let upper = masked.to_ascii_uppercase();
        if let Some(pos) = upper.find("SELECT ") {
            let rest = upper[pos + "SELECT ".len()..].trim_start();
            let after_distinct = rest
                .strip_prefix("DISTINCT ")
                .map(|s| s.trim_start())
                .unwrap_or(rest);
            // Check up to FROM or end of line
            let proj = after_distinct
                .split(" FROM ")
                .next()
                .unwrap_or(after_distinct);
            for item in proj.split(',') {
                let tok = item.trim();
                if tok == "*" || tok.ends_with(".*") {
                    return Some(*line_no);
                }
            }
        }
    }
    None
}

fn find_large_offset(lines: &[(usize, String)]) -> Option<(usize, u64)> {
    for (line_no, line) in lines {
        let masked = mask_single_quoted(line);
        let upper = masked.to_ascii_uppercase();
        let tokens: Vec<&str> = upper.split_whitespace().collect();
        for win in tokens.windows(2) {
            if win[0] == "OFFSET" {
                let num_str = win[1].trim_end_matches(|c: char| !c.is_ascii_digit());
                if let Ok(n) = num_str.parse::<u64>() {
                    if n >= 100 {
                        return Some((*line_no, n));
                    }
                }
            }
        }
    }
    None
}

fn audit_non_sargable_lines(
    file: &str,
    lines: &[(usize, String)],
    table: &str,
    issues: &mut Vec<ScanIssue>,
) {
    let mut emitted_rules_on_stmt: BTreeSet<(usize, String)> = BTreeSet::new();

    for (line_no, line) in lines {
        let lower = line.to_ascii_lowercase();
        let masked_lower = mask_single_quoted(&lower);

        // Leading-wildcard LIKE / ILIKE '%...'
        if lower.contains("like '%") || lower.contains("ilike '%") {
            let col = extract_col_before_like(&masked_lower).unwrap_or_else(|| "col".to_string());
            let idx = sanitize_ident(&format!("idx_{table}_{col}_trgm"));
            if emitted_rules_on_stmt.insert((*line_no, "leading-wildcard-like".to_string())) {
                issues.push(ScanIssue {
                    file: file.to_string(),
                    line: *line_no,
                    severity: Severity::Warning,
                    rule: "leading-wildcard-like".to_string(),
                    title: format!("Leading-wildcard `LIKE '%...'` on `{table}.{col}` bypasses B-tree indexes"),
                    detail: "Patterns starting with `%` cannot seek into a standard B-tree index and degrade to sequential scans.".to_string(),
                    suggestion: Some(format!(
                        "CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx} ON {table} USING gin ({col} gin_trgm_ops);"
                    )),
                    snippet: Some(clip_snippet(line.trim())),
                });
            }
        }

        // Non-sargable LOWER(col) / UPPER(col) in predicate
        for (fn_prefix, fn_upper) in [("lower(", "LOWER"), ("upper(", "UPPER")] {
            if let Some(col) = extract_fn_col_in_cmp(&masked_lower, fn_prefix) {
                let idx = sanitize_ident(&format!("idx_{table}_{fn_upper}_{col}"));
                if emitted_rules_on_stmt.insert((*line_no, format!("non-sargable-{fn_prefix}"))) {
                    issues.push(ScanIssue {
                        file: file.to_string(),
                        line: *line_no,
                        severity: Severity::Warning,
                        rule: "non-sargable-predicate".to_string(),
                        title: format!("Non-sargable `{fn_upper}({col})` predicate on `{table}`"),
                        detail: format!(
                            "Calling `{fn_upper}({col})` inside WHERE/ON prevents Postgres from using a standard B-tree index on `{col}`."
                        ),
                        suggestion: Some(format!(
                            "CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx} ON {table} ({fn_upper}({col}));"
                        )),
                        snippet: Some(clip_snippet(line.trim())),
                    });
                }
            }
        }

        // Non-sargable DATE(col) / DATE_TRUNC / EXTRACT
        for fn_prefix in ["date(", "date_trunc(", "extract("] {
            if has_fn_in_cmp(&masked_lower, fn_prefix)
                && emitted_rules_on_stmt.insert((*line_no, "non-sargable-date".to_string()))
            {
                issues.push(ScanIssue {
                    file: file.to_string(),
                    line: *line_no,
                    severity: Severity::Warning,
                    rule: "non-sargable-predicate".to_string(),
                    title: format!("Non-sargable `{}` call in WHERE/ON predicate", fn_prefix.trim_end_matches('(').to_ascii_uppercase()),
                    detail: "Wrapping a timestamp column in DATE(), DATE_TRUNC(), or EXTRACT() disables B-tree range index usage.".to_string(),
                    suggestion: Some("Rewrite to a half-open range (`created_at >= '2026-01-01' AND created_at < '2026-01-02'`).".to_string()),
                    snippet: Some(clip_snippet(line.trim())),
                });
            }
        }

        // Non-sargable COALESCE(col, ...)
        if extract_fn_col_in_cmp(&masked_lower, "coalesce(").is_some()
            && emitted_rules_on_stmt.insert((*line_no, "non-sargable-coalesce".to_string()))
        {
            issues.push(ScanIssue {
                file: file.to_string(),
                line: *line_no,
                severity: Severity::Warning,
                rule: "non-sargable-predicate".to_string(),
                title: "Non-sargable `COALESCE()` in WHERE/ON predicate".to_string(),
                detail:
                    "Applying COALESCE() to a column in a filter disables plain B-tree index seeks."
                        .to_string(),
                suggestion: Some(
                    "Use explicit `(col = $1 OR col IS NULL)` or `IS NOT DISTINCT FROM`."
                        .to_string(),
                ),
                snippet: Some(clip_snippet(line.trim())),
            });
        }

        // Arithmetic on column in comparison (`col + 1 >`, `col * 2 =`, etc.)
        if has_sql_col_arithmetic(&masked_lower)
            && emitted_rules_on_stmt.insert((*line_no, "non-sargable-arithmetic".to_string()))
        {
            issues.push(ScanIssue {
                file: file.to_string(),
                line: *line_no,
                severity: Severity::Warning,
                rule: "non-sargable-predicate".to_string(),
                title: "Arithmetic on indexed column in WHERE/ON predicate".to_string(),
                detail: "Expressions like `col + 1 > ...` force full scans because the planner cannot invert arbitrary arithmetic across an index.".to_string(),
                suggestion: Some("Move arithmetic to the literal/parameter side (`col > $1 - 1`).".to_string()),
                snippet: Some(clip_snippet(line.trim())),
            });
        }
    }
}

fn mask_single_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_single = false;
    let mut prev = '\0';
    for ch in s.chars() {
        if ch == '\'' && prev != '\\' {
            in_single = !in_single;
            out.push('\'');
        } else if in_single {
            out.push(' ');
        } else {
            out.push(ch);
        }
        prev = ch;
    }
    out
}

fn extract_col_before_like(masked_lower: &str) -> Option<String> {
    for kw in [" ilike ", " like "] {
        if let Some((lhs, _)) = masked_lower.split_once(kw) {
            let tok = lhs
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.')
                .rfind(|s| !s.is_empty())?;
            let col = tok.rsplit('.').next().unwrap_or(tok);
            if is_ident(col) {
                return Some(col.to_string());
            }
        }
    }
    None
}

fn extract_fn_col_in_cmp(masked_lower: &str, fn_prefix: &str) -> Option<String> {
    let idx = masked_lower.find(fn_prefix)?;
    let rest = &masked_lower[idx + fn_prefix.len()..];
    let end = rest.find([')', ','])?;
    let after_paren = rest.get(rest.find(')')? + 1..)?;
    let has_cmp = ["=", "!=", "<>", "<", ">", " in ", " like ", " ilike "]
        .iter()
        .any(|op| after_paren.contains(op));
    if !has_cmp {
        return None;
    }
    let raw = rest[..end].trim();
    let col = raw.rsplit('.').next().unwrap_or(raw).trim();
    if is_ident(col) {
        Some(col.to_string())
    } else {
        None
    }
}

fn has_fn_in_cmp(masked_lower: &str, fn_prefix: &str) -> bool {
    if let Some(idx) = masked_lower.find(fn_prefix) {
        let after = &masked_lower[idx + fn_prefix.len()..];
        if let Some(close) = after.find(')') {
            let tail = &after[close + 1..];
            return ["=", "!=", "<>", "<", ">", " in "]
                .iter()
                .any(|op| tail.contains(op));
        }
    }
    false
}

fn has_sql_col_arithmetic(masked_lower: &str) -> bool {
    // Look for `<ident> [+ - * /] <num_or_ident> [= != <> < > <= >=]`
    for clause in masked_lower
        .replace(" and ", "\n")
        .replace(" or ", "\n")
        .replace(" where ", "\n")
        .replace(" on ", "\n")
        .lines()
    {
        for cmp in [" = ", " != ", " <> ", " >= ", " <= ", " > ", " < "] {
            if let Some((lhs, _)) = clause.split_once(cmp) {
                for arith in [" + ", " - ", " * ", " / "] {
                    if let Some((l_op, r_op)) = lhs.split_once(arith) {
                        let tok = l_op
                            .trim()
                            .trim_start_matches('(')
                            .split_whitespace()
                            .last()
                            .unwrap_or("");
                        let col = tok.rsplit('.').next().unwrap_or(tok);
                        let rhs_tok = r_op.split_whitespace().next().unwrap_or("");
                        if is_ident(col)
                            && !col.chars().all(|c| c.is_ascii_digit())
                            && !rhs_tok.is_empty()
                        {
                            return true;
                        }
                    }
                }
            }
        }
    }
    false
}

// Prisma schema auditor: detects missing @@index on @relation(fields: [...])
fn scan_prisma_file(file: &str, content: &str, issues: &mut Vec<ScanIssue>) -> usize {
    let mut model_count = 0usize;
    let mut current_model: Option<String> = None;
    let mut mapped_table: Option<String> = None;
    let mut model_indexes: Vec<Vec<String>> = Vec::new();
    let mut model_relations: Vec<(usize, Vec<String>, String)> = Vec::new();

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }

        if current_model.is_none() {
            if let Some(rest) = line.strip_prefix("model ") {
                let name = rest.split_whitespace().next().unwrap_or("").to_string();
                if !name.is_empty() {
                    current_model = Some(name);
                    mapped_table = None;
                    model_indexes.clear();
                    model_relations.clear();
                    model_count += 1;
                }
            }
            continue;
        }

        if line == "}" {
            if let Some(model_name) = current_model.take() {
                let table = mapped_table
                    .take()
                    .unwrap_or_else(|| model_name.to_ascii_lowercase());
                for (rel_line, fields, ref_model) in &model_relations {
                    let covered = model_indexes
                        .iter()
                        .any(|idx_cols| idx_cols.starts_with(fields));
                    if !covered {
                        let prisma_cols = fields.join(", ");
                        let sql_cols: Vec<String> =
                            fields.iter().map(|f| camel_to_snake(f)).collect();
                        let idx_name =
                            sanitize_ident(&format!("idx_{table}_{}", sql_cols.join("_")));
                        let ddl = format!(
                            "CREATE INDEX CONCURRENTLY IF NOT EXISTS {idx_name} ON {table} ({});",
                            sql_cols.join(", ")
                        );
                        issues.push(ScanIssue {
                            file: file.to_string(),
                            line: *rel_line,
                            severity: Severity::Warning,
                            rule: "missing-fk-index".to_string(),
                            title: format!(
                                "Prisma model `{model_name}` relation ({prisma_cols}) -> `{ref_model}` has no @@index"
                            ),
                            detail: format!(
                                "Add `@@index([{prisma_cols}])` to model `{model_name}` so PostgreSQL/MySQL has a supporting FK index."
                            ),
                            suggestion: Some(ddl),
                            snippet: None,
                        });
                    }
                }
            }
            continue;
        }

        if let Some(pos) = line.find("@@map(") {
            if let Some(inner) = extract_paren_body(&line[pos..]) {
                let cleaned = inner.trim().trim_matches('"').to_string();
                if !cleaned.is_empty() {
                    mapped_table = Some(cleaned);
                }
            }
        }
        for attr in ["@@index(", "@@unique(", "@@id("] {
            if let Some(pos) = line.find(attr) {
                if let Some(inner) = extract_paren_body(&line[pos..]) {
                    let bracket = inner.trim().trim_start_matches('[').trim_end_matches(']');
                    let cols: Vec<String> = bracket
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if !cols.is_empty() {
                        model_indexes.push(cols);
                    }
                }
            }
        }
        if line.contains("@id") || line.contains("@unique") {
            if let Some(field) = line.split_whitespace().next() {
                model_indexes.push(vec![field.to_string()]);
            }
        }
        if let Some(rel_pos) = line.find("@relation(") {
            if let Some(inner) = extract_paren_body(&line[rel_pos..]) {
                if let Some(f_pos) = inner.find("fields:") {
                    let after_f = &inner[f_pos + "fields:".len()..];
                    if let (Some(lb), Some(rb)) = (after_f.find('['), after_f.find(']')) {
                        let fields: Vec<String> = after_f[lb + 1..rb]
                            .split(',')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                        let ref_model = line
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("Related")
                            .trim_end_matches('?')
                            .to_string();
                        if !fields.is_empty() {
                            model_relations.push((line_no, fields, ref_model));
                        }
                    }
                }
            }
        }
    }

    model_count
}

fn camel_to_snake(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for (i, ch) in s.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn sanitize_ident(s: &str) -> String {
    let mut clean = String::with_capacity(s.len());
    let mut prev_underscore = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            clean.push(c.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore {
            clean.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = clean.trim_matches('_');
    if trimmed.len() > 63 {
        trimmed[..63].trim_end_matches('_').to_string()
    } else {
        trimmed.to_string()
    }
}

fn clip_snippet(s: &str) -> String {
    if s.chars().count() <= 120 {
        s.to_string()
    } else {
        let head: String = s.chars().take(117).collect();
        format!("{head}...")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_sql_migration_and_query_antipatterns() {
        let sql = r#"
CREATE TABLE orders (
    id BIGINT PRIMARY KEY,
    user_id BIGINT NOT NULL REFERENCES users(id),
    org_id BIGINT NOT NULL,
    email TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    FOREIGN KEY (org_id) REFERENCES orgs(id)
);

CREATE INDEX idx_orders_user_id ON orders (user_id);
CREATE INDEX idx_orders_created_at ON orders (created_at);

ALTER TABLE orders ADD COLUMN tenant_id BIGINT NOT NULL;
ALTER TABLE orders DROP COLUMN legacy_flag;

SELECT * FROM orders
WHERE LOWER(email) = 'a@b.com'
  AND created_at + 1 > 10
  AND name LIKE '%foo'
ORDER BY created_at DESC
LIMIT 25 OFFSET 500;
"#;
        let rep = scan_sql_str("001_test.sql", sql);
        // user_id IS indexed, org_id is NOT indexed
        assert!(rep
            .issues
            .iter()
            .any(|i| i.rule == "missing-fk-index" && i.title.contains("org_id")));
        assert!(!rep
            .issues
            .iter()
            .any(|i| i.rule == "missing-fk-index" && i.title.contains("user_id")));
        assert!(rep.issues.iter().any(|i| i.rule == "blocking-create-index"));
        assert!(rep.issues.iter().any(|i| i.rule == "unsafe-not-null-add"));
        assert!(rep.issues.iter().any(|i| i.rule == "blocking-drop-column"));
        assert!(rep.issues.iter().any(|i| i.rule == "select-star"));
        assert!(rep.issues.iter().any(|i| i.rule == "unbounded-offset"));
        assert!(rep
            .issues
            .iter()
            .any(|i| i.rule == "non-sargable-predicate" && i.title.contains("LOWER")));
        assert!(rep
            .issues
            .iter()
            .any(|i| i.rule == "non-sargable-predicate" && i.title.contains("Arithmetic")));
        assert!(rep.issues.iter().any(|i| i.rule == "leading-wildcard-like"));
    }

    #[test]
    fn clean_sql_has_zero_false_positives() {
        let sql = r#"
CREATE TABLE events (
    id BIGINT PRIMARY KEY,
    org_id BIGINT NOT NULL REFERENCES orgs(id),
    created_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_events_org_created ON events (org_id, created_at);
ALTER TABLE events ADD COLUMN retry_count INT NOT NULL DEFAULT 0;
SELECT COUNT(*) FROM events WHERE org_id = 42 AND created_at >= '2026-01-01' LIMIT 25 OFFSET 20;
"#;
        let rep = scan_sql_str("clean.sql", sql);
        assert!(rep.issues.is_empty(), "unexpected issues: {:?}", rep.issues);
    }

    #[test]
    fn detects_prisma_missing_fk_index() {
        let prisma = r#"
model Order {
  id     Int  @id
  userId Int
  orgId  Int
  user   User @relation(fields: [userId], references: [id])
  org    Org  @relation(fields: [orgId], references: [id])

  @@index([userId])
  @@map("orders")
}
"#;
        let rep = scan_sql_str("schema.prisma", prisma);
        assert_eq!(rep.issues.len(), 1);
        assert_eq!(rep.issues[0].rule, "missing-fk-index");
        assert!(rep.issues[0].title.contains("orgId"));
        assert!(rep.issues[0].suggestion.as_deref().unwrap().contains(
            "CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_org_id ON orders (org_id);"
        ));
    }
}
