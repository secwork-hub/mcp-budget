//! Filesystem scanner for AI agent rules, skills (`SKILL.md`), and MCP server configs.

use crate::json::{parse_json, JsonValue};
use crate::tokens::estimate_tokens;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "__pycache__",
    ".backups",
    "backups",
    "vendor",
    "third_party",
    "fixtures",
    ".next",
    ".nuxt",
    ".cache",
    "coverage",
];

const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "glpat-", "AIza", "xoxb-", "Bearer "];
const SKILL_CATALOG_OVERHEAD_TOKENS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    Rules,
    Skills,
    Mcp,
}

impl Category {
    pub fn as_str(&self) -> &'static str {
        match self {
            Category::Rules => "rules",
            Category::Skills => "skills",
            Category::Mcp => "mcp",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ScanOptions {
    pub tokens_per_mcp_server: usize,
    pub ignore_dirs: Vec<String>,
    pub include_nested_agents: bool,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            tokens_per_mcp_server: 800,
            ignore_dirs: Vec::new(),
            include_nested_agents: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FindingItem {
    pub category: Category,
    pub path: String,
    pub name: String,
    pub tokens: usize,
    pub body_tokens: usize,
    pub details: String,
}

/// Redacted finding for a potential hardcoded secret in MCP config `env`/`headers`.
/// Never stores the secret value itself.
#[derive(Debug, Clone)]
pub struct SecretFinding {
    pub path: String,
    pub key: String,
    pub prefix: String,
}

/// Cross-file duplicated rule paragraph detected across two or more rule files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateRuleBlock {
    pub preview: String,
    pub tokens: usize,
    pub files: Vec<String>,
    pub wasted_tokens: usize,
}

#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    pub items: Vec<FindingItem>,
    pub duplicate_skills: Vec<String>,
    pub duplicate_mcp_servers: Vec<String>,
    pub duplicate_rule_blocks: Vec<DuplicateRuleBlock>,
    pub reclaimable_tokens: usize,
    pub missing_skill_frontmatter: Vec<String>,
    pub secret_findings: Vec<SecretFinding>,
    pub mcp_server_count: usize,
}

pub fn scan_path(root: &Path, options: &ScanOptions) -> ScanReport {
    let mut report = ScanReport::default();
    let mut files = Vec::new();
    collect_files(root, root, &options.ignore_dirs, &mut files);
    files.sort();

    let mut seen_skills: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen_mcp: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut dup_skill_set = BTreeSet::new();
    let mut dup_mcp_set = BTreeSet::new();
    let mut rule_contents: Vec<(String, String)> = Vec::new();

    for path in files {
        let rel = normalize_rel(root, &path);
        if matches_ignore(&rel, &options.ignore_dirs) {
            continue;
        }
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        if !options.include_nested_agents
            && matches!(file_name, "AGENTS.md" | "CLAUDE.md" | "GEMINI.md")
            && is_nested_in_skills(&rel)
        {
            continue;
        }

        if is_rule_file(&rel, file_name) {
            if let Ok(content) = fs::read_to_string(&path) {
                let tokens = estimate_tokens(&content);
                rule_contents.push((rel.clone(), content.clone()));
                report.items.push(FindingItem {
                    category: Category::Rules,
                    path: rel,
                    name: file_name.to_string(),
                    tokens,
                    body_tokens: tokens,
                    details: format!("{} bytes", content.len()),
                });
            }
            continue;
        }

        if file_name == "SKILL.md" {
            if let Ok(content) = fs::read_to_string(&path) {
                let body_tokens = estimate_tokens(&content);
                let (name_opt, desc_opt) = parse_skill_frontmatter(&content);
                let (catalog_tokens, skill_name, details) = match (&name_opt, &desc_opt) {
                    (Some(name), Some(desc)) if !name.is_empty() && !desc.is_empty() => {
                        let cat = estimate_tokens(name)
                            + estimate_tokens(desc)
                            + SKILL_CATALOG_OVERHEAD_TOKENS;
                        (cat, name.clone(), "frontmatter ok".to_string())
                    }
                    _ => {
                        report.missing_skill_frontmatter.push(rel.clone());
                        let fallback_name = name_opt
                            .clone()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| {
                                path.parent()
                                    .and_then(|p| p.file_name())
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("unknown")
                                    .to_string()
                            });
                        let cat = body_tokens.min(120);
                        (
                            cat,
                            fallback_name,
                            "missing frontmatter (name/description)".to_string(),
                        )
                    }
                };

                let entries = seen_skills.entry(skill_name.clone()).or_default();
                if !entries.is_empty() {
                    dup_skill_set.insert(skill_name.clone());
                }
                entries.push(rel.clone());

                report.items.push(FindingItem {
                    category: Category::Skills,
                    path: rel,
                    name: skill_name,
                    tokens: catalog_tokens,
                    body_tokens,
                    details,
                });
            }
            continue;
        }

        if is_mcp_config(&rel, file_name) {
            if let Ok(content) = fs::read_to_string(&path) {
                scan_mcp_config(
                    &content,
                    &path,
                    &rel,
                    options,
                    &mut report,
                    &mut seen_mcp,
                    &mut dup_mcp_set,
                );
            }
        }
    }

    report.duplicate_skills = dup_skill_set.into_iter().collect();
    report.duplicate_mcp_servers = dup_mcp_set.into_iter().collect();
    let (dup_blocks, reclaimable) = detect_duplicate_rule_blocks(&rule_contents);
    report.duplicate_rule_blocks = dup_blocks;
    report.reclaimable_tokens = reclaimable;
    report
}

fn strip_yaml_frontmatter(content: &str) -> &str {
    let norm = content.strip_prefix('\u{feff}').unwrap_or(content);
    let Some(after_open) = norm
        .strip_prefix("---\r\n")
        .or_else(|| norm.strip_prefix("---\n"))
    else {
        return norm;
    };
    if let Some(pos) = after_open.find("\n---\n") {
        return &after_open[pos + 5..];
    }
    if let Some(pos) = after_open.find("\r\n---\r\n") {
        return &after_open[pos + 7..];
    }
    norm
}

fn normalize_paragraph(block: &str) -> String {
    block.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

/// Detect paragraphs (>=48 chars and >=12 tokens) duplicated across >=2 rule files.
pub fn detect_duplicate_rule_blocks(rule_files: &[(String, String)]) -> (Vec<DuplicateRuleBlock>, usize) {
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (rel, content) in rule_files {
        let body = strip_yaml_frontmatter(content).replace("\r\n", "\n");
        for raw_block in body.split("\n\n") {
            let norm = normalize_paragraph(raw_block);
            if norm.chars().count() < 48 {
                continue;
            }
            let tokens = estimate_tokens(&norm);
            if tokens < 12 {
                continue;
            }
            seen.entry(norm).or_default().insert(rel.clone());
        }
    }

    let mut blocks = Vec::new();
    let mut total_wasted = 0usize;
    for (text, files_set) in seen {
        if files_set.len() < 2 {
            continue;
        }
        let tokens = estimate_tokens(&text);
        let wasted_tokens = tokens * (files_set.len() - 1);
        total_wasted += wasted_tokens;
        blocks.push(DuplicateRuleBlock {
            preview: truncate_preview(&text, 96),
            tokens,
            files: files_set.into_iter().collect(),
            wasted_tokens,
        });
    }
    blocks.sort_by(|a, b| {
        b.wasted_tokens
            .cmp(&a.wasted_tokens)
            .then_with(|| b.tokens.cmp(&a.tokens))
            .then_with(|| a.preview.cmp(&b.preview))
    });
    (blocks, total_wasted)
}

fn collect_files(root: &Path, dir: &Path, ignore_dirs: &[String], out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if path.is_dir() {
            if SKIP_DIRS.contains(&name.as_ref()) {
                continue;
            }
            let rel = normalize_rel(root, &path);
            if matches_ignore_dir(&name, &rel, ignore_dirs) {
                continue;
            }
            collect_files(root, &path, ignore_dirs, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn matches_ignore_dir(dir_name: &str, rel: &str, ignore_dirs: &[String]) -> bool {
    ignore_dirs.iter().any(|raw| {
        let pat = raw.trim().trim_matches('/');
        !pat.is_empty() && (dir_name == pat || rel == pat || rel.contains(pat))
    })
}

fn matches_ignore(rel: &str, ignore_dirs: &[String]) -> bool {
    ignore_dirs.iter().any(|raw| {
        let pat = raw.trim().trim_matches('/');
        !pat.is_empty() && rel.contains(pat)
    })
}

fn is_nested_in_skills(rel: &str) -> bool {
    rel.starts_with("skills/") || rel.contains("/skills/")
}

fn normalize_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_rule_file(rel: &str, file_name: &str) -> bool {
    if matches!(
        file_name,
        "AGENTS.md" | "CLAUDE.md" | "GEMINI.md" | ".cursorrules"
    ) {
        return true;
    }
    if (rel.starts_with(".cursor/rules/") || rel.contains("/.cursor/rules/"))
        && (rel.ends_with(".md") || rel.ends_with(".mdc"))
    {
        return true;
    }
    if (rel.starts_with(".gemini/") || rel.contains("/.gemini/"))
        && rel.contains("/rules/")
        && rel.ends_with(".md")
    {
        return true;
    }
    if (rel.starts_with(".claude/rules/") || rel.contains("/.claude/rules/"))
        && rel.ends_with(".md")
    {
        return true;
    }
    (rel.starts_with("rules/") || rel.contains("/rules/")) && rel.ends_with(".md")
}

fn is_mcp_config(rel: &str, file_name: &str) -> bool {
    if matches!(
        file_name,
        "mcp.json" | ".mcp.json" | "mcp_config.json" | "claude_desktop_config.json"
    ) {
        return true;
    }
    if rel == ".cursor/mcp.json" || rel.ends_with("/.cursor/mcp.json") {
        return true;
    }
    (rel.starts_with(".gemini/") || rel.contains("/.gemini/"))
        && rel.ends_with("/mcp_config.json")
}

fn parse_skill_frontmatter(content: &str) -> (Option<String>, Option<String>) {
    let trimmed = content.trim_start_matches('\u{feff}');
    let mut lines = trimmed.lines();
    match lines.next() {
        Some(line) if line.trim() == "---" => {}
        _ => return (None, None),
    }

    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut in_desc_block = false;
    let mut desc_lines: Vec<String> = Vec::new();
    let mut closed = false;

    for line in lines {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if in_desc_block {
            if line.starts_with(' ') || line.starts_with('\t') {
                desc_lines.push(line.trim().to_string());
                continue;
            }
            if line.trim().is_empty() {
                continue;
            }
            in_desc_block = false;
            description = Some(desc_lines.join(" "));
            desc_lines.clear();
        }
        if let Some(rest) = line.strip_prefix("name:") {
            let val = strip_yaml_quotes(rest.trim());
            if !val.is_empty() {
                name = Some(val);
            }
        } else if let Some(rest) = line.strip_prefix("description:") {
            let trimmed_rest = rest.trim();
            if matches!(trimmed_rest, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
                in_desc_block = true;
                desc_lines.clear();
            } else {
                let val = strip_yaml_quotes(trimmed_rest);
                if !val.is_empty() {
                    description = Some(val);
                }
            }
        }
    }

    if in_desc_block && !desc_lines.is_empty() {
        description = Some(desc_lines.join(" "));
    }
    if !closed {
        return (None, None);
    }
    (name, description)
}

fn strip_yaml_quotes(s: &str) -> String {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn scan_mcp_config(
    content: &str,
    abs_path: &Path,
    rel: &str,
    options: &ScanOptions,
    report: &mut ScanReport,
    seen_mcp: &mut BTreeMap<String, Vec<String>>,
    dup_mcp_set: &mut BTreeSet<String>,
) {
    let parsed = match parse_json(content) {
        Ok(v) => v,
        Err(_) => return,
    };
    let servers = match parsed.get("mcpServers").and_then(JsonValue::as_object) {
        Some(obj) => obj,
        None => return,
    };
    let config_dir = abs_path.parent().unwrap_or_else(|| Path::new("."));

    for (server_name, server_cfg) in servers {
        report.mcp_server_count += 1;

        let entries = seen_mcp.entry(server_name.clone()).or_default();
        if !entries.is_empty() {
            dup_mcp_set.insert(server_name.clone());
        }
        entries.push(rel.to_string());

        let (tokens, details) = match nearby_schema_tokens(config_dir, server_name) {
            Some((schema_tokens, file_count)) => {
                (schema_tokens, format!("{file_count} schema file(s)"))
            }
            None => (
                options.tokens_per_mcp_server,
                format!("estimated ({}/server)", options.tokens_per_mcp_server),
            ),
        };

        report.items.push(FindingItem {
            category: Category::Mcp,
            path: rel.to_string(),
            name: server_name.clone(),
            tokens,
            body_tokens: tokens,
            details,
        });

        for section in ["env", "headers"] {
            if let Some(map) = server_cfg.get(section).and_then(JsonValue::as_object) {
                for (key, val) in map {
                    if let Some(s) = val.as_str() {
                        if let Some(prefix) = detect_secret_prefix(s) {
                            report.secret_findings.push(SecretFinding {
                                path: rel.to_string(),
                                key: format!("{server_name}.{section}.{key}"),
                                prefix: prefix.to_string(),
                            });
                        }
                    }
                }
            }
        }
    }
}

fn nearby_schema_tokens(config_dir: &Path, server_name: &str) -> Option<(usize, usize)> {
    let candidates = [
        config_dir.join("mcp").join(server_name),
        config_dir.join("..").join("mcp").join(server_name),
    ];
    for dir in candidates {
        if !dir.is_dir() {
            continue;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut total = 0usize;
        let mut count = 0usize;
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() && p.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(text) = fs::read_to_string(&p) {
                    total += estimate_tokens(&text);
                    count += 1;
                }
            }
        }
        if count > 0 {
            return Some((total, count));
        }
    }
    None
}

fn detect_secret_prefix(value: &str) -> Option<&'static str> {
    let trimmed = value.trim();
    SECRET_PREFIXES
        .iter()
        .copied()
        .find(|prefix| trimmed.starts_with(prefix) && trimmed.len() > prefix.len())
}
