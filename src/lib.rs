//! `mcp-budget` — Zero-dependency Rust library & CLI to budget AI agent context.

pub mod budget;
pub mod format;
pub mod json;
pub mod scanner;
pub mod tokens;

pub use budget::{
    evaluate_budget, BudgetEvaluation, BudgetOverrides, CheckResult, CheckStatus, Preset,
};
pub use format::{format_github, format_json, format_markdown, format_text};
pub use json::{escape_json_string, parse_json, JsonValue};
pub use scanner::{scan_path, Category, FindingItem, ScanOptions, ScanReport, SecretFinding};
pub use tokens::estimate_tokens;
