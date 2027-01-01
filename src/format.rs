//! Output formatters: text, JSON, Markdown, GitHub Actions annotations, and HTML dashboard.

use crate::baseline::{format_delta, BaselineDiff, DiffItem};
use crate::budget::{BudgetEvaluation, CheckStatus};
use crate::json::escape_json_string;
use crate::trace::ServerBreakdown;
use std::fmt::Write;

fn count_checks(eval: &BudgetEvaluation) -> (usize, usize, usize) {
    let mut pass = 0usize;
    let mut warn = 0usize;
    let mut fail = 0usize;
    for check in &eval.checks {
        match check.status {
            CheckStatus::Pass => pass += 1,
            CheckStatus::Warn => warn += 1,
            CheckStatus::Fail => fail += 1,
        }
    }
    (pass, warn, fail)
}

fn collect_diff_rows(diff: &BaselineDiff, limit: usize) -> Vec<(&'static str, &DiffItem)> {
    let mut rows = Vec::new();
    for item in &diff.changed {
        rows.push(("changed", item));
    }
    for item in &diff.added {
        rows.push(("added", item));
    }
    for item in &diff.removed {
        rows.push(("removed", item));
    }
    rows.sort_by(|a, b| {
        b.1.delta
            .cmp(&a.1.delta)
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    if limit > 0 {
        rows.truncate(limit);
    }
    rows
}

pub fn format_text(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    format_text_inner(eval, strict, top, top, false)
}

pub fn format_text_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
    format_text_inner(eval, strict, top, top_servers, false)
}

pub fn format_text_summary(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    format_text_inner(eval, strict, top, top, true)
}

pub fn format_text_summary_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
    format_text_inner(eval, strict, top, top_servers, true)
}

fn format_text_inner(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
    summary_only: bool,
) -> String {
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

    if let Some(diff) = &eval.baseline_diff {
        let _ = writeln!(out, "\nBaseline diff:");
        let _ = writeln!(
            out,
            "  Total:  {} ({} -> {})",
            format_delta(diff.total_delta),
            diff.baseline_total_tokens,
            eval.total_tokens
        );
        let _ = writeln!(
            out,
            "  Rules:  {} ({} -> {})",
            format_delta(diff.rules_delta),
            diff.baseline_rules_tokens,
            eval.rules_tokens
        );
        let _ = writeln!(
            out,
            "  Other:  {} ({} -> {}) [skills: {}, mcp: {} across {} server(s)]",
            format_delta(diff.other_delta),
            diff.baseline_other_tokens,
            eval.other_tokens,
            format_delta(diff.skills_delta),
            format_delta(diff.mcp_delta),
            format_delta(diff.mcp_server_delta)
        );
        let diff_rows = collect_diff_rows(diff, if top > 0 { top } else { 5 });
        for (kind, item) in diff_rows {
            let _ = writeln!(
                out,
                "  [{kind:<7}] {:>7} tok  {} ({} -> {})",
                format_delta(item.delta),
                item.path,
                item.baseline_tokens,
                item.current_tokens
            );
        }
    }

    if !eval.server_breakdown.is_empty() && top_servers > 0 {
        let _ = writeln!(out, "\nMCP servers (static):");
        for srv in eval.server_breakdown.iter().take(top_servers) {
            let _ = writeln!(
                out,
                "  {:<24} {:>6} tok  {} tool(s)  {} file(s)",
                srv.server, srv.tokens, srv.tool_count, srv.files
            );
        }
    }

    if let Some(trace) = &eval.session_trace {
        let _ = writeln!(out, "\nSession trace:");
        let _ = writeln!(out, "  Entries parsed:    {}", trace.entries_parsed);
        let _ = writeln!(out, "  Injected system:   {} tok", trace.injected_system_tokens);
        let _ = writeln!(
            out,
            "  Injected tools:    {} tok ({} defs, {} unique)",
            trace.injected_tools_tokens, trace.tool_definitions_count, trace.unique_tools
        );
        let _ = writeln!(
            out,
            "  Total injected:    {} / {} inventory ({:.1}%)",
            trace.total_injected_tokens, trace.inventory_tokens, trace.injection_ratio_pct
        );
        let _ = writeln!(
            out,
            "  Inventory match:   {} referenced, {} on-demand/skipped",
            trace.referenced_inventory_items, trace.on_demand_skipped_items
        );
        if !trace.trace_server_breakdown.is_empty() && top_servers > 0 {
            let _ = writeln!(out, "  Trace MCP servers:");
            for srv in trace.trace_server_breakdown.iter().take(top_servers) {
                let _ = writeln!(
                    out,
                    "    {:<22} {:>6} tok  {} tool(s)",
                    srv.server, srv.tokens, srv.tool_count
                );
            }
        }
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

    if !eval.duplicate_rule_blocks.is_empty() {
        let _ = writeln!(
            out,
            "\nDuplicate Rule Blocks ({} found, ~{} reclaimable tokens):",
            eval.duplicate_rule_blocks.len(),
            eval.reclaimable_tokens
        );
        for blk in eval.duplicate_rule_blocks.iter().take(top.max(5)) {
            let _ = writeln!(
                out,
                "  - ~{} wasted ({} tok x {} files): {} [{}]",
                blk.wasted_tokens,
                blk.tokens,
                blk.files.len(),
                blk.preview,
                blk.files.join(", ")
            );
        }
    }

    if let Some(cost) = &eval.cost_estimate {
        let _ = writeln!(
            out,
            "\nEstimated Context Burn (USD @ ${:.2}/1M tok, {} turns/day x {}d, {} dev(s)):",
            cost.cost_per_1m_usd, cost.turns_per_day, cost.workdays_per_month, cost.devs
        );
        let _ = writeln!(out, "  Per turn:        ${:.4}", cost.per_turn_usd);
        let _ = writeln!(out, "  Per dev / month: ${:.2}", cost.per_dev_month_usd);
        let _ = writeln!(out, "  Team / month:    ${:.2}", cost.team_month_usd);
        let _ = writeln!(
            out,
            "  Reclaimable:     ${:.2}/dev/mo (${:.2}/team/mo)",
            cost.reclaimable_dev_month_usd, cost.reclaimable_team_month_usd
        );
    }

    if summary_only {
        let (pass, warn, fail) = count_checks(eval);
        let _ = writeln!(
            out,
            "\nChecks summary: {} total ({} pass, {} warn, {} fail)",
            eval.checks.len(),
            pass,
            warn,
            fail
        );
    } else {
        let _ = writeln!(out, "\nChecks:");
        for check in &eval.checks {
            let tag = match check.status {
                CheckStatus::Pass => "PASS",
                CheckStatus::Warn => "WARN",
                CheckStatus::Fail => "FAIL",
            };
            let _ = writeln!(out, "  [{tag}] {}: {}", check.name, check.message);
        }
    }

    out
}

pub fn format_json(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    format_json_with_servers(eval, strict, top, top)
}

pub fn format_json_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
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

    write_json_server_breakdown(
        &mut out,
        "  ",
        "server_breakdown",
        &eval.server_breakdown,
        top_servers,
        true,
    );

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
    let _ = writeln!(out, "  \"reclaimable_tokens\": {},", eval.reclaimable_tokens);
    out.push_str("  \"duplicate_rule_blocks\": [\n");
    for (idx, blk) in eval.duplicate_rule_blocks.iter().enumerate() {
        let comma = if idx + 1 < eval.duplicate_rule_blocks.len() { "," } else { "" };
        let files_json: Vec<String> = blk
            .files
            .iter()
            .map(|f| format!("\"{}\"", escape_json_string(f)))
            .collect();
        let _ = writeln!(
            out,
            "    {{\"preview\": \"{}\", \"tokens\": {}, \"wasted_tokens\": {}, \"files\": [{}]}}{comma}",
            escape_json_string(&blk.preview),
            blk.tokens,
            blk.wasted_tokens,
            files_json.join(", ")
        );
    }
    out.push_str("  ],\n");
    let _ = writeln!(out, "  \"reclaimable_tokens\": {},", eval.reclaimable_tokens);
    out.push_str("  \"duplicate_rule_blocks\": [\n");
    for (idx, blk) in eval.duplicate_rule_blocks.iter().enumerate() {
        let comma = if idx + 1 < eval.duplicate_rule_blocks.len() { "," } else { "" };
        let files_json: Vec<String> = blk
            .files
            .iter()
            .map(|f| format!("\"{}\"", escape_json_string(f)))
            .collect();
        let _ = writeln!(
            out,
            "    {{\"preview\": \"{}\", \"tokens\": {}, \"wasted_tokens\": {}, \"files\": [{}]}}{comma}",
            escape_json_string(&blk.preview),
            blk.tokens,
            blk.wasted_tokens,
            files_json.join(", ")
        );
    }
    out.push_str("  ],\n");
    write_json_string_array(
        &mut out,
        "missing_skill_frontmatter",
        &eval.missing_skill_frontmatter,
        true,
    );

    match &eval.cost_estimate {
        Some(cost) => {
            out.push_str("  \"cost_estimate\": {\n");
            let _ = writeln!(out, "    \"cost_per_1m_usd\": {:.4},", cost.cost_per_1m_usd);
            let _ = writeln!(out, "    \"turns_per_day\": {},", cost.turns_per_day);
            let _ = writeln!(out, "    \"workdays_per_month\": {},", cost.workdays_per_month);
            let _ = writeln!(out, "    \"devs\": {},", cost.devs);
            let _ = writeln!(out, "    \"per_turn_usd\": {:.4},", cost.per_turn_usd);
            let _ = writeln!(out, "    \"per_dev_month_usd\": {:.2},", cost.per_dev_month_usd);
            let _ = writeln!(out, "    \"team_month_usd\": {:.2},", cost.team_month_usd);
            let _ = writeln!(out, "    \"reclaimable_dev_month_usd\": {:.2},", cost.reclaimable_dev_month_usd);
            let _ = writeln!(out, "    \"reclaimable_team_month_usd\": {:.2}", cost.reclaimable_team_month_usd);
            out.push_str("  },\n");
        }
        None => {
            out.push_str("  \"cost_estimate\": null,\n");
        }
    }

    match &eval.baseline_diff {
        Some(diff) => {
            out.push_str("  \"baseline_diff\": {\n");
            let _ = writeln!(out, "    \"baseline_rules_tokens\": {},", diff.baseline_rules_tokens);
            let _ = writeln!(out, "    \"baseline_skills_tokens\": {},", diff.baseline_skills_tokens);
            let _ = writeln!(out, "    \"baseline_mcp_tokens\": {},", diff.baseline_mcp_tokens);
            let _ = writeln!(out, "    \"baseline_other_tokens\": {},", diff.baseline_other_tokens);
            let _ = writeln!(out, "    \"baseline_total_tokens\": {},", diff.baseline_total_tokens);
            let _ = writeln!(out, "    \"baseline_mcp_server_count\": {},", diff.baseline_mcp_server_count);
            let _ = writeln!(out, "    \"rules_delta\": {},", diff.rules_delta);
            let _ = writeln!(out, "    \"skills_delta\": {},", diff.skills_delta);
            let _ = writeln!(out, "    \"mcp_delta\": {},", diff.mcp_delta);
            let _ = writeln!(out, "    \"other_delta\": {},", diff.other_delta);
            let _ = writeln!(out, "    \"total_delta\": {},", diff.total_delta);
            let _ = writeln!(out, "    \"mcp_server_delta\": {},", diff.mcp_server_delta);
            write_json_diff_items(&mut out, "added", &diff.added, true);
            write_json_diff_items(&mut out, "removed", &diff.removed, true);
            write_json_diff_items(&mut out, "changed", &diff.changed, false);
            out.push_str("  },\n");
        }
        None => {
            out.push_str("  \"baseline_diff\": null,\n");
        }
    }

    match &eval.session_trace {
        Some(trace) => {
            out.push_str("  \"session_trace\": {\n");
            let _ = writeln!(out, "    \"entries_parsed\": {},", trace.entries_parsed);
            let _ = writeln!(out, "    \"injected_system_tokens\": {},", trace.injected_system_tokens);
            let _ = writeln!(out, "    \"injected_tools_tokens\": {},", trace.injected_tools_tokens);
            let _ = writeln!(out, "    \"tool_definitions_count\": {},", trace.tool_definitions_count);
            let _ = writeln!(out, "    \"unique_tools\": {},", trace.unique_tools);
            let _ = writeln!(out, "    \"total_injected_tokens\": {},", trace.total_injected_tokens);
            let _ = writeln!(out, "    \"inventory_tokens\": {},", trace.inventory_tokens);
            let _ = writeln!(out, "    \"injection_ratio_pct\": {:.1},", trace.injection_ratio_pct);
            let _ = writeln!(out, "    \"referenced_inventory_items\": {},", trace.referenced_inventory_items);
            let _ = writeln!(out, "    \"on_demand_skipped_items\": {},", trace.on_demand_skipped_items);
            write_json_server_breakdown(
                &mut out,
                "    ",
                "trace_server_breakdown",
                &trace.trace_server_breakdown,
                top_servers,
                false,
            );
            out.push_str("  },\n");
        }
        None => {
            out.push_str("  \"session_trace\": null,\n");
        }
    }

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

fn write_json_server_breakdown(
    out: &mut String,
    indent: &str,
    key: &str,
    servers: &[ServerBreakdown],
    limit: usize,
    trailing_comma: bool,
) {
    let comma = if trailing_comma { "," } else { "" };
    let shown: Vec<_> = if limit > 0 {
        servers.iter().take(limit).collect()
    } else {
        Vec::new()
    };
    if shown.is_empty() {
        let _ = writeln!(out, "{indent}\"{key}\": []{comma}");
        return;
    }
    let _ = writeln!(out, "{indent}\"{key}\": [");
    for (i, srv) in shown.iter().enumerate() {
        let item_comma = if i + 1 == shown.len() { "" } else { "," };
        let _ = writeln!(
            out,
            "{indent}  {{\"server\": \"{}\", \"tool_count\": {}, \"tokens\": {}, \"files\": {}}}{item_comma}",
            escape_json_string(&srv.server),
            srv.tool_count,
            srv.tokens,
            srv.files
        );
    }
    let _ = writeln!(out, "{indent}]{comma}");
}

fn write_json_diff_items(out: &mut String, key: &str, items: &[DiffItem], trailing_comma: bool) {
    let comma = if trailing_comma { "," } else { "" };
    if items.is_empty() {
        let _ = writeln!(out, "    \"{key}\": []{comma}");
        return;
    }
    let _ = writeln!(out, "    \"{key}\": [");
    for (i, item) in items.iter().enumerate() {
        let item_comma = if i + 1 == items.len() { "" } else { "," };
        let _ = writeln!(
            out,
            "      {{\"path\": \"{}\", \"baseline_tokens\": {}, \"current_tokens\": {}, \"delta\": {}}}{item_comma}",
            escape_json_string(&item.path),
            item.baseline_tokens,
            item.current_tokens,
            item.delta
        );
    }
    let _ = writeln!(out, "    ]{comma}");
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
    format_markdown_inner(eval, strict, top, top, false)
}

pub fn format_markdown_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
    format_markdown_inner(eval, strict, top, top_servers, false)
}

pub fn format_markdown_summary(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    format_markdown_inner(eval, strict, top, top, true)
}

pub fn format_markdown_summary_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
    format_markdown_inner(eval, strict, top, top_servers, true)
}

fn format_markdown_inner(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
    summary_only: bool,
) -> String {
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

    if let Some(diff) = &eval.baseline_diff {
        out.push_str("\n### Baseline Diff\n\n");
        out.push_str("| Metric | Baseline | Current | Delta |\n");
        out.push_str("| --- | ---: | ---: | ---: |\n");
        let _ = writeln!(out, "| Rules | {} | {} | `{}` |", diff.baseline_rules_tokens, eval.rules_tokens, format_delta(diff.rules_delta));
        let _ = writeln!(out, "| Skills | {} | {} | `{}` |", diff.baseline_skills_tokens, eval.skills_tokens, format_delta(diff.skills_delta));
        let _ = writeln!(out, "| MCP | {} | {} | `{}` |", diff.baseline_mcp_tokens, eval.mcp_tokens, format_delta(diff.mcp_delta));
        let _ = writeln!(out, "| Other (Skills + MCP) | {} | {} | `{}` |", diff.baseline_other_tokens, eval.other_tokens, format_delta(diff.other_delta));
        let _ = writeln!(out, "| MCP servers | {} | {} | `{}` |", diff.baseline_mcp_server_count, eval.mcp_server_count, format_delta(diff.mcp_server_delta));
        let _ = writeln!(out, "| **Total** | **{}** | **{}** | **`{}`** |", diff.baseline_total_tokens, eval.total_tokens, format_delta(diff.total_delta));

        let diff_rows = collect_diff_rows(diff, if top > 0 { top } else { 10 });
        if !diff_rows.is_empty() {
            out.push_str("\n| Change | Path | Baseline | Current | Delta |\n");
            out.push_str("| --- | --- | ---: | ---: | ---: |\n");
            for (kind, item) in diff_rows {
                let _ = writeln!(out, "| `{kind}` | `{}` | {} | {} | `{}` |", item.path, item.baseline_tokens, item.current_tokens, format_delta(item.delta));
            }
        }
    }

    if !eval.server_breakdown.is_empty() && top_servers > 0 {
        out.push_str("\n### MCP Server Breakdown (Static)\n\n");
        out.push_str("| Server | Tools | Files | Tokens |\n");
        out.push_str("| --- | ---: | ---: | ---: |\n");
        for srv in eval.server_breakdown.iter().take(top_servers) {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} | {} |",
                srv.server, srv.tool_count, srv.files, srv.tokens
            );
        }
    }

    if let Some(trace) = &eval.session_trace {
        out.push_str("\n### Session Trace Comparison\n\n");
        out.push_str("| Metric | Value |\n");
        out.push_str("| --- | ---: |\n");
        let _ = writeln!(out, "| Entries parsed | {} |", trace.entries_parsed);
        let _ = writeln!(out, "| Injected system tokens | {} |", trace.injected_system_tokens);
        let _ = writeln!(out, "| Injected tools tokens | {} |", trace.injected_tools_tokens);
        let _ = writeln!(
            out,
            "| Tool definitions (unique) | {} ({}) |",
            trace.tool_definitions_count, trace.unique_tools
        );
        let _ = writeln!(
            out,
            "| **Total injected / inventory** | **{} / {} ({:.1}%)** |",
            trace.total_injected_tokens, trace.inventory_tokens, trace.injection_ratio_pct
        );
        let _ = writeln!(
            out,
            "| Referenced vs on-demand/skipped | {} / {} |",
            trace.referenced_inventory_items, trace.on_demand_skipped_items
        );
        if !trace.trace_server_breakdown.is_empty() && top_servers > 0 {
            out.push_str("\n| Trace Server | Tools | Tokens |\n");
            out.push_str("| --- | ---: | ---: |\n");
            for srv in trace.trace_server_breakdown.iter().take(top_servers) {
                let _ = writeln!(
                    out,
                    "| `{}` | {} | {} |",
                    srv.server, srv.tool_count, srv.tokens
                );
            }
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

    if !eval.duplicate_rule_blocks.is_empty() {
        let _ = writeln!(
            out,
            "\n### Duplicate Rule Blocks ({} found, ~{} reclaimable tokens)\n",
            eval.duplicate_rule_blocks.len(),
            eval.reclaimable_tokens
        );
        out.push_str("| Wasted | Tokens | Files | Preview |\n");
        out.push_str("| ---: | ---: | --- | --- |\n");
        for blk in eval.duplicate_rule_blocks.iter().take(top.max(5)) {
            let preview_esc = blk.preview.replace('|', "\\|");
            let _ = writeln!(
                out,
                "| ~{} | {} | {} | {} |",
                blk.wasted_tokens,
                blk.tokens,
                blk.files.join(", "),
                preview_esc
            );
        }
    }

    if let Some(cost) = &eval.cost_estimate {
        out.push_str("\n### Estimated Context Burn (USD)\n\n");
        out.push_str("| Metric | Value |\n");
        out.push_str("| --- | ---: |\n");
        let _ = writeln!(out, "| Rate (per 1M tokens) | ${:.2} |", cost.cost_per_1m_usd);
        let _ = writeln!(out, "| Workload | {} turns/day x {} days x {} dev(s) |", cost.turns_per_day, cost.workdays_per_month, cost.devs);
        let _ = writeln!(out, "| Per turn | ${:.4} |", cost.per_turn_usd);
        let _ = writeln!(out, "| Per dev / month | ${:.2} |", cost.per_dev_month_usd);
        let _ = writeln!(out, "| Team / month | ${:.2} |", cost.team_month_usd);
        let _ = writeln!(out, "| Reclaimable / dev / month | ${:.2} |", cost.reclaimable_dev_month_usd);
        let _ = writeln!(out, "| Reclaimable / team / month | ${:.2} |", cost.reclaimable_team_month_usd);
    }

    if summary_only {
        let (pass, warn, fail) = count_checks(eval);
        let _ = writeln!(
            out,
            "\n### Checks Summary\n\n{} total: {} pass, {} warn, {} fail.",
            eval.checks.len(),
            pass,
            warn,
            fail
        );
    } else {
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
    }

    out
}

pub fn format_github(eval: &BudgetEvaluation, strict: bool) -> String {
    let mut out = String::new();
    let mut emitted_total_delta = false;
    let mut emitted_max_injected = false;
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
        let message = if let Some(diff) = &eval.baseline_diff {
            match check.name.as_str() {
                "rules-budget" => format!("{} (delta={})", check.message, format_delta(diff.rules_delta)),
                "other-budget" => format!("{} (delta={})", check.message, format_delta(diff.other_delta)),
                "total-budget" | "baseline-max-delta" => {
                    emitted_total_delta = true;
                    format!("{} (delta={})", check.message, format_delta(diff.total_delta))
                }
                "max-injected" => {
                    emitted_max_injected = true;
                    check.message.clone()
                }
                _ => check.message.clone(),
            }
        } else {
            if check.name == "max-injected" {
                emitted_max_injected = true;
            }
            check.message.clone()
        };
        let msg = escape_github_data(&message);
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
    if let Some(diff) = &eval.baseline_diff {
        if !emitted_total_delta {
            let title = escape_github_property("mcp-budget:baseline-diff");
            let msg = escape_github_data(&format!(
                "delta={} (rules={}, other={}, mcp_servers={})",
                format_delta(diff.total_delta),
                format_delta(diff.rules_delta),
                format_delta(diff.other_delta),
                format_delta(diff.mcp_server_delta)
            ));
            let _ = writeln!(out, "::notice title={title}::{msg}");
        }
    }
    if let Some(trace) = &eval.session_trace {
        if !emitted_max_injected {
            let title = escape_github_property("mcp-budget:session-trace");
            let msg = escape_github_data(&format!(
                "injected={}/{} ({:.1}%), system={}, tools={} ({} unique), skipped={}",
                trace.total_injected_tokens,
                trace.inventory_tokens,
                trace.injection_ratio_pct,
                trace.injected_system_tokens,
                trace.injected_tools_tokens,
                trace.unique_tools,
                trace.on_demand_skipped_items
            ));
            let _ = writeln!(out, "::notice title={title}::{msg}");
        }
    }
    out
}

pub fn format_html(eval: &BudgetEvaluation, strict: bool, top: usize) -> String {
    format_html_with_servers(eval, strict, top, top)
}

pub fn format_html_with_servers(
    eval: &BudgetEvaluation,
    strict: bool,
    top: usize,
    top_servers: usize,
) -> String {
    let verdict = eval.overall_status(strict).to_ascii_uppercase();
    let badge_class = match verdict.as_str() {
        "PASS" => "badge-pass",
        "WARN" => "badge-warn",
        _ => "badge-fail",
    };
    let (pass, warn, fail) = count_checks(eval);

    let mut out = String::new();
    out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n");
    out.push_str("<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = writeln!(
        out,
        "<title>mcp-budget — {} ({verdict})</title>",
        escape_html(eval.preset.as_str())
    );
    out.push_str(
        "<style>\
:root{--bg:#0d1117;--panel:#161b22;--border:#30363d;--text:#e6edf3;--muted:#8b949e;--pass:#2ea043;--warn:#d29922;--fail:#f85149;--accent:#58a6ff;--track:#21262d}\
*{box-sizing:border-box}\
body{margin:0;padding:24px;background:var(--bg);color:var(--text);font:14px/1.5 -apple-system,BlinkMacSystemFont,\"Segoe UI\",Helvetica,Arial,sans-serif}\
.wrap{max-width:1040px;margin:0 auto}\
header{display:flex;align-items:center;justify-content:space-between;gap:12px;flex-wrap:wrap;margin-bottom:20px;padding-bottom:14px;border-bottom:1px solid var(--border)}\
h1{margin:0;font-size:20px;font-weight:600}\
h2{margin:24px 0 10px;font-size:15px;font-weight:600;color:var(--text)}\
.meta{color:var(--muted);font-size:13px}\
.badge{display:inline-block;padding:4px 12px;border-radius:999px;font-weight:700;font-size:12px;letter-spacing:.04em}\
.badge-pass{background:rgba(46,160,67,.18);color:#56d364;border:1px solid rgba(46,160,67,.5)}\
.badge-warn{background:rgba(210,153,34,.18);color:#e3b341;border:1px solid rgba(210,153,34,.5)}\
.badge-fail{background:rgba(248,81,73,.18);color:#ff7b72;border:1px solid rgba(248,81,73,.5)}\
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:14px}\
.card{background:var(--panel);border:1px solid var(--border);border-radius:10px;padding:16px}\
.card-title{font-size:12px;text-transform:uppercase;letter-spacing:.04em;color:var(--muted);margin-bottom:6px}\
.card-val{font-size:20px;font-weight:600;margin-bottom:10px}\
.bar{height:10px;background:var(--track);border-radius:999px;overflow:hidden}\
.fill{height:100%;border-radius:999px}\
.fill-pass{background:var(--pass)}.fill-warn{background:var(--warn)}.fill-fail{background:var(--fail)}\
.sub{margin-top:8px;color:var(--muted);font-size:12px}\
.pill-row{display:flex;flex-wrap:wrap;gap:8px;margin-top:10px}\
.pill{display:inline-block;padding:3px 10px;border-radius:999px;font-size:12px;font-weight:600;border:1px solid var(--border);background:var(--track)}\
.delta-pos{color:#ff7b72;border-color:rgba(248,81,73,.45);background:rgba(248,81,73,.14)}\
.delta-neg{color:#56d364;border-color:rgba(46,160,67,.45);background:rgba(46,160,67,.14)}\
.delta-zero{color:var(--muted)}\
table{width:100%;border-collapse:collapse;background:var(--panel);border:1px solid var(--border);border-radius:10px;overflow:hidden}\
th,td{padding:10px 12px;border-bottom:1px solid var(--border);text-align:left;vertical-align:top}\
th{font-size:12px;text-transform:uppercase;letter-spacing:.04em;color:var(--muted);background:#12171e}\
tr:last-child td{border-bottom:none}\
.num{text-align:right;font-variant-numeric:tabular-nums}\
code{background:var(--track);padding:2px 6px;border-radius:6px;font-size:12px;color:#c9d1d9}\
.tag-pass{color:#56d364;font-weight:700}.tag-warn{color:#e3b341;font-weight:700}.tag-fail{color:#ff7b72;font-weight:700}\
footer{margin-top:24px;color:var(--muted);font-size:12px;text-align:right}\
</style>\n",
    );
    out.push_str("</head>\n<body>\n<div class=\"wrap\">\n");
    out.push_str("<header><div><h1>mcp-budget Report</h1>");
    let _ = writeln!(
        out,
        "<div class=\"meta\">Preset: <code>{}</code>{} &middot; {} pass &middot; {} warn &middot; {} fail</div></div>",
        escape_html(eval.preset.as_str()),
        if strict { " &middot; strict" } else { "" },
        pass,
        warn,
        fail
    );
    let _ = writeln!(out, "<span class=\"badge {badge_class}\">{verdict}</span></header>");

    out.push_str("<section class=\"grid\">\n");
    write_html_budget_card(
        &mut out,
        "Rules Budget",
        eval.rules_tokens,
        Some(eval.max_rules),
        Some(eval.rules_utilization_pct),
        "Always-on instruction files",
    );
    let other_sub = format!(
        "skills: {} tok &middot; mcp: {} tok ({} server(s))",
        eval.skills_tokens, eval.mcp_tokens, eval.mcp_server_count
    );
    write_html_budget_card(
        &mut out,
        "Other Budget (Skills + MCP)",
        eval.other_tokens,
        Some(eval.max_other),
        Some(eval.other_utilization_pct),
        &other_sub,
    );
    write_html_budget_card(
        &mut out,
        "Total Context",
        eval.total_tokens,
        eval.max_total,
        eval.total_utilization_pct,
        if eval.max_total.is_some() {
            "Combined budget cap"
        } else {
            "No combined cap configured"
        },
    );
    out.push_str("</section>\n");

    if let Some(diff) = &eval.baseline_diff {
        out.push_str("<h2>Baseline Diff</h2>\n");
        let total_cls = html_delta_class(diff.total_delta);
        out.push_str("<div class=\"card\"><div class=\"card-title\">Total Delta vs Baseline</div>");
        let _ = write!(
            out,
            "<div class=\"card-val\"><span class=\"pill {total_cls}\">{} tok</span> <span class=\"meta\">({} &rarr; {})</span></div>",
            format_delta(diff.total_delta),
            diff.baseline_total_tokens,
            eval.total_tokens
        );
        out.push_str("<div class=\"pill-row\">");
        write_html_delta_pill(&mut out, "Rules", diff.rules_delta);
        write_html_delta_pill(&mut out, "Skills", diff.skills_delta);
        write_html_delta_pill(&mut out, "MCP", diff.mcp_delta);
        write_html_delta_pill(&mut out, "Other", diff.other_delta);
        write_html_delta_pill(&mut out, "MCP servers", diff.mcp_server_delta);
        out.push_str("</div></div>\n");

        let diff_rows = collect_diff_rows(diff, if top > 0 { top } else { 10 });
        if !diff_rows.is_empty() {
            out.push_str("<h2>Changed Files vs Baseline</h2>\n");
            out.push_str("<table><thead><tr><th>Change</th><th>Path</th><th class=\"num\">Baseline</th><th class=\"num\">Current</th><th class=\"num\">Delta</th></tr></thead><tbody>\n");
            for (kind, item) in diff_rows {
                let d_cls = html_delta_class(item.delta);
                let _ = writeln!(
                    out,
                    "<tr><td><code>{}</code></td><td><code>{}</code></td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\"><span class=\"pill {d_cls}\">{}</span></td></tr>",
                    escape_html(kind),
                    escape_html(&item.path),
                    item.baseline_tokens,
                    item.current_tokens,
                    format_delta(item.delta)
                );
            }
            out.push_str("</tbody></table>\n");
        }
    }

    if !eval.server_breakdown.is_empty() && top_servers > 0 {
        out.push_str("<h2>MCP Server Breakdown (Static)</h2>\n");
        out.push_str("<table><thead><tr><th>Server</th><th class=\"num\">Tools</th><th class=\"num\">Files</th><th class=\"num\">Tokens</th></tr></thead><tbody>\n");
        for srv in eval.server_breakdown.iter().take(top_servers) {
            let _ = writeln!(
                out,
                "<tr><td><code>{}</code></td><td class=\"num\">{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                escape_html(&srv.server),
                srv.tool_count,
                srv.files,
                srv.tokens
            );
        }
        out.push_str("</tbody></table>\n");
    }

    if let Some(trace) = &eval.session_trace {
        out.push_str("<h2>Session Trace Comparison</h2>\n");
        let sub = format!(
            "system: {} tok &middot; tools: {} tok ({} defs, {} unique) &middot; {} referenced / {} on-demand skipped",
            trace.injected_system_tokens,
            trace.injected_tools_tokens,
            trace.tool_definitions_count,
            trace.unique_tools,
            trace.referenced_inventory_items,
            trace.on_demand_skipped_items
        );
        write_html_budget_card(
            &mut out,
            "Injected vs Inventory",
            trace.total_injected_tokens,
            Some(trace.inventory_tokens),
            Some(trace.injection_ratio_pct),
            &sub,
        );
        if !trace.trace_server_breakdown.is_empty() && top_servers > 0 {
            out.push_str("<table><thead><tr><th>Trace Server</th><th class=\"num\">Tools</th><th class=\"num\">Tokens</th></tr></thead><tbody>\n");
            for srv in trace.trace_server_breakdown.iter().take(top_servers) {
                let _ = writeln!(
                    out,
                    "<tr><td><code>{}</code></td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                    escape_html(&srv.server),
                    srv.tool_count,
                    srv.tokens
                );
            }
            out.push_str("</tbody></table>\n");
        }
    }

    if !eval.items.is_empty() && top > 0 {
        out.push_str("<h2>Top Context Consumers</h2>\n");
        out.push_str("<table><thead><tr><th>Category</th><th>Path</th><th>Name</th><th class=\"num\">Tokens</th><th class=\"num\">Body Tokens</th></tr></thead><tbody>\n");
        for item in eval.items.iter().take(top) {
            let _ = writeln!(
                out,
                "<tr><td><code>{}</code></td><td><code>{}</code></td><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td></tr>",
                escape_html(item.category.as_str()),
                escape_html(&item.path),
                escape_html(&item.name),
                item.tokens,
                item.body_tokens
            );
        }
        out.push_str("</tbody></table>\n");
    }

    if !eval.duplicate_rule_blocks.is_empty() {
        let _ = writeln!(
            out,
            "<h2>Duplicate Rule Blocks ({} found, ~{} reclaimable tokens)</h2>\n",
            eval.duplicate_rule_blocks.len(),
            eval.reclaimable_tokens
        );
        out.push_str("<table><thead><tr><th>Wasted</th><th>Block</th><th>Files</th><th>Preview</th></tr></thead><tbody>\n");
        for blk in &eval.duplicate_rule_blocks {
            let _ = writeln!(
                out,
                "<tr><td>~{}</td><td>{}</td><td><code>{}</code></td><td>{}</td></tr>",
                blk.wasted_tokens,
                blk.tokens,
                escape_html(&blk.files.join(", ")),
                escape_html(&blk.preview)
            );
        }
        out.push_str("</tbody></table>\n");
    }

    if let Some(cost) = &eval.cost_estimate {
        out.push_str("<h2>Estimated Context Burn (USD)</h2>\n");
        out.push_str("<table><thead><tr><th>Metric</th><th>Value</th></tr></thead><tbody>\n");
        let _ = writeln!(out, "<tr><td>Rate (per 1M tokens)</td><td>${:.2}</td></tr>", cost.cost_per_1m_usd);
        let _ = writeln!(out, "<tr><td>Workload</td><td>{} turns/day &times; {} days &times; {} dev(s)</td></tr>", cost.turns_per_day, cost.workdays_per_month, cost.devs);
        let _ = writeln!(out, "<tr><td>Per turn</td><td>${:.4}</td></tr>", cost.per_turn_usd);
        let _ = writeln!(out, "<tr><td>Per dev / month</td><td>${:.2}</td></tr>", cost.per_dev_month_usd);
        let _ = writeln!(out, "<tr><td>Team / month</td><td>${:.2}</td></tr>", cost.team_month_usd);
        let _ = writeln!(out, "<tr><td>Reclaimable / dev / month</td><td>${:.2}</td></tr>", cost.reclaimable_dev_month_usd);
        let _ = writeln!(out, "<tr><td>Reclaimable / team / month</td><td>${:.2}</td></tr>", cost.reclaimable_team_month_usd);
        out.push_str("</tbody></table>\n");
    }

    out.push_str("<h2>Check Diagnostics</h2>\n");
    out.push_str("<table><thead><tr><th>Status</th><th>Check</th><th>Details</th></tr></thead><tbody>\n");
    for check in &eval.checks {
        let (label, cls) = match check.status {
            CheckStatus::Pass => ("PASS", "tag-pass"),
            CheckStatus::Warn => ("WARN", "tag-warn"),
            CheckStatus::Fail => ("FAIL", "tag-fail"),
        };
        let _ = writeln!(
            out,
            "<tr><td class=\"{cls}\">{label}</td><td><code>{}</code></td><td>{}</td></tr>",
            escape_html(&check.name),
            escape_html(&check.message)
        );
    }
    out.push_str("</tbody></table>\n");

    let _ = writeln!(
        out,
        "<footer>Generated by mcp-budget v{} &middot; zero external dependencies &middot; secrets strictly redacted</footer>",
        escape_html(env!("CARGO_PKG_VERSION"))
    );
    out.push_str("</div>\n</body>\n</html>\n");
    out
}

fn html_delta_class(delta: isize) -> &'static str {
    if delta > 0 {
        "delta-pos"
    } else if delta < 0 {
        "delta-neg"
    } else {
        "delta-zero"
    }
}

fn write_html_delta_pill(out: &mut String, label: &str, delta: isize) {
    let cls = html_delta_class(delta);
    let _ = write!(
        out,
        "<span class=\"pill {cls}\">{}: {}</span>",
        escape_html(label),
        format_delta(delta)
    );
}

fn write_html_budget_card(
    out: &mut String,
    title: &str,
    used: usize,
    budget: Option<usize>,
    pct_opt: Option<f64>,
    subtitle: &str,
) {
    out.push_str("<div class=\"card\">");
    let _ = write!(out, "<div class=\"card-title\">{}</div>", escape_html(title));
    match (budget, pct_opt) {
        (Some(max), Some(pct)) => {
            let clamped = pct.clamp(0.0, 100.0);
            let fill_cls = if pct >= 100.0 {
                "fill-fail"
            } else if pct >= 80.0 {
                "fill-warn"
            } else {
                "fill-pass"
            };
            let _ = write!(
                out,
                "<div class=\"card-val\">{used} / {max} <span class=\"meta\">({pct:.1}%)</span></div>"
            );
            let _ = write!(
                out,
                "<div class=\"bar\"><div class=\"fill {fill_cls}\" style=\"width:{clamped:.1}%\"></div></div>"
            );
        }
        _ => {
            let _ = write!(out, "<div class=\"card-val\">{used} tok</div>");
            out.push_str("<div class=\"bar\"><div class=\"fill fill-pass\" style=\"width:0%\"></div></div>");
        }
    }
    let _ = writeln!(out, "<div class=\"sub\">{subtitle}</div></div>");
}

fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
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


fn sarif_rule_meta(rule_id: &str) -> (&'static str, &'static str) {
    match rule_id {
        "rules-budget" => (
            "Rules context token budget exceeded or approaching limit",
            "Total tokens in always-on rule files (AGENTS.md, CLAUDE.md, GEMINI.md, .cursor/rules/*) exceeded or neared the configured cap.",
        ),
        "other-budget" => (
            "Skills and MCP context token budget exceeded or approaching limit",
            "Combined tokens for skills and MCP server definitions exceeded or neared the configured cap.",
        ),
        "total-budget" => (
            "Total context token budget exceeded or approaching limit",
            "Combined rules, skills, and MCP tokens exceeded or neared --max-total.",
        ),
        "max-file" => (
            "Single file exceeds per-file token cap",
            "An individual rule, skill, or MCP configuration file exceeded --max-file.",
        ),
        "duplicate-skill" => (
            "Duplicate skill name detected",
            "Multiple SKILL.md files declare the same skill name.",
        ),
        "duplicate-mcp-server" => (
            "Duplicate MCP server name detected",
            "Multiple MCP configuration files define the same server name.",
        ),
        "duplicate-rule-blocks" => (
            "Duplicate rule paragraph across rule files",
            "Identical rule paragraph appears in two or more rule files, wasting context tokens.",
        ),
        "missing-skill-frontmatter" => (
            "Skill file missing required frontmatter",
            "SKILL.md is missing required name or description YAML frontmatter.",
        ),
        "plaintext-secret" => (
            "Possible hardcoded secret prefix in MCP config",
            "An MCP config env/headers field matches a known secret prefix. Values are strictly redacted.",
        ),
        "max-delta" => (
            "Token delta vs baseline exceeded cap",
            "Current scan increased total tokens beyond --max-delta relative to the baseline snapshot.",
        ),
        "max-injected" => (
            "Session-injected tokens exceeded cap",
            "Actual injected tokens observed in the session trace exceeded --max-injected.",
        ),
        _ => (
            "Context budget diagnostic",
            "Finding reported by mcp-budget context budget evaluation.",
        ),
    }
}

/// Format evaluation findings as SARIF 2.1.0 for GitHub Code Scanning / Security tab.
/// Pass checks emit no results; secret values are never emitted.
pub fn format_sarif(eval: &BudgetEvaluation, strict: bool) -> String {
    struct SarifResult {
        rule_id: String,
        level: &'static str,
        message: String,
        primary: Option<String>,
        related: Vec<String>,
    }
    let mut results: Vec<SarifResult> = Vec::new();
    let mut seen_rules: Vec<String> = Vec::new();
    let mut push_rule = |id: &str| {
        if !seen_rules.iter().any(|r| r == id) {
            seen_rules.push(id.to_string());
        }
    };

    for check in &eval.checks {
        let level = match check.status {
            CheckStatus::Pass => continue,
            CheckStatus::Fail => "error",
            CheckStatus::Warn => {
                if strict {
                    "error"
                } else {
                    "warning"
                }
            }
        };

        if check.name == "duplicate-rule-blocks" && !eval.duplicate_rule_blocks.is_empty() {
            push_rule("duplicate-rule-blocks");
            for blk in &eval.duplicate_rule_blocks {
                let primary = blk.files.first().cloned();
                let related = if blk.files.len() > 1 {
                    blk.files[1..].to_vec()
                } else {
                    Vec::new()
                };
                let msg = format!(
                    "Duplicate rule block (~{} wasted tokens, {} tok across {} files): {}",
                    blk.wasted_tokens,
                    blk.tokens,
                    blk.files.len(),
                    blk.preview
                );
                results.push(SarifResult {
                    rule_id: "duplicate-rule-blocks".to_string(),
                    level,
                    message: msg,
                    primary,
                    related,
                });
            }
            continue;
        }

        push_rule(&check.name);
        results.push(SarifResult {
            rule_id: check.name.clone(),
            level,
            message: check.message.clone(),
            primary: check.file.clone(),
            related: Vec::new(),
        });
    }

    let mut out = String::new();
    out.push_str("{\n");
    out.push_str("  \"$schema\": \"https://json.schemastore.org/sarif-2.1.0.json\",\n");
    out.push_str("  \"version\": \"2.1.0\",\n");
    out.push_str("  \"runs\": [\n");
    out.push_str("    {\n");
    out.push_str("      \"tool\": {\n");
    out.push_str("        \"driver\": {\n");
    out.push_str("          \"name\": \"mcp-budget\",\n");
    let _ = writeln!(
        out,
        "          \"version\": \"{}\",",
        escape_json_string(env!("CARGO_PKG_VERSION"))
    );
    out.push_str("          \"informationUri\": \"https://github.com/secwork-hub/mcp-budget\",\n");
    out.push_str("          \"rules\": [");
    if !seen_rules.is_empty() {
        out.push('\n');
        for (idx, rule_id) in seen_rules.iter().enumerate() {
            let (short_desc, full_desc) = sarif_rule_meta(rule_id);
            let comma = if idx + 1 < seen_rules.len() { "," } else { "" };
            let _ = writeln!(
                out,
                "            {{\"id\": \"{}\", \"shortDescription\": {{\"text\": \"{}\"}}, \"fullDescription\": {{\"text\": \"{}\"}}}}{comma}",
                escape_json_string(rule_id),
                escape_json_string(short_desc),
                escape_json_string(full_desc)
            );
        }
        out.push_str("          ]\n");
    } else {
        out.push_str("]\n");
    }
    out.push_str("        }\n");
    out.push_str("      },\n");
    out.push_str("      \"results\": [");
    if !results.is_empty() {
        out.push('\n');
        for (idx, SarifResult { rule_id, level, message: msg, primary, related }) in results.iter().enumerate() {
            let comma = if idx + 1 < results.len() { "," } else { "" };
            out.push_str("        {\n");
            let _ = writeln!(out, "          \"ruleId\": \"{}\",", escape_json_string(rule_id));
            let _ = writeln!(out, "          \"level\": \"{level}\",");
            let _ = writeln!(
                out,
                "          \"message\": {{\"text\": \"{}\"}}{}",
                escape_json_string(msg),
                if primary.is_some() || !related.is_empty() { "," } else { "" }
            );
            if let Some(uri) = primary {
                let _ = writeln!(
                    out,
                    "          \"locations\": [{{\"physicalLocation\": {{\"artifactLocation\": {{\"uri\": \"{}\"}}}}}}]{}",
                    escape_json_string(uri),
                    if !related.is_empty() { "," } else { "" }
                );
            }
            if !related.is_empty() {
                out.push_str("          \"relatedLocations\": [");
                for (ridx, rel_uri) in related.iter().enumerate() {
                    let rcomma = if ridx + 1 < related.len() { "," } else { "" };
                    let _ = write!(
                        out,
                        "{{\"id\": {}, \"physicalLocation\": {{\"artifactLocation\": {{\"uri\": \"{}\"}}}}, \"message\": {{\"text\": \"Also duplicated here\"}}}}{rcomma}",
                        ridx + 1,
                        escape_json_string(rel_uri)
                    );
                }
                out.push_str("]\n");
            }
            let _ = writeln!(out, "        }}{comma}");
        }
        out.push_str("      ]\n");
    } else {
        out.push_str("]\n");
    }
    out.push_str("    }\n");
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}


fn fnv1a_64_hex(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for (idx, part) in parts.iter().enumerate() {
        if idx > 0 {
            hash ^= 0x1f;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        for byte in part.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    format!("{hash:016x}")
}

/// Format evaluation findings as GitLab Code Quality JSON (`artifacts:reports:codequality`).
/// Pass checks emit no issues; secret values are strictly redacted.
pub fn format_gitlab_codequality(eval: &BudgetEvaluation, strict: bool) -> String {
    struct CqIssue {
        description: String,
        check_name: String,
        fingerprint: String,
        severity: &'static str,
        path: String,
    }

    let mut issues: Vec<CqIssue> = Vec::new();
    for check in &eval.checks {
        let severity = match check.status {
            CheckStatus::Pass => continue,
            CheckStatus::Fail => {
                if check.name == "plaintext-secret" {
                    "blocker"
                } else {
                    "critical"
                }
            }
            CheckStatus::Warn => {
                if strict {
                    "critical"
                } else {
                    "major"
                }
            }
        };

        if check.name == "duplicate-rule-blocks" && !eval.duplicate_rule_blocks.is_empty() {
            for blk in &eval.duplicate_rule_blocks {
                let path = blk.files.first().cloned().unwrap_or_else(|| ".".to_string());
                let description = format!(
                    "Duplicate rule block (~{} wasted tokens across {}): {}",
                    blk.wasted_tokens,
                    blk.files.join(", "),
                    blk.preview
                );
                let fingerprint = fnv1a_64_hex(&["duplicate-rule-blocks", &path, &blk.preview]);
                issues.push(CqIssue {
                    description,
                    check_name: "duplicate-rule-blocks".to_string(),
                    fingerprint,
                    severity,
                    path,
                });
            }
            continue;
        }

        let path = check.file.clone().unwrap_or_else(|| ".".to_string());
        let fingerprint = fnv1a_64_hex(&[&check.name, &path, &check.message]);
        issues.push(CqIssue {
            description: check.message.clone(),
            check_name: check.name.clone(),
            fingerprint,
            severity,
            path,
        });
    }

    if issues.is_empty() {
        return "[]\n".to_string();
    }

    let mut out = String::from("[\n");
    for (idx, issue) in issues.iter().enumerate() {
        let comma = if idx + 1 < issues.len() { "," } else { "" };
        let _ = writeln!(
            out,
            "  {{\"description\": \"{}\", \"check_name\": \"{}\", \"fingerprint\": \"{}\", \"severity\": \"{}\", \"location\": {{\"path\": \"{}\", \"lines\": {{\"begin\": 1}}}}}}{comma}",
            escape_json_string(&issue.description),
            escape_json_string(&issue.check_name),
            issue.fingerprint,
            issue.severity,
            escape_json_string(&issue.path)
        );
    }
    out.push_str("]\n");
    out
}

struct IdeDiagnostic {
    file: String,
    severity: &'static str,
    code: String,
    message: String,
    reclaimable_tokens: usize,
    related_files: Vec<String>,
}

/// Format evaluation findings as IDE-friendly JSON diagnostics (`mcp-budget.diagnostics.v1`).
pub fn format_diagnostics(eval: &BudgetEvaluation, strict: bool) -> String {
    let (_, warn_count, fail_count) = count_checks(eval);
    let overall_status = if fail_count > 0 || (strict && warn_count > 0) {
        "fail"
    } else if warn_count > 0 {
        "warn"
    } else {
        "pass"
    };

    let mut diags: Vec<IdeDiagnostic> = Vec::new();
    for check in &eval.checks {
        let severity = match check.status {
            CheckStatus::Pass => continue,
            CheckStatus::Fail => "error",
            CheckStatus::Warn => {
                if strict {
                    "error"
                } else {
                    "warning"
                }
            }
        };

        if check.name == "duplicate-rule-blocks" && !eval.duplicate_rule_blocks.is_empty() {
            for blk in &eval.duplicate_rule_blocks {
                for file in &blk.files {
                    let related_files: Vec<String> = blk
                        .files
                        .iter()
                        .filter(|f| *f != file)
                        .cloned()
                        .collect();
                    diags.push(IdeDiagnostic {
                        file: file.clone(),
                        severity,
                        code: "duplicate-rule-blocks".to_string(),
                        message: format!(
                            "Duplicate rule block (~{} wasted tokens): {}",
                            blk.wasted_tokens, blk.preview
                        ),
                        reclaimable_tokens: blk.wasted_tokens,
                        related_files,
                    });
                }
            }
            continue;
        }

        diags.push(IdeDiagnostic {
            file: check.file.clone().unwrap_or_else(|| ".".to_string()),
            severity,
            code: check.name.clone(),
            message: check.message.clone(),
            reclaimable_tokens: 0,
            related_files: Vec::new(),
        });
    }

    let mut out = String::new();
    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "  \"schema\": \"mcp-budget.diagnostics.v1\",");
    let _ = writeln!(
        out,
        "  \"version\": \"{}\",",
        escape_json_string(env!("CARGO_PKG_VERSION"))
    );
    let _ = writeln!(
        out,
        "  \"preset\": \"{}\",",
        escape_json_string(eval.preset.as_str())
    );
    let _ = writeln!(out, "  \"status\": \"{overall_status}\",");
    let _ = writeln!(out, "  \"total_tokens\": {},", eval.total_tokens);
    let _ = writeln!(
        out,
        "  \"reclaimable_tokens\": {},",
        eval.reclaimable_tokens
    );
    if diags.is_empty() {
        out.push_str("  \"diagnostics\": []\n}\n");
        return out;
    }
    out.push_str("  \"diagnostics\": [\n");
    for (idx, d) in diags.iter().enumerate() {
        let comma = if idx + 1 < diags.len() { "," } else { "" };
        let rel = d
            .related_files
            .iter()
            .map(|r| format!("\"{}\"", escape_json_string(r)))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "    {{\"file\": \"{}\", \"line\": 1, \"column\": 1, \"severity\": \"{}\", \"code\": \"{}\", \"source\": \"mcp-budget\", \"message\": \"{}\", \"reclaimable_tokens\": {}, \"related_files\": [{rel}]}}{comma}",
            escape_json_string(&d.file),
            d.severity,
            escape_json_string(&d.code),
            escape_json_string(&d.message),
            d.reclaimable_tokens
        );
    }
    out.push_str("  ]\n}\n");
    out
}
