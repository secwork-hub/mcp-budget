//! `mcp-budget` — Zero-dependency Rust library & CLI to budget AI agent context.

pub mod baseline;
pub mod budget;
pub mod config;
pub mod format;
pub mod json;
pub mod scanner;
pub mod tokens;
pub mod trace;

pub use baseline::{
    apply_baseline_diff, build_baseline_snapshot, compute_baseline_diff, format_baseline_json,
    format_delta, parse_baseline, read_baseline, write_baseline, BaselineDiff, BaselineSnapshot,
    DiffItem, BASELINE_VERSION,
};
pub use budget::{
    apply_cost_estimate, compute_cost_estimate, evaluate_budget, BudgetEvaluation,
    BudgetOverrides, CheckResult, CheckStatus, CostConfig, CostEstimate, Preset,
};
pub use config::{
    default_config_json, discover_config, parse_config, read_config, resolve_config_baseline,
    write_default_config, ProjectConfig, CONFIG_FILENAME,
};
pub use format::{
    format_github, format_diagnostics, format_gitlab_codequality, format_html, format_html_with_servers, format_json, format_json_with_servers,
    format_markdown, format_markdown_summary, format_markdown_summary_with_servers,
    format_markdown_with_servers, format_sarif, format_text, format_text_summary,
    format_text_summary_with_servers, format_text_with_servers,
};
pub use json::{escape_json_string, parse_json, JsonValue};
pub use scanner::{detect_duplicate_rule_blocks, scan_path, Category, DuplicateRuleBlock, FindingItem, ScanOptions, ScanReport, SecretFinding};
pub use tokens::estimate_tokens;
pub use trace::{
    analyze_session_trace, apply_session_trace, classify_tool_server,
    compute_static_server_breakdown, parse_trace_records, read_session_trace, ServerBreakdown,
    SessionTraceReport,
};
