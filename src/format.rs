//! Output formatters: text, JSON, Markdown, and GitHub Actions annotations.

use crate::budget::{BudgetEvaluation, CheckStatus};
use crate::json::escape_json_string;
use std::fmt::Write;

pub fn format_text(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "mcp-budget (preset: {}, status: {}{})",
        eval.preset.as_str(),
        eval.overall_status(strict).to_ascii_uppercase(),
        if strict { ", strict" } else { "" }
    );
    let _ = writeln!(
        out,
        "  Rules:  {:>7} / {:<7} tokens ({:.1}%)",
        eval.rules_tokens, eval.max_rules, eval.rules_utilization_pct
    );
    let _ = writeln!(
        out,
        "  Other:  {:>7} / {:<7} tokens ({:.1}%) [skills: {}, mcp: {} across {} server(s)]",
        eval.other_tokens,
        eval.max_other,
        eval.other_utilization_pct,
        eval.skills_tokens,
        eval.mcp_tokens,
        eval.mcp_server_count
    );
    if let (Some(max_total), Some(util)) = (eval.max_total, eval.total_utilization_pct) {
        let _ = writeln!(
            out,
            "  Total:  {:>7} / {:<7} tokens ({:.1}%)",
            eval.total_tokens, max_total, util
        );
    } else {
        let _ = writeln!(out, "  Total:  {:>7} tokens", eval.total_tokens);
    }

    if !eval.items.is_empty() && top > 0 {
        let _ = writeln!(out, "\nTop items:");
        for item in eval.items.iter().take(top) {
            let _ = writeln!(
                out,
                "  [{:<6}] {:>6} tok  {} ({})",
                item.category.as_str(),
                item.tokens,
                item.path,
                item.name
            );
        }
    }

    let _ = writeln!(out, "\nChecks:");
    for check in &eval.checks {
        let tag = match check.status {
            CheckStatus::Pass => "PASS",
            CheckStatus::Warn => "WARN",
            CheckStatus::Fail => "FAIL",
        };
        let _ = writeln!(out, "  [{tag}] {}: {}", check.name, check.message);
    }

    out
}

pub fn format_json(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    let _ = writeln!(out, "  \"preset\": \"{}\",", eval.preset.as_str());
    let _ = writeln!(out, "  \"strict\": {strict},");
    let _ = writeln!(out, "  \"status\": \"{}\",", eval.overall_status(strict));
    let _ = writeln!(out, "  \"exit_code\": {},", eval.exit_code(strict));
    let _ = writeln!(out, "  \"totals\": {{");
    let _ = writeln!(out, "    \"rules_tokens\": {},", eval.rules_tokens);
    let _ = writeln!(out, "    \"max_rules\": {},", eval.max_rules);
    let _ = writeln!(
        out,
        "    \"rules_utilization_pct\": {:.1},",
        eval.rules_utilization_pct
    );
    let _ = writeln!(out, "    \"skills_tokens\": {},", eval.skills_tokens);
    let _ = writeln!(out, "    \"mcp_tokens\": {},", eval.mcp_tokens);
    let _ = writeln!(out, "    \"mcp_server_count\": {},", eval.mcp_server_count);
    let _ = writeln!(out, "    \"other_tokens\": {},", eval.other_tokens);
    let _ = writeln!(out, "    \"max_other\": {},", eval.max_other);
    let _ = writeln!(
        out,
        "    \"other_utilization_pct\": {:.1},",
        eval.other_utilization_pct
    );
    let _ = writeln!(out, "    \"total_tokens\": {},", eval.total_tokens);
    match eval.max_total {
        Some(cap) => {
            let _ = writeln!(out, "    \"max_total\": {cap},");
        }
        None => out.push_str("    \"max_total\": null,\n"),
    }
    match eval.total_utilization_pct {
        Some(p) => {
            let _ = writeln!(out, "    \"total_utilization_pct\": {p:.1}");
        }
        None => out.push_str("    \"total_utilization_pct\": null\n"),
    }
    out.push_str("  },\n");

    out.push_str("  \"checks\": [\n");
    for (i, check) in eval.checks.iter().enumerate() {
        let comma = if i + 1 == eval.checks.len() { "" } else { "," };
        let file_json = match &check.file {
            Some(f) => format!("\"{}\"", escape_json_string(f)),
            None => "null".to_string(),
        };
        let _ = writeln!(
            out,
            "    {{\"name\": \"{}\", \"status\": \"{}\", \"message\": \"{}\", \"file\": {file_json}}}{comma}",
            escape_json_string(&check.name),
            check.status.as_str(),
            escape_json_string(&check.message)
        );
    }
    out.push_str("  ],\n");

    out.push_str("  \"secret_findings\": [\n");
    for (i, secret) in eval.secret_findings.iter().enumerate() {
        let comma = if i + 1 == eval.secret_findings.len() {
            ""
        } else {
            ","
        };
        let _ = writeln!(
            out,
            "    {{\"path\": \"{}\", \"key\": \"{}\", \"prefix\": \"{}\"}}{comma}",
            escape_json_string(&secret.path),
            escape_json_string(&secret.key),
            escape_json_string(&secret.prefix)
        );
    }
    out.push_str("  ],\n");

    write_json_string_array(&mut out, "duplicate_skills", &eval.duplicate_skills, true);
    write_json_string_array(
        &mut out,
        "duplicate_mcp_servers",
        &eval.duplicate_mcp_servers,
        true,
    );
    write_json_string_array(
        &mut out,
        "missing_skill_frontmatter",
        &eval.missing_skill_frontmatter,
        true,
    );

    let shown: Vec<_> = eval.items.iter().take(top).collect();
    out.push_str("  \"items\": [\n");
    for (i, item) in shown.iter().enumerate() {
        let comma = if i + 1 == shown.len() { "" } else { "," };
        let _ = writeln!(
            out,
            "    {{\"category\": \"{}\", \"path\": \"{}\", \"name\": \"{}\", \"tokens\": {}, \"body_tokens\": {}, \"details\": \"{}\"}}{comma}",
            item.category.as_str(),
            escape_json_string(&item.path),
            escape_json_string(&item.name),
            item.tokens,
            item.body_tokens,
            escape_json_string(&item.details)
        );
    }
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn write_json_string_array(out: &mut String, key: &str, values: &[String], trailing_comma: bool) {
    out.push_str("  \"");
    out.push_str(key);
    out.push_str("\": [");
    for (i, v) in values.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(&escape_json_string(v));
        out.push('"');
    }
    if trailing_comma {
        out.push_str("],\n");
    } else {
        out.push_str("]\n");
    }
}

pub fn format_markdown(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "## mcp-budget Report (`{}` — **{}**)\n",
        eval.preset.as_str(),
        eval.overall_status(strict).to_ascii_uppercase()
    );
    out.push_str("| Category | Tokens | Budget | Utilization |\n");
    out.push_str("| --- | ---: | ---: | ---: |\n");
    let _ = writeln!(
        out,
        "| Rules | {} | {} | {:.1}% |",
        eval.rules_tokens, eval.max_rules, eval.rules_utilization_pct
    );
    let _ = writeln!(
        out,
        "| Other (Skills + MCP) | {} | {} | {:.1}% |",
        eval.other_tokens, eval.max_other, eval.other_utilization_pct
    );
    let _ = writeln!(out, "| Skills (catalog) | {} | — | — |", eval.skills_tokens);
    let _ = writeln!(
        out,
        "| MCP ({} server(s)) | {} | — | — |",
        eval.mcp_server_count, eval.mcp_tokens
    );
    match (eval.max_total, eval.total_utilization_pct) {
        (Some(cap), Some(util)) => {
            let _ = writeln!(
                out,
                "| **Total** | **{}** | **{}** | **{:.1}%** |",
                eval.total_tokens, cap, util
            );
        }
        _ => {
            let _ = writeln!(out, "| **Total** | **{}** | — | — |", eval.total_tokens);
        }
    }

    if !eval.items.is_empty() && top > 0 {
        out.push_str("\n### Top Context Consumers\n\n");
        out.push_str("| Category | Path | Name | Tokens | Body Tokens |\n");
        out.push_str("| --- | --- | --- | ---: | ---: |\n");
        for item in eval.items.iter().take(top) {
            let _ = writeln!(
                out,
                "| `{}` | `{}` | `{}` | {} | {} |",
                item.category.as_str(),
                item.path,
                item.name,
                item.tokens,
                item.body_tokens
            );
        }
    }

    out.push_str("\n### Checks\n\n");
    out.push_str("| Status | Check | Details |\n");
    out.push_str("| --- | --- | --- |\n");
    for check in &eval.checks {
        let icon = match check.status {
            CheckStatus::Pass => "PASS",
            CheckStatus::Warn => "WARN",
            CheckStatus::Fail => "FAIL",
        };
        let _ = writeln!(out, "| `{icon}` | `{}` | {} |", check.name, check.message);
    }

    out
}

pub fn format_github(eval: &BudgetEvaluation, strict: bool) -> String {
    let mut out = String::new();
    for check in &eval.checks {
        let level = match check.status {
            CheckStatus::Pass => "notice",
            CheckStatus::Warn => {
                if strict {
                    "error"
                } else {
                    "warning"
                }
            }
            CheckStatus::Fail => "error",
        };
        let title = escape_github_property(&format!("mcp-budget:{}", check.name));
        let msg = escape_github_data(&check.message);
        match &check.file {
            Some(file) => {
                let file_prop = escape_github_property(file);
                let _ = writeln!(out, "::{level} file={file_prop},title={title}::{msg}");
            }
            None => {
                let _ = writeln!(out, "::{level} title={title}::{msg}");
            }
        }
    }
    out
}

fn escape_github_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn escape_github_property(s: &str) -> String {
    escape_github_data(s)
        .replace(':', "%3A")
        .replace(',', "%2C")
}
