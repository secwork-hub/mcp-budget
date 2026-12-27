//! Baseline snapshot serialization, parsing, and PR diff calculation.

use crate::budget::{BudgetEvaluation, CheckResult, CheckStatus};
use crate::json::{escape_json_string, parse_json, JsonValue};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

pub const BASELINE_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineSnapshot {
    pub version: u32,
    pub rules_tokens: usize,
    pub skills_tokens: usize,
    pub mcp_tokens: usize,
    pub other_tokens: usize,
    pub total_tokens: usize,
    pub mcp_server_count: usize,
    pub items: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffItem {
    pub path: String,
    pub baseline_tokens: usize,
    pub current_tokens: usize,
    pub delta: isize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineDiff {
    pub baseline_rules_tokens: usize,
    pub baseline_skills_tokens: usize,
    pub baseline_mcp_tokens: usize,
    pub baseline_other_tokens: usize,
    pub baseline_total_tokens: usize,
    pub baseline_mcp_server_count: usize,
    pub rules_delta: isize,
    pub skills_delta: isize,
    pub mcp_delta: isize,
    pub other_delta: isize,
    pub total_delta: isize,
    pub mcp_server_delta: isize,
    pub added: Vec<DiffItem>,
    pub removed: Vec<DiffItem>,
    pub changed: Vec<DiffItem>,
}

pub fn format_delta(delta: isize) -> String {
    format!("{delta:+}")
}

pub fn build_baseline_snapshot(eval: &BudgetEvaluation) -> BaselineSnapshot {
    let mut items = BTreeMap::new();
    for item in &eval.items {
        *items.entry(item.path.clone()).or_insert(0) += item.tokens;
    }

    BaselineSnapshot {
        version: BASELINE_VERSION,
        rules_tokens: eval.rules_tokens,
        skills_tokens: eval.skills_tokens,
        mcp_tokens: eval.mcp_tokens,
        other_tokens: eval.other_tokens,
        total_tokens: eval.total_tokens,
        mcp_server_count: eval.mcp_server_count,
        items,
    }
}

pub fn format_baseline_json(snapshot: &BaselineSnapshot) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    let _ = writeln!(out, "  \"version\": {},", snapshot.version);
    let _ = writeln!(out, "  \"rules_tokens\": {},", snapshot.rules_tokens);
    let _ = writeln!(out, "  \"skills_tokens\": {},", snapshot.skills_tokens);
    let _ = writeln!(out, "  \"mcp_tokens\": {},", snapshot.mcp_tokens);
    let _ = writeln!(out, "  \"other_tokens\": {},", snapshot.other_tokens);
    let _ = writeln!(out, "  \"total_tokens\": {},", snapshot.total_tokens);
    let _ = writeln!(out, "  \"mcp_server_count\": {},", snapshot.mcp_server_count);

    if snapshot.items.is_empty() {
        out.push_str("  \"items\": {}\n");
    } else {
        out.push_str("  \"items\": {\n");
        let total = snapshot.items.len();
        for (idx, (path, tokens)) in snapshot.items.iter().enumerate() {
            let comma = if idx + 1 == total { "" } else { "," };
            let _ = writeln!(
                out,
                "    \"{}\": {tokens}{comma}",
                escape_json_string(path)
            );
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n");
    out
}

pub fn write_baseline(path: &Path, eval: &BudgetEvaluation) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create baseline directory '{}': {e}",
                    parent.display()
                )
            })?;
        }
    }
    let snapshot = build_baseline_snapshot(eval);
    let json = format_baseline_json(&snapshot);
    fs::write(path, json)
        .map_err(|e| format!("failed to write baseline '{}': {e}", path.display()))
}

fn require_usize(obj: &JsonValue, key: &str) -> Result<usize, String> {
    let val = obj
        .get(key)
        .ok_or_else(|| format!("baseline JSON missing required field '{key}'"))?;
    val.as_usize()
        .ok_or_else(|| format!("baseline JSON field '{key}' must be a non-negative integer"))
}

pub fn parse_baseline(content: &str) -> Result<BaselineSnapshot, String> {
    let root = parse_json(content).map_err(|e| format!("invalid baseline JSON: {e}"))?;
    if root.as_object().is_none() {
        return Err("baseline JSON root must be an object".to_string());
    }

    let version_usize = require_usize(&root, "version")?;
    let version = u32::try_from(version_usize)
        .map_err(|_| format!("unsupported baseline version {version_usize}"))?;
    if version != BASELINE_VERSION {
        return Err(format!(
            "unsupported baseline version {version} (expected {BASELINE_VERSION})"
        ));
    }

    let rules_tokens = require_usize(&root, "rules_tokens")?;
    let skills_tokens = require_usize(&root, "skills_tokens")?;
    let mcp_tokens = require_usize(&root, "mcp_tokens")?;
    let other_tokens = require_usize(&root, "other_tokens")?;
    let total_tokens = require_usize(&root, "total_tokens")?;
    let mcp_server_count = require_usize(&root, "mcp_server_count")?;

    let items_val = root
        .get("items")
        .ok_or_else(|| "baseline JSON missing required field 'items'".to_string())?;
    let items_obj = items_val
        .as_object()
        .ok_or_else(|| "baseline JSON field 'items' must be an object".to_string())?;

    let mut items = BTreeMap::new();
    for (k, v) in items_obj {
        let tok = v
            .as_usize()
            .ok_or_else(|| format!("baseline item '{k}' must be a non-negative integer"))?;
        items.insert(k.clone(), tok);
    }

    Ok(BaselineSnapshot {
        version,
        rules_tokens,
        skills_tokens,
        mcp_tokens,
        other_tokens,
        total_tokens,
        mcp_server_count,
        items,
    })
}

pub fn read_baseline(path: &Path) -> Result<BaselineSnapshot, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read baseline '{}': {e}", path.display()))?;
    parse_baseline(&content)
}

fn calc_delta(current: usize, baseline: usize) -> isize {
    current as isize - baseline as isize
}

fn sort_diff_items(items: &mut [DiffItem]) {
    items.sort_by(|a, b| b.delta.cmp(&a.delta).then_with(|| a.path.cmp(&b.path)));
}

pub fn compute_baseline_diff(baseline: &BaselineSnapshot, eval: &BudgetEvaluation) -> BaselineDiff {
    let mut current_items = BTreeMap::new();
    for item in &eval.items {
        *current_items.entry(item.path.clone()).or_insert(0) += item.tokens;
    }

    let mut all_paths = BTreeSet::new();
    for k in baseline.items.keys() {
        all_paths.insert(k.clone());
    }
    for k in current_items.keys() {
        all_paths.insert(k.clone());
    }

    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();

    for path in all_paths {
        let base_tok = baseline.items.get(&path).copied();
        let curr_tok = current_items.get(&path).copied();
        match (base_tok, curr_tok) {
            (None, Some(curr)) => added.push(DiffItem {
                path,
                baseline_tokens: 0,
                current_tokens: curr,
                delta: curr as isize,
            }),
            (Some(base), None) => removed.push(DiffItem {
                path,
                baseline_tokens: base,
                current_tokens: 0,
                delta: -(base as isize),
            }),
            (Some(base), Some(curr)) if base != curr => changed.push(DiffItem {
                path,
                baseline_tokens: base,
                current_tokens: curr,
                delta: calc_delta(curr, base),
            }),
            _ => {}
        }
    }

    sort_diff_items(&mut added);
    sort_diff_items(&mut removed);
    sort_diff_items(&mut changed);

    BaselineDiff {
        baseline_rules_tokens: baseline.rules_tokens,
        baseline_skills_tokens: baseline.skills_tokens,
        baseline_mcp_tokens: baseline.mcp_tokens,
        baseline_other_tokens: baseline.other_tokens,
        baseline_total_tokens: baseline.total_tokens,
        baseline_mcp_server_count: baseline.mcp_server_count,
        rules_delta: calc_delta(eval.rules_tokens, baseline.rules_tokens),
        skills_delta: calc_delta(eval.skills_tokens, baseline.skills_tokens),
        mcp_delta: calc_delta(eval.mcp_tokens, baseline.mcp_tokens),
        other_delta: calc_delta(eval.other_tokens, baseline.other_tokens),
        total_delta: calc_delta(eval.total_tokens, baseline.total_tokens),
        mcp_server_delta: calc_delta(eval.mcp_server_count, baseline.mcp_server_count),
        added,
        removed,
        changed,
    }
}

pub fn apply_baseline_diff(
    eval: &mut BudgetEvaluation,
    diff: BaselineDiff,
    max_delta: Option<usize>,
) {
    if let Some(limit) = max_delta {
        let delta = diff.total_delta;
        let delta_str = format_delta(delta);
        if delta > limit as isize {
            eval.checks.push(CheckResult {
                name: "baseline-max-delta".to_string(),
                status: CheckStatus::Fail,
                message: format!("token delta {delta_str} exceeds --max-delta {limit}"),
                file: None,
            });
        } else {
            eval.checks.push(CheckResult {
                name: "baseline-max-delta".to_string(),
                status: CheckStatus::Pass,
                message: format!("token delta {delta_str} within --max-delta {limit}"),
                file: None,
            });
        }
    }
    eval.baseline_diff = Some(diff);
}
