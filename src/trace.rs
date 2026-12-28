//! Session trace parser, static-vs-injected comparison, and per-server MCP breakdown.

use crate::budget::{BudgetEvaluation, CheckResult, CheckStatus};
use crate::json::{escape_json_string, parse_json, JsonValue};
use crate::scanner::{Category, FindingItem, ScanReport};
use crate::tokens::estimate_tokens;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerBreakdown {
    pub server: String,
    pub tool_count: usize,
    pub tokens: usize,
    pub files: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionTraceReport {
    pub entries_parsed: usize,
    pub injected_system_tokens: usize,
    pub injected_tools_tokens: usize,
    pub tool_definitions_count: usize,
    pub unique_tools: usize,
    pub total_injected_tokens: usize,
    pub inventory_tokens: usize,
    pub injection_ratio_pct: f64,
    pub referenced_inventory_items: usize,
    pub on_demand_skipped_items: usize,
    pub trace_server_breakdown: Vec<ServerBreakdown>,
}

/// Classifies a tool name into its MCP server prefix.
///
/// Supported conventions:
/// - `mcp__<server>__<tool>` -> `<server>`
/// - `mcp_<server>_<tool>` -> `<server>`
/// - `<server>__<tool>` -> `<server>`
/// - `<server>:<tool>` -> `<server>`
/// - anything else -> `"unscoped"`
pub fn classify_tool_server(tool_name: &str) -> String {
    let name = tool_name.trim();
    if let Some(rest) = name.strip_prefix("mcp__") {
        if let Some((server, tool)) = rest.split_once("__") {
            if !server.is_empty() && !tool.is_empty() {
                return server.to_string();
            }
        }
    }
    if let Some(rest) = name.strip_prefix("mcp_") {
        if let Some((server, tool)) = rest.split_once('_') {
            if !server.is_empty() && !tool.is_empty() {
                return server.to_string();
            }
        }
    }
    if let Some((server, tool)) = name.split_once("__") {
        if !server.is_empty() && !tool.is_empty() {
            return server.to_string();
        }
    }
    if let Some((server, tool)) = name.split_once(':') {
        if !server.is_empty() && !tool.is_empty() {
            return server.to_string();
        }
    }
    "unscoped".to_string()
}

/// Groups static MCP findings by server name, sorted descending by tokens.
pub fn compute_static_server_breakdown(items: &[FindingItem]) -> Vec<ServerBreakdown> {
    let mut map: BTreeMap<String, (usize, usize, BTreeSet<String>)> = BTreeMap::new();
    for item in items {
        if item.category != Category::Mcp {
            continue;
        }
        let tool_count = parse_schema_file_count(&item.details).unwrap_or(1);
        let entry = map
            .entry(item.name.clone())
            .or_insert_with(|| (0, 0, BTreeSet::new()));
        entry.0 += tool_count;
        entry.1 += item.tokens;
        entry.2.insert(item.path.clone());
    }
    let mut breakdown: Vec<ServerBreakdown> = map
        .into_iter()
        .map(|(server, (tool_count, tokens, files))| ServerBreakdown {
            server,
            tool_count,
            tokens,
            files: files.len(),
        })
        .collect();
    breakdown.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.server.cmp(&b.server)));
    breakdown
}

fn parse_schema_file_count(details: &str) -> Option<usize> {
    let rest = details.strip_suffix(" schema file(s)")?;
    rest.trim().parse::<usize>().ok()
}

/// Parses a session trace formatted as a JSON array, a single JSON object, or JSONL.
pub fn parse_trace_records(content: &str) -> Result<Vec<JsonValue>, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if let Ok(value) = parse_json(trimmed) {
        return Ok(match value {
            JsonValue::Array(items) => items,
            other => vec![other],
        });
    }
    let mut records = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let line_trimmed = line.trim();
        if line_trimmed.is_empty() {
            continue;
        }
        let val = parse_json(line_trimmed)
            .map_err(|e| format!("invalid JSONL on line {}: {e}", idx + 1))?;
        records.push(val);
    }
    Ok(records)
}

#[derive(Default)]
struct TraceAccum {
    injected_system_tokens: usize,
    injected_tools_tokens: usize,
    tool_definitions_count: usize,
    unique_tool_names: BTreeSet<String>,
    servers: BTreeMap<String, (usize, usize)>, // (tool_count, tokens)
}

/// Reads and analyzes a session trace file against a static [`ScanReport`].
pub fn read_session_trace(path: &Path, scan: &ScanReport) -> Result<SessionTraceReport, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read trace '{}': {e}", path.display()))?;
    analyze_session_trace(&content, scan)
        .map_err(|e| format!("failed to parse trace '{}': {e}", path.display()))
}

/// Analyzes serialized session trace content (JSON or JSONL) against a static [`ScanReport`].
pub fn analyze_session_trace(content: &str, scan: &ScanReport) -> Result<SessionTraceReport, String> {
    let records = parse_trace_records(content)?;
    let entries_parsed = records.len();

    let mut acc = TraceAccum::default();
    for record in &records {
        visit_trace_value(record, &mut acc);
    }

    let total_injected_tokens = acc.injected_system_tokens + acc.injected_tools_tokens;
    let inventory_tokens: usize = scan.items.iter().map(|i| i.tokens).sum();
    let injection_ratio_pct = if inventory_tokens == 0 {
        0.0
    } else {
        (total_injected_tokens as f64 / inventory_tokens as f64) * 100.0
    };

    let serialized_trace = content.to_ascii_lowercase();
    let mut referenced_inventory_items = 0usize;
    for item in &scan.items {
        if item_referenced_in_trace(item, &serialized_trace) {
            referenced_inventory_items += 1;
        }
    }
    let on_demand_skipped_items = scan.items.len().saturating_sub(referenced_inventory_items);

    let mut trace_server_breakdown: Vec<ServerBreakdown> = acc
        .servers
        .into_iter()
        .map(|(server, (tool_count, tokens))| ServerBreakdown {
            server,
            tool_count,
            tokens,
            files: 0,
        })
        .collect();
    trace_server_breakdown
        .sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.server.cmp(&b.server)));

    Ok(SessionTraceReport {
        entries_parsed,
        injected_system_tokens: acc.injected_system_tokens,
        injected_tools_tokens: acc.injected_tools_tokens,
        tool_definitions_count: acc.tool_definitions_count,
        unique_tools: acc.unique_tool_names.len(),
        total_injected_tokens,
        inventory_tokens,
        injection_ratio_pct,
        referenced_inventory_items,
        on_demand_skipped_items,
        trace_server_breakdown,
    })
}

fn item_referenced_in_trace(item: &FindingItem, trace_lower: &str) -> bool {
    let path_lower = item.path.to_ascii_lowercase();
    if !path_lower.is_empty() && trace_lower.contains(&path_lower) {
        return true;
    }
    let basename = item
        .path
        .rsplit('/')
        .next()
        .unwrap_or(item.path.as_str())
        .to_ascii_lowercase();
    if !basename.is_empty() && basename != "skill.md" && trace_lower.contains(&basename) {
        return true;
    }
    if item.category == Category::Skills || item.category == Category::Mcp {
        let name_lower = item.name.to_ascii_lowercase();
        if !name_lower.is_empty() && trace_lower.contains(&name_lower) {
            return true;
        }
    }
    false
}

fn visit_trace_value(value: &JsonValue, acc: &mut TraceAccum) {
    let map = match value.as_object() {
        Some(m) => m,
        None => {
            if let Some(arr) = value.as_array() {
                for item in arr {
                    visit_trace_value(item, acc);
                }
            }
            return;
        }
    };

    let role = map.get("role").and_then(JsonValue::as_str);
    let kind = map.get("type").and_then(JsonValue::as_str);
    let is_system_record =
        matches!(role, Some("system" | "developer")) || matches!(kind, Some("system"));

    if is_system_record {
        let tokens = map
            .get("content")
            .or_else(|| map.get("text"))
            .or_else(|| map.get("message"))
            .map(estimate_json_value_tokens)
            .unwrap_or_else(|| estimate_json_value_tokens(value));
        acc.injected_system_tokens += tokens;
    }

    if let Some(sys_val) = map.get("system") {
        match sys_val {
            JsonValue::String(s) => acc.injected_system_tokens += estimate_tokens(s),
            JsonValue::Array(_) => {
                acc.injected_system_tokens += estimate_json_value_tokens(sys_val);
            }
            _ => {}
        }
    }

    for key in ["tools", "tool_definitions", "functions", "mcp_servers"] {
        if let Some(val) = map.get(key) {
            collect_tools_field(key, val, acc);
        }
    }

    if let Some(messages) = map.get("messages").and_then(JsonValue::as_array) {
        for msg in messages {
            visit_trace_value(msg, acc);
        }
    }
}

fn collect_tools_field(field_name: &str, value: &JsonValue, acc: &mut TraceAccum) {
    match value {
        JsonValue::Array(items) => {
            for item in items {
                let tokens = estimate_json_value_tokens(item);
                let tool_name = extract_tool_name(item);
                let server = if field_name == "mcp_servers" {
                    item.get("name")
                        .and_then(JsonValue::as_str)
                        .or_else(|| item.get("server").and_then(JsonValue::as_str))
                        .map(str::to_string)
                        .unwrap_or_else(|| "unscoped".to_string())
                } else {
                    tool_name
                        .as_deref()
                        .map(classify_tool_server)
                        .unwrap_or_else(|| "unscoped".to_string())
                };
                acc.injected_tools_tokens += tokens;
                acc.tool_definitions_count += 1;
                if let Some(name) = tool_name {
                    acc.unique_tool_names.insert(name);
                }
                let entry = acc.servers.entry(server).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += tokens;
            }
        }
        JsonValue::Object(map) => {
            for (k, v) in map {
                let tokens = estimate_json_value_tokens(v);
                acc.injected_tools_tokens += tokens;
                let server = if field_name == "mcp_servers" {
                    k.clone()
                } else {
                    classify_tool_server(k)
                };
                if field_name == "mcp_servers" {
                    if let Some(tools_arr) = v.get("tools").and_then(JsonValue::as_array) {
                        let count = tools_arr.len().max(1);
                        acc.tool_definitions_count += tools_arr.len();
                        for t in tools_arr {
                            if let Some(name) = extract_tool_name(t) {
                                acc.unique_tool_names.insert(name);
                            }
                        }
                        let entry = acc.servers.entry(server).or_insert((0, 0));
                        entry.0 += count;
                        entry.1 += tokens;
                    } else {
                        acc.tool_definitions_count += 1;
                        acc.unique_tool_names.insert(k.clone());
                        let entry = acc.servers.entry(server).or_insert((0, 0));
                        entry.0 += 1;
                        entry.1 += tokens;
                    }
                } else {
                    acc.tool_definitions_count += 1;
                    acc.unique_tool_names.insert(k.clone());
                    let entry = acc.servers.entry(server).or_insert((0, 0));
                    entry.0 += 1;
                    entry.1 += tokens;
                }
            }
        }
        _ => {}
    }
}

fn extract_tool_name(item: &JsonValue) -> Option<String> {
    item.get("name")
        .and_then(JsonValue::as_str)
        .or_else(|| {
            item.get("function")
                .and_then(|f| f.get("name"))
                .and_then(JsonValue::as_str)
        })
        .map(str::to_string)
}

fn estimate_json_value_tokens(val: &JsonValue) -> usize {
    match val {
        JsonValue::String(s) => estimate_tokens(s),
        _ => {
            let mut buf = String::new();
            write_compact_json(val, &mut buf);
            estimate_tokens(&buf)
        }
    }
}

fn write_compact_json(val: &JsonValue, out: &mut String) {
    match val {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Number(n) => {
            let _ = write!(out, "{n}");
        }
        JsonValue::String(s) => {
            out.push('"');
            out.push_str(&escape_json_string(s));
            out.push('"');
        }
        JsonValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_compact_json(item, out);
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('"');
                out.push_str(&escape_json_string(k));
                out.push_str("\":");
                write_compact_json(v, out);
            }
            out.push('}');
        }
    }
}

/// Attaches a session trace report to `eval` and enforces optional `max_injected` cap.
pub fn apply_session_trace(
    eval: &mut BudgetEvaluation,
    trace: SessionTraceReport,
    max_injected: Option<usize>,
) {
    if let Some(cap) = max_injected {
        let (status, message) = if trace.total_injected_tokens > cap {
            (
                CheckStatus::Fail,
                format!(
                    "{} / {} injected tokens exceeds max-injected budget",
                    trace.total_injected_tokens, cap
                ),
            )
        } else {
            (
                CheckStatus::Pass,
                format!("{} / {} injected tokens", trace.total_injected_tokens, cap),
            )
        };
        eval.checks.push(CheckResult {
            name: "max-injected".to_string(),
            status,
            message,
            file: None,
        });
    }
    eval.session_trace = Some(trace);
}
