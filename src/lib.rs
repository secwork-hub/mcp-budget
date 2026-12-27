//! `mcp-budget` — Zero-dependency Rust library & CLI to budget AI agent context.

pub mod baseline;
pub mod budget;
pub mod config;
pub mod format;
pub mod json;
pub mod scanner;
pub mod tokens;

pub use baseline::{
    apply_baseline_diff, build_baseline_snapshot, compute_baseline_diff, format_baseline_json,
    format_delta, parse_baseline, read_baseline, write_baseline, BaselineDiff, BaselineSnapshot,
    DiffItem, BASELINE_VERSION,
};
pub use budget::{
    evaluate_budget, BudgetEvaluation, BudgetOverrides, CheckResult, CheckStatus, Preset,
};
pub use config::{
    default_config_json, discover_config, parse_config, read_config, resolve_config_baseline,
    write_default_config, ProjectConfig, CONFIG_FILENAME,
};
pub use format::{
    format_github, format_html, format_json, format_markdown, format_markdown_summary, format_text,
    format_text_summary,
};
pub use json::{escape_json_string, parse_json, JsonValue};
pub use scanner::{scan_path, Category, FindingItem, ScanOptions, ScanReport, SecretFinding};
pub use tokens::estimate_tokens;
