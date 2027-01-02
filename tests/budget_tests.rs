use mcp_budget::{
    estimate_tokens, evaluate_budget, format_github, format_html, format_json, format_markdown, format_markdown_summary, format_text,
    format_text_summary,
    parse_json, scan_path, BudgetOverrides, Category, CheckStatus, JsonValue, Preset, ScanOptions,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "mcp_budget_test_{label}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { path: dir }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(full, content).expect("write test file");
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_mcp-budget")
}

#[test]
fn test_estimate_tokens_empty_and_english() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("   \n\t  "), 0);
    let en = estimate_tokens("Hello world, this is a simple English sentence.");
    assert!((8..=16).contains(&en), "unexpected EN tokens: {en}");
}

#[test]
fn test_estimate_tokens_cyrillic() {
    let ru = estimate_tokens("Привет мир это тестовая строка для подсчёта токенов");
    assert!(ru >= 12, "expected Cyrillic to be >=12 tokens, got {ru}");
}

#[test]
fn test_estimate_tokens_cjk() {
    let cjk = estimate_tokens("你好世界");
    // 4 CJK chars * 1.5 = 6 tokens
    assert_eq!(cjk, 6);
    let mixed = estimate_tokens("hello 日本語");
    assert!(mixed >= 6, "expected mixed EN+CJK >= 6, got {mixed}");
}

#[test]
fn test_estimate_tokens_json_structure() {
    let json = r#"{"mcpServers":{"demo":{"command":"npx","args":["-y","server"]}}}"#;
    let tok = estimate_tokens(json);
    assert!(tok >= 25, "expected dense JSON >= 25 tokens, got {tok}");
}

#[test]
fn test_json_parser_full_roundtrip() {
    let input = r#"{
        "str": "hello\n\"world\"\u0041",
        "num": -42.5e1,
        "flag": true,
        "off": false,
        "empty": null,
        "arr": [1, 2, {"nested": "ok"}]
    }"#;
    let val = parse_json(input).expect("valid JSON");
    assert_eq!(val.get("str").and_then(JsonValue::as_str), Some("hello\n\"world\"A"));
    assert_eq!(val.get("flag"), Some(&JsonValue::Bool(true)));
    assert_eq!(val.get("off"), Some(&JsonValue::Bool(false)));
    assert_eq!(val.get("empty"), Some(&JsonValue::Null));
    match val.get("num") {
        Some(JsonValue::Number(n)) => assert!((*n - (-425.0)).abs() < 1e-9),
        other => panic!("expected number, got {other:?}"),
    }
    assert!(parse_json("{bad}").is_err());
    assert!(parse_json(r#"{"a":1} trailing"#).is_err());
}

#[test]
fn test_rules_discovery_and_skip_dirs() {
    let tmp = TempDir::new("rules");
    tmp.write("AGENTS.md", "Always write clean Rust code.");
    tmp.write("CLAUDE.md", "Keep functions concise.");
    tmp.write("GEMINI.md", "Follow repository conventions.");
    tmp.write(".cursorrules", "Use strict linting.");
    tmp.write(".cursor/rules/rust.mdc", "Prefer Result over unwrap.");
    tmp.write(".gemini/proj/rules/style.md", "No unused code.");
    tmp.write(".claude/rules/testing.md", "Test edge cases.");
    tmp.write("rules/general.md", "Be clear and direct.");
    // Skipped dirs
    tmp.write("node_modules/pkg/AGENTS.md", "Should be skipped.");
    tmp.write("target/debug/CLAUDE.md", "Should be skipped.");
    tmp.write(".git/GEMINI.md", "Should be skipped.");

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let rules: Vec<_> = report
        .items
        .iter()
        .filter(|i| i.category == Category::Rules)
        .collect();
    assert_eq!(rules.len(), 8, "expected 8 rule files, got {rules:?}");
}

#[test]
fn test_skill_frontmatter_catalog_vs_body_tokens() {
    let tmp = TempDir::new("skills");
    let body = "instruction ".repeat(200);
    tmp.write(
        "skills/deploy/SKILL.md",
        &format!(
            "---\nname: deploy-app\ndescription: Deploy applications safely.\n---\n# Deploy\n{body}"
        ),
    );

    let report = scan_path(tmp.path(), &ScanOptions::default());
    assert_eq!(report.items.len(), 1);
    assert!(report.missing_skill_frontmatter.is_empty());
    let skill = &report.items[0];
    assert_eq!(skill.category, Category::Skills);
    assert_eq!(skill.name, "deploy-app");
    assert!(
        skill.tokens < skill.body_tokens,
        "catalog tokens ({}) should be smaller than body tokens ({})",
        skill.tokens,
        skill.body_tokens
    );
}

#[test]
fn test_skill_missing_frontmatter_and_duplicates() {
    let tmp = TempDir::new("skill_dups");
    tmp.write(
        "a/SKILL.md",
        "---\nname: alpha\ndescription: First alpha skill.\n---\nbody a",
    );
    tmp.write(
        "b/SKILL.md",
        "---\nname: alpha\ndescription: Second alpha skill.\n---\nbody b",
    );
    tmp.write("c/SKILL.md", "# No frontmatter here\nJust text.");

    let report = scan_path(tmp.path(), &ScanOptions::default());
    assert_eq!(report.duplicate_skills, vec!["alpha".to_string()]);
    assert_eq!(report.missing_skill_frontmatter, vec!["c/SKILL.md".to_string()]);
}

#[test]
fn test_mcp_server_count_and_duplicates() {
    let tmp = TempDir::new("mcp_dups");
    tmp.write(
        "mcp.json",
        r#"{"mcpServers":{"github":{},"filesystem":{}}}"#,
    );
    tmp.write(
        ".cursor/mcp.json",
        r#"{"mcpServers":{"github":{},"slack":{}}}"#,
    );

    let report = scan_path(
        tmp.path(),
        &ScanOptions {
            tokens_per_mcp_server: 500,
            ..ScanOptions::default()
        },
    );
    assert_eq!(report.mcp_server_count, 4);
    assert_eq!(report.duplicate_mcp_servers, vec!["github".to_string()]);
    let mcp_total: usize = report
        .items
        .iter()
        .filter(|i| i.category == Category::Mcp)
        .map(|i| i.tokens)
        .sum();
    assert_eq!(mcp_total, 2000);
}

#[test]
fn test_mcp_nearby_schema_tokens() {
    let tmp = TempDir::new("mcp_schema");
    tmp.write("mcp.json", r#"{"mcpServers":{"docs":{}}}"#);
    tmp.write(
        "mcp/docs/search.json",
        r#"{"name":"search","description":"Search documentation by keyword","inputSchema":{"type":"object"}}"#,
    );

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let docs = report.items.iter().find(|i| i.name == "docs").expect("docs server");
    assert_ne!(docs.tokens, 800, "should use schema tokens instead of default 800");
    assert!(docs.details.contains("schema file"));
}

#[test]
fn test_secret_detection_and_strict_redaction_all_formats() {
    let tmp = TempDir::new("secrets");
    let fake_sk = "sk-THIS_SECRET_MUST_NEVER_APPEAR_99887766";
    let fake_ghp = "ghp_ANOTHER_HIDDEN_TOKEN_11223344";
    tmp.write(
        "mcp.json",
        &format!(
            r#"{{
                "mcpServers": {{
                    "openai": {{"env": {{"OPENAI_API_KEY": "{fake_sk}"}}}},
                    "gh": {{"headers": {{"Authorization": "Bearer {fake_ghp}"}}}}
                }}
            }}"#
        ),
    );

    let report = scan_path(tmp.path(), &ScanOptions::default());
    assert_eq!(report.secret_findings.len(), 2);

    let eval = evaluate_budget(&report, Preset::Antigravity, &BudgetOverrides::default());
    assert!(eval.has_fail());
    assert_eq!(eval.exit_code(false), 1);

    let text = format_text(&eval, false, 10);
    let json = format_json(&eval, false, 10);
    let md = format_markdown(&eval, false, 10);
    let gha = format_github(&eval, false);

    for (name, out) in [
        ("text", &text),
        ("json", &json),
        ("markdown", &md),
        ("github", &gha),
    ] {
        assert!(!out.contains(fake_sk), "secret leaked in {name} output!");
        assert!(!out.contains(fake_ghp), "bearer token leaked in {name} output!");
    }

    assert!(json.contains("\"prefix\": \"sk-\""));
    assert!(json.contains("\"prefix\": \"Bearer \""));
    assert!(gha.contains("::error file=mcp.json,title=mcp-budget%3Aplaintext-secret::"));
    // Verify JSON output is valid parseable JSON
    assert!(parse_json(&json).is_ok(), "format_json produced invalid JSON:\n{json}");
}

#[test]
fn test_all_three_presets_defaults() {
    assert_eq!(Preset::Antigravity.defaults(), (20_000, 20_000));
    assert_eq!(Preset::ClaudeCode.defaults(), (15_000, 30_000));
    assert_eq!(Preset::Cursor.defaults(), (12_000, 25_000));

    let tmp = TempDir::new("presets");
    tmp.write("AGENTS.md", "Simple rule.");
    let report = scan_path(tmp.path(), &ScanOptions::default());

    for preset in [Preset::Antigravity, Preset::ClaudeCode, Preset::Cursor] {
        let eval = evaluate_budget(&report, preset, &BudgetOverrides::default());
        let (exp_r, exp_o) = preset.defaults();
        assert_eq!(eval.max_rules, exp_r);
        assert_eq!(eval.max_other, exp_o);
        assert_eq!(eval.exit_code(false), 0);
    }
}

#[test]
fn test_strict_mode_fails_on_warning() {
    let tmp = TempDir::new("strict");
    tmp.write("skills/orphan/SKILL.md", "No frontmatter at all.");

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let eval = evaluate_budget(&report, Preset::Antigravity, &BudgetOverrides::default());
    assert!(eval.has_warn());
    assert!(!eval.has_fail());
    assert_eq!(eval.exit_code(false), 0);
    assert_eq!(eval.exit_code(true), 1);
    assert_eq!(eval.overall_status(false), "warn");
    assert_eq!(eval.overall_status(true), "fail");
}

#[test]
fn test_max_total_and_max_file_caps() {
    let tmp = TempDir::new("caps");
    tmp.write("AGENTS.md", &"word ".repeat(50));
    let report = scan_path(tmp.path(), &ScanOptions::default());
    let overrides = BudgetOverrides {
        max_total: Some(10),
        max_file: Some(10),
        ..BudgetOverrides::default()
    };
    let eval = evaluate_budget(&report, Preset::Antigravity, &overrides);
    assert!(eval.checks.iter().any(|c| c.name == "total-budget" && c.status == CheckStatus::Fail));
    assert!(eval.checks.iter().any(|c| c.name == "max-file" && c.status == CheckStatus::Fail));
    assert_eq!(eval.exit_code(false), 1);
}

#[test]
fn test_format_github_escaping_and_markdown_tables() {
    let tmp = TempDir::new("formats");
    tmp.write("AGENTS.md", "Short rule.");
    let report = scan_path(tmp.path(), &ScanOptions::default());
    let eval = evaluate_budget(&report, Preset::Cursor, &BudgetOverrides::default());

    let md = format_markdown(&eval, false, 5);
    assert!(md.contains("| Category | Tokens | Budget | Utilization |"));
    assert!(md.contains("| Rules |"));
    assert!(md.contains("`cursor`"));

    let gha = format_github(&eval, false);
    assert!(gha.contains("::notice title=mcp-budget%3Arules-budget::"));
    assert!(gha.contains("::notice title=mcp-budget%3Aother-budget::"));
}

#[test]
fn test_cli_version_flag() {
    let output = Command::new(bin_path())
        .arg("--version")
        .output()
        .expect("run mcp-budget --version");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), "mcp-budget 1.1.0");
}

#[test]
fn test_cli_strict_exit_code_and_invalid_flag() {
    let tmp = TempDir::new("cli_exit");
    tmp.write("skills/nofm/SKILL.md", "Plain markdown without frontmatter.");

    let ok_out = Command::new(bin_path())
        .arg(tmp.path())
        .output()
        .expect("run without strict");
    assert_eq!(ok_out.status.code(), Some(0));

    let strict_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--strict")
        .output()
        .expect("run with strict");
    assert_eq!(strict_out.status.code(), Some(1));

    let bad_out = Command::new(bin_path())
        .arg("--preset")
        .arg("nonexistent")
        .output()
        .expect("run with invalid preset");
    assert_eq!(bad_out.status.code(), Some(2));
}

#[test]
fn test_expanded_default_skip_dirs() {
    let tmp = TempDir::new("expanded_skips");
    tmp.write("AGENTS.md", "Keep this root rule.");
    for dir in [
        ".backups",
        "backups",
        "vendor",
        "third_party",
        "fixtures",
        ".next",
        ".nuxt",
        ".cache",
        "coverage",
    ] {
        tmp.write(&format!("{dir}/AGENTS.md"), "Should be skipped by default.");
    }

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let rules: Vec<_> = report
        .items
        .iter()
        .filter(|i| i.category == Category::Rules)
        .collect();
    assert_eq!(rules.len(), 1, "expected only root AGENTS.md, got {rules:?}");
    assert_eq!(rules[0].path, "AGENTS.md");
}

#[test]
fn test_ignore_dirs_filtering_and_cli_repeatable() {
    let tmp = TempDir::new("ignore_flag");
    tmp.write("AGENTS.md", "Keep me.");
    tmp.write("tools/AGENTS.md", "Ignore tools.");
    tmp.write(".hermes/rules/note.md", "Ignore .hermes.");
    tmp.write("packages/legacy/CLAUDE.md", "Ignore legacy substr.");

    let opts = ScanOptions {
        ignore_dirs: vec![
            "tools".to_string(),
            ".hermes".to_string(),
            "legacy".to_string(),
        ],
        ..ScanOptions::default()
    };
    let report = scan_path(tmp.path(), &opts);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].path, "AGENTS.md");

    let cli_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--ignore")
        .arg("tools")
        .arg("--ignore")
        .arg(".hermes")
        .arg("--ignore")
        .arg("legacy")
        .arg("--format")
        .arg("json")
        .output()
        .expect("run mcp-budget with repeatable --ignore");
    assert!(cli_out.status.success());
    let stdout = String::from_utf8_lossy(&cli_out.stdout);
    assert!(stdout.contains("AGENTS.md"));
    assert!(!stdout.contains("tools/AGENTS.md"));
    assert!(!stdout.contains(".hermes/rules/note.md"));
    assert!(!stdout.contains("packages/legacy/CLAUDE.md"));
}

#[test]
fn test_nested_skills_agents_skipped_by_default_and_included_with_flag() {
    let tmp = TempDir::new("nested_agents");
    tmp.write("AGENTS.md", "Root rule.");
    tmp.write("rules/extra.md", "Rule dir rule.");
    tmp.write("skills/alpha/AGENTS.md", "Nested agents in skills.");
    tmp.write("skills/beta/CLAUDE.md", "Nested claude in skills.");
    tmp.write("pkg/skills/gamma/GEMINI.md", "Nested gemini in pkg/skills.");
    tmp.write(
        "skills/alpha/SKILL.md",
        "---\nname: alpha\ndescription: Alpha skill.\n---\nbody",
    );

    let default_report = scan_path(tmp.path(), &ScanOptions::default());
    let default_rules: Vec<_> = default_report
        .items
        .iter()
        .filter(|i| i.category == Category::Rules)
        .map(|i| i.path.as_str())
        .collect();
    assert_eq!(default_rules, vec!["AGENTS.md", "rules/extra.md"]);
    assert!(default_report
        .items
        .iter()
        .any(|i| i.category == Category::Skills && i.name == "alpha"));

    let included_report = scan_path(
        tmp.path(),
        &ScanOptions {
            include_nested_agents: true,
            ..ScanOptions::default()
        },
    );
    let included_rules: Vec<_> = included_report
        .items
        .iter()
        .filter(|i| i.category == Category::Rules)
        .collect();
    assert_eq!(included_rules.len(), 5);

    let cli_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--include-nested-agents")
        .arg("--format")
        .arg("json")
        .output()
        .expect("run mcp-budget with --include-nested-agents");
    assert!(cli_out.status.success());
    let stdout = String::from_utf8_lossy(&cli_out.stdout);
    assert!(stdout.contains("skills/alpha/AGENTS.md"));
}

#[test]
fn test_format_html_structure_escaping_and_secret_redaction() {
    let tmp = TempDir::new("html_format");
    let fake_secret = "sk-HTML_DASHBOARD_SECRET_NEVER_SHOW_123456";
    tmp.write("AGENTS.md", "Short rule.");
    tmp.write(
        "skills/xss/SKILL.md",
        "---\nname: \"<img src=x onerror='alert(1)'> & \\\"test\\\"\"\ndescription: Escaped skill.\n---\nbody",
    );
    tmp.write(
        "mcp.json",
        &format!(r#"{{"mcpServers":{{"svc":{{"env":{{"API_KEY":"{fake_secret}"}}}}}}}}"#),
    );

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let eval = evaluate_budget(&report, Preset::Antigravity, &BudgetOverrides::default());
    let html = format_html(&eval, false, 10);

    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("--bg:#0d1117"));
    assert!(html.contains("badge-fail"));
    assert!(html.contains("FAIL"));
    assert!(html.contains("class=\"bar\""));
    assert!(html.contains("Top Context Consumers"));
    assert!(html.contains("Check Diagnostics"));
    assert!(!html.to_ascii_lowercase().contains("<script"));
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
    assert!(!html.contains("<img src=x"));
    assert!(html.contains("&lt;img src=x onerror=&#39;alert(1)&#39;&gt; &amp;"));
    assert!(!html.contains(fake_secret), "secret leaked in HTML output!");
    assert!(html.contains("sk-"));
}

#[test]
fn test_summary_only_text_and_markdown_and_cli() {
    let tmp = TempDir::new("summary_only");
    tmp.write("AGENTS.md", "Root rule.");
    tmp.write("skills/one/SKILL.md", "No frontmatter one.");
    tmp.write("skills/two/SKILL.md", "No frontmatter two.");

    let report = scan_path(tmp.path(), &ScanOptions::default());
    let eval = evaluate_budget(&report, Preset::Antigravity, &BudgetOverrides::default());

    let text_sum = format_text_summary(&eval, false, 5);
    assert!(text_sum.contains("Rules:"));
    assert!(text_sum.contains("Other:"));
    assert!(text_sum.contains("Top items:"));
    assert!(text_sum.contains("Checks summary:"));
    assert!(!text_sum.contains("missing frontmatter"));

    let md_sum = format_markdown_summary(&eval, false, 5);
    assert!(md_sum.contains("| Category | Tokens | Budget | Utilization |"));
    assert!(md_sum.contains("### Checks Summary"));
    assert!(!md_sum.contains("| Status | Check | Details |"));

    let cli_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--format")
        .arg("markdown")
        .arg("--summary-only")
        .output()
        .expect("run mcp-budget --summary-only");
    assert!(cli_out.status.success());
    let stdout = String::from_utf8_lossy(&cli_out.stdout);
    assert!(stdout.contains("### Checks Summary"));
    assert!(!stdout.contains("| Status | Check | Details |"));
}

#[test]
fn test_cli_html_format_and_secret_exit_code() {
    let tmp = TempDir::new("cli_html");
    tmp.write("AGENTS.md", "Clean rule.");

    let out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--format")
        .arg("html")
        .output()
        .expect("run mcp-budget --format html");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("<!doctype html>"));
    assert!(stdout.contains("PASS"));
    assert!(!stdout.to_ascii_lowercase().contains("<script"));
}

#[test]
fn test_baseline_write_and_parse_roundtrip() {
    let tmp = TempDir::new("baseline_roundtrip");
    tmp.write("AGENTS.md", "Keep responses concise and grounded.");
    tmp.write(
        "skills/demo/SKILL.md",
        "---\nname: demo\ndescription: Demo skill\n---\nBody text here.",
    );
    tmp.write(
        "mcp.json",
        r#"{"mcpServers":{"alpha":{"command":"node","args":["a.js"]}}}"#,
    );

    let baseline_path = tmp.path().join("baseline.json");
    let write_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--write-baseline")
        .arg(&baseline_path)
        .output()
        .expect("run --write-baseline");
    assert!(write_out.status.success());
    assert!(baseline_path.exists());

    let raw = std::fs::read_to_string(&baseline_path).expect("read baseline json");
    let parsed = mcp_budget::parse_baseline(&raw).expect("parse baseline json");
    assert_eq!(parsed.version, 1);
    assert_eq!(parsed.mcp_server_count, 1);
    assert_eq!(parsed.total_tokens, parsed.rules_tokens + parsed.other_tokens);
    assert!(!parsed.items.is_empty());

    let diff_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--baseline")
        .arg(&baseline_path)
        .arg("--format")
        .arg("json")
        .output()
        .expect("run --baseline");
    assert!(diff_out.status.success());
    let stdout = String::from_utf8_lossy(&diff_out.stdout);
    let json = parse_json(&stdout).expect("valid json output");
    let diff = json.get("baseline_diff").expect("baseline_diff present");
    assert_eq!(diff.get("total_delta").and_then(|v| v.as_f64()), Some(0.0));
}

#[test]
fn test_baseline_diff_positive_negative_and_zero_deltas() {
    let tmp = TempDir::new("baseline_deltas");
    tmp.write("AGENTS.md", "alpha beta gamma delta epsilon");

    let base_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let snap = mcp_budget::build_baseline_snapshot(&base_eval);

    // Zero delta
    let zero_diff = mcp_budget::compute_baseline_diff(&snap, &base_eval);
    assert_eq!(zero_diff.total_delta, 0);
    assert!(zero_diff.added.is_empty());
    assert!(zero_diff.removed.is_empty());
    assert!(zero_diff.changed.is_empty());

    // Positive delta
    tmp.write(
        "AGENTS.md",
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi",
    );
    let pos_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let pos_diff = mcp_budget::compute_baseline_diff(&snap, &pos_eval);
    assert!(pos_diff.total_delta > 0);
    assert!(pos_diff.rules_delta > 0);

    // Negative delta
    tmp.write("AGENTS.md", "hi");
    let neg_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let neg_diff = mcp_budget::compute_baseline_diff(&snap, &neg_eval);
    assert!(neg_diff.total_delta < 0);
    assert!(neg_diff.rules_delta < 0);
}

#[test]
fn test_baseline_diff_added_removed_changed_ordering() {
    let tmp = TempDir::new("baseline_ordering");
    tmp.write("AGENTS.md", "base rule words one two three");
    tmp.write("CLAUDE.md", "removed rule file content here");
    tmp.write("rules/a.md", "small");

    let base_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let snap = mcp_budget::build_baseline_snapshot(&base_eval);

    std::fs::remove_file(tmp.path().join("CLAUDE.md")).expect("remove CLAUDE.md");
    tmp.write("AGENTS.md", "base rule words one two three");
    tmp.write(
        "rules/a.md",
        "small expanded significantly with many additional tokens to create a large positive delta",
    );
    tmp.write("rules/new_small.md", "new tiny");
    tmp.write(
        "rules/new_big.md",
        "new big file with plenty of words so it sorts before new_small in added list",
    );

    let curr_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let diff = mcp_budget::compute_baseline_diff(&snap, &curr_eval);
    assert_eq!(diff.removed.len(), 1);
    assert_eq!(diff.removed[0].path, "CLAUDE.md");
    assert!(diff.removed[0].delta < 0);

    assert_eq!(diff.added.len(), 2);
    assert!(diff.added[0].delta >= diff.added[1].delta);
    assert_eq!(diff.added[0].path, "rules/new_big.md");

    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.changed[0].path, "rules/a.md");
    assert!(diff.changed[0].delta > 0);
}

#[test]
fn test_cli_max_delta_pass_and_fail_exit_code() {
    let tmp = TempDir::new("cli_max_delta");
    tmp.write("AGENTS.md", "initial baseline content");
    let baseline_path = tmp.path().join("baseline.json");

    let write_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--write-baseline")
        .arg(&baseline_path)
        .output()
        .expect("write baseline");
    assert!(write_out.status.success());

    tmp.write(
        "AGENTS.md",
        "initial baseline content plus a whole lot of extra context words repeated several times ".repeat(10).as_str(),
    );

    let fail_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--baseline")
        .arg(&baseline_path)
        .arg("--max-delta")
        .arg("5")
        .output()
        .expect("run failing max-delta");
    assert_eq!(fail_out.status.code(), Some(1));
    let fail_stdout = String::from_utf8_lossy(&fail_out.stdout);
    assert!(fail_stdout.contains("baseline-max-delta"));
    assert!(fail_stdout.contains("exceeds --max-delta 5"));

    let pass_out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--baseline")
        .arg(&baseline_path)
        .arg("--max-delta")
        .arg("5000")
        .output()
        .expect("run passing max-delta");
    assert_eq!(pass_out.status.code(), Some(0));
    let pass_stdout = String::from_utf8_lossy(&pass_out.stdout);
    assert!(pass_stdout.contains("[PASS] baseline-max-delta"));
}

#[test]
fn test_cli_max_delta_requires_baseline() {
    let tmp = TempDir::new("cli_max_delta_err");
    tmp.write("AGENTS.md", "hello");
    let out = Command::new(bin_path())
        .arg(tmp.path())
        .arg("--max-delta")
        .arg("10")
        .output()
        .expect("run max-delta without baseline");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn test_baseline_diff_formats_json_markdown_github_html_text() {
    let tmp = TempDir::new("baseline_formats");
    tmp.write("AGENTS.md", "short rule");
    let baseline_path = tmp.path().join("baseline.json");
    let snap_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    mcp_budget::write_baseline(&baseline_path, &snap_eval).expect("write baseline");

    tmp.write(
        "AGENTS.md",
        "short rule expanded with much more text to trigger a clear positive token delta",
    );
    tmp.write("rules/extra.md", r#"added rule file with <tag> & "quotes""#);

    let snap = mcp_budget::read_baseline(&baseline_path).expect("read baseline");
    let mut eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let diff = mcp_budget::compute_baseline_diff(&snap, &eval);
    mcp_budget::apply_baseline_diff(&mut eval, diff, Some(1));

    let text = format_text(&eval, false, 10);
    assert!(text.contains("Baseline diff:"));
    assert!(text.contains("Total:  +"));

    let json_str = format_json(&eval, false, 10);
    let json = parse_json(&json_str).expect("valid json");
    let bd = json.get("baseline_diff").expect("baseline_diff key");
    assert!(bd.get("total_delta").and_then(|v| v.as_f64()).unwrap_or(0.0) > 0.0);

    let md = format_markdown(&eval, false, 10);
    assert!(md.contains("### Baseline Diff"));
    assert!(md.contains("| Metric | Baseline | Current | Delta |"));

    let gha = format_github(&eval, false);
    assert!(gha.contains("::error title=mcp-budget%3Abaseline-max-delta::"));
    assert!(gha.contains("delta=+"));

    let html = format_html(&eval, false, 10);
    assert!(html.contains("<h2>Baseline Diff</h2>"));
    assert!(html.contains("Changed Files vs Baseline"));
    assert!(!html.contains("<script"));
    assert!(!html.contains("http://"));
    assert!(!html.contains("https://"));
}

#[test]
fn test_format_json_baseline_diff_null_when_omitted() {
    let tmp = TempDir::new("baseline_null");
    tmp.write("AGENTS.md", "hello");
    let eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let json_str = format_json(&eval, false, 10);
    assert!(json_str.contains("\"baseline_diff\": null"));
    let parsed = parse_json(&json_str).expect("valid json");
    assert_eq!(parsed.get("baseline_diff"), Some(&mcp_budget::JsonValue::Null));
}

#[test]
fn test_format_github_baseline_diff_notice_without_max_delta() {
    let tmp = TempDir::new("baseline_gh_notice");
    tmp.write("AGENTS.md", "alpha beta");
    let base_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let snap = mcp_budget::build_baseline_snapshot(&base_eval);
    tmp.write("AGENTS.md", "alpha beta gamma delta epsilon zeta eta");
    let mut curr_eval = evaluate_budget(
        &scan_path(tmp.path(), &ScanOptions::default()),
        Preset::Antigravity,
        &BudgetOverrides::default(),
    );
    let diff = mcp_budget::compute_baseline_diff(&snap, &curr_eval);
    mcp_budget::apply_baseline_diff(&mut curr_eval, diff, None);

    let gha = format_github(&curr_eval, false);
    assert!(gha.contains("::notice title=mcp-budget%3Abaseline-diff::delta=+"));
}

// ---- v0.4.0: .mcp-budget.json config & CLI tests ----

#[test]
fn test_parse_config_valid_full_and_nulls() {
    let raw = r#"{
        "preset": "claude-code",
        "format": "json",
        "max_rules": 12000,
        "max_other": 18000,
        "max_total": 25000,
        "max_file": null,
        "tokens_per_mcp_server": 600,
        "top": 5,
        "ignore": ["tools", ".hermes"],
        "include_nested_agents": true,
        "summary_only": false,
        "strict": true,
        "baseline": "baseline.json",
        "max_delta": 150
    }"#;
    let cfg = mcp_budget::parse_config(raw).expect("valid config");
    assert_eq!(cfg.preset, Some(Preset::ClaudeCode));
    assert_eq!(cfg.format.as_deref(), Some("json"));
    assert_eq!(cfg.max_rules, Some(12000));
    assert_eq!(cfg.max_other, Some(18000));
    assert_eq!(cfg.max_total, Some(25000));
    assert_eq!(cfg.max_file, None);
    assert_eq!(cfg.tokens_per_mcp_server, Some(600));
    assert_eq!(cfg.top, Some(5));
    assert_eq!(
        cfg.ignore,
        Some(vec!["tools".to_string(), ".hermes".to_string()])
    );
    assert_eq!(cfg.include_nested_agents, Some(true));
    assert_eq!(cfg.summary_only, Some(false));
    assert_eq!(cfg.strict, Some(true));
    assert_eq!(cfg.baseline.as_deref(), Some("baseline.json"));
    assert_eq!(cfg.max_delta, Some(150));
}

#[test]
fn test_parse_config_errors() {
    assert!(mcp_budget::parse_config("not json").is_err());
    assert!(mcp_budget::parse_config("[]").is_err());
    assert!(mcp_budget::parse_config(r#"{"unknown_key": 1}"#).is_err());
    assert!(mcp_budget::parse_config(r#"{"max_total": "bad"}"#).is_err());
    assert!(mcp_budget::parse_config(r#"{"preset": "nope"}"#).is_err());
    assert!(mcp_budget::parse_config(r#"{"strict": "yes"}"#).is_err());
    assert!(mcp_budget::parse_config(r#"{"ignore": [123]}"#).is_err());
}

#[test]
fn test_default_config_json_round_trip() {
    let raw = mcp_budget::default_config_json();
    let cfg = mcp_budget::parse_config(&raw).expect("default config must parse cleanly");
    assert_eq!(cfg.preset, Some(Preset::Antigravity));
    assert_eq!(cfg.format.as_deref(), Some("text"));
    assert_eq!(cfg.max_rules, Some(20000));
    assert_eq!(cfg.max_other, Some(20000));
    assert_eq!(cfg.tokens_per_mcp_server, Some(800));
    assert_eq!(cfg.top, Some(10));
    assert_eq!(cfg.ignore, Some(Vec::new()));
    assert_eq!(cfg.strict, Some(false));
}

#[test]
fn test_discover_config_dir_and_file() {
    let tmp = TempDir::new("discover_cfg");
    assert!(mcp_budget::discover_config(tmp.path()).is_none());

    tmp.write("AGENTS.md", "hello world");
    tmp.write(".mcp-budget.json", "{}");
    let expected = tmp.path().join(".mcp-budget.json");
    assert_eq!(mcp_budget::discover_config(tmp.path()), Some(expected.clone()));
    assert_eq!(
        mcp_budget::discover_config(&tmp.path().join("AGENTS.md")),
        Some(expected)
    );
}

#[test]
fn test_cli_auto_discovery_applies_config() {
    let tmp = TempDir::new("cli_autodiscover");
    tmp.write("AGENTS.md", "one two three four five six seven eight nine ten");
    tmp.write(
        ".mcp-budget.json",
        r#"{"format": "json", "max_total": 1, "preset": "cursor"}"#,
    );

    let bin = env!("CARGO_BIN_EXE_mcp-budget");
    let out = std::process::Command::new(bin)
        .arg(tmp.path())
        .output()
        .expect("run mcp-budget");
    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed = parse_json(&stdout).expect("valid json output from auto-discovered format");
    assert_eq!(parsed.get("preset").and_then(|v| v.as_str()), Some("cursor"));
    assert_eq!(parsed.get("status").and_then(|v| v.as_str()), Some("fail"));
}

#[test]
fn test_cli_no_config_disables_auto_discovery() {
    let tmp = TempDir::new("cli_noconfig");
    tmp.write("AGENTS.md", "one two three four five six");
    tmp.write(
        ".mcp-budget.json",
        r#"{"format": "json", "max_total": 1}"#,
    );

    let bin = env!("CARGO_BIN_EXE_mcp-budget");
    let out = std::process::Command::new(bin)
        .arg(tmp.path())
        .arg("--no-config")
        .output()
        .expect("run mcp-budget");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("PASS"));
}

#[test]
fn test_cli_explicit_config_and_errors() {
    let tmp = TempDir::new("cli_explicit_cfg");
    tmp.write("AGENTS.md", "alpha beta gamma");
    tmp.write(
        "custom.json",
        r#"{"format": "json", "preset": "claude-code"}"#,
    );

    let bin = env!("CARGO_BIN_EXE_mcp-budget");
    let ok = std::process::Command::new(bin)
        .arg(tmp.path())
        .arg("--config")
        .arg(tmp.path().join("custom.json"))
        .output()
        .expect("run mcp-budget with --config");
    assert_eq!(ok.status.code(), Some(0));
    let parsed = parse_json(&String::from_utf8_lossy(&ok.stdout)).expect("valid json");
    assert_eq!(
        parsed.get("preset").and_then(|v| v.as_str()),
        Some("claude-code")
    );

    let missing = std::process::Command::new(bin)
        .arg(tmp.path())
        .arg("--config")
        .arg(tmp.path().join("does-not-exist.json"))
        .output()
        .expect("run mcp-budget with missing --config");
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("failed to read config"));
}

#[test]
fn test_cli_flags_override_config() {
    let tmp = TempDir::new("cli_override_cfg");
    tmp.write("AGENTS.md", "one two three four five six");
    tmp.write(
        ".mcp-budget.json",
        r#"{"preset": "cursor", "format": "markdown", "max_total": 1}"#,
    );

    let bin = env!("CARGO_BIN_EXE_mcp-budget");
    let out = std::process::Command::new(bin)
        .arg(tmp.path())
        .arg("--preset")
        .arg("antigravity")
        .arg("--format")
        .arg("json")
        .arg("--max-total")
        .arg("5000")
        .output()
        .expect("run mcp-budget with overrides");
    assert_eq!(out.status.code(), Some(0));
    let parsed = parse_json(&String::from_utf8_lossy(&out.stdout)).expect("valid json");
    assert_eq!(
        parsed.get("preset").and_then(|v| v.as_str()),
        Some("antigravity")
    );
    assert_eq!(parsed.get("status").and_then(|v| v.as_str()), Some("pass"));
}

#[test]
fn test_cli_init_config_stdout_and_file() {
    let bin = env!("CARGO_BIN_EXE_mcp-budget");
    let stdout_run = std::process::Command::new(bin)
        .arg("--init-config")
        .arg("-")
        .output()
        .expect("run --init-config -");
    assert_eq!(stdout_run.status.code(), Some(0));
    let stdout_text = String::from_utf8_lossy(&stdout_run.stdout);
    mcp_budget::parse_config(&stdout_text).expect("stdout template must be valid config");

    let tmp = TempDir::new("cli_init_cfg_file");
    let out_path = tmp.path().join("nested").join(".mcp-budget.json");
    let file_run = std::process::Command::new(bin)
        .arg("--init-config")
        .arg(&out_path)
        .output()
        .expect("run --init-config <path>");
    assert_eq!(file_run.status.code(), Some(0));
    let written = std::fs::read_to_string(&out_path).expect("config file written");
    mcp_budget::parse_config(&written).expect("written template must be valid config");
}

// ---- v0.5.0: Session trace comparison & per-server MCP breakdown tests ----

fn run_cli(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin_path())
        .args(args)
        .output()
        .expect("run mcp-budget");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn test_classify_tool_server_prefixes() {
    assert_eq!(mcp_budget::classify_tool_server("mcp__github__list_prs"), "github");
    assert_eq!(mcp_budget::classify_tool_server("mcp_slack_post_message"), "slack");
    assert_eq!(mcp_budget::classify_tool_server("notion__query_db"), "notion");
    assert_eq!(mcp_budget::classify_tool_server("jira:search_issues"), "jira");
    assert_eq!(mcp_budget::classify_tool_server("read_file"), "unscoped");
}

#[test]
fn test_trace_jsonl_system_tools_and_blank_lines() {
    let trace = r#"
{"role": "system", "content": "You are a concise engineering assistant."}

{"role": "developer", "content": "Follow repository security rules strictly."}
{"tools": [{"name": "mcp__github__list_prs", "description": "List PRs"}, {"name": "mcp__github__list_prs", "description": "Duplicate def"}, {"name": "mcp_slack_send", "description": "Send message"}]}
{"role": "user", "content": "Hello"}
"#;
    let scan = mcp_budget::ScanReport::default();
    let report = mcp_budget::analyze_session_trace(trace, &scan).unwrap();
    assert_eq!(report.entries_parsed, 4);
    assert!(report.injected_system_tokens > 0);
    assert!(report.injected_tools_tokens > 0);
    assert_eq!(report.tool_definitions_count, 3);
    assert_eq!(report.unique_tools, 2);
    assert_eq!(
        report.total_injected_tokens,
        report.injected_system_tokens + report.injected_tools_tokens
    );
    assert_eq!(report.injection_ratio_pct, 0.0);
    assert_eq!(report.trace_server_breakdown.len(), 2);
    assert_eq!(report.trace_server_breakdown[0].server, "github");
    assert_eq!(report.trace_server_breakdown[0].tool_count, 2);
    assert_eq!(report.trace_server_breakdown[1].server, "slack");
}

#[test]
fn test_trace_single_json_object_and_array() {
    let scan = mcp_budget::ScanReport::default();
    let obj_trace = r#"{
        "system": "System instructions for this session.",
        "mcp_servers": {
            "linear": {
                "tools": [{"name": "list_issues"}, {"name": "get_issue"}]
            }
        }
    }"#;
    let obj_report = mcp_budget::analyze_session_trace(obj_trace, &scan).unwrap();
    assert_eq!(obj_report.entries_parsed, 1);
    assert!(obj_report.injected_system_tokens > 0);
    assert_eq!(obj_report.tool_definitions_count, 2);
    assert_eq!(obj_report.unique_tools, 2);
    assert_eq!(obj_report.trace_server_breakdown[0].server, "linear");

    let arr_trace = r#"[
        {"type": "system", "text": "Array system prompt."},
        {"functions": [{"name": "alpha:run"}]}
    ]"#;
    let arr_report = mcp_budget::analyze_session_trace(arr_trace, &scan).unwrap();
    assert_eq!(arr_report.entries_parsed, 2);
    assert!(arr_report.injected_system_tokens > 0);
    assert_eq!(arr_report.tool_definitions_count, 1);
    assert_eq!(arr_report.trace_server_breakdown[0].server, "alpha");
}

#[test]
fn test_trace_static_vs_injected_ratio_and_on_demand_skipped() {
    let tmp = TempDir::new("v050_ratio");
    tmp.write("AGENTS.md", "Always follow strict linting rules and test coverage.");
    tmp.write("CLAUDE.md", "Never commit secrets or private keys to git history.");
    tmp.write(
        "skills/deploy/SKILL.md",
        "---\nname: deploy\ndescription: Deploy services safely\n---\nDeploy body.",
    );
    let scan = scan_path(tmp.path(), &ScanOptions::default());
    let trace = r#"{"role": "system", "content": "Loaded AGENTS.md instructions for this session."}"#;
    let report = mcp_budget::analyze_session_trace(trace, &scan).unwrap();

    assert!(report.inventory_tokens > 0);
    assert!(report.injection_ratio_pct > 0.0);
    assert_eq!(report.referenced_inventory_items, 1);
    assert_eq!(report.on_demand_skipped_items, scan.items.len() - 1);
}

#[test]
fn test_static_server_breakdown_sorted_and_files_count() {
    let tmp = TempDir::new("v050_srv_breakdown");
    tmp.write(
        "mcp.json",
        r#"{"mcpServers": {"small-srv": {"command": "s"}, "big-srv": {"command": "b"}}}"#,
    );
    tmp.write(
        ".cursor/mcp.json",
        r#"{"mcpServers": {"big-srv": {"command": "b2"}}}"#,
    );
    tmp.write(
        "mcp/big-srv/tool_a.json",
        r#"{"name": "tool_a", "description": "A very detailed schema description for tool A."}"#,
    );
    tmp.write(
        "mcp/big-srv/tool_b.json",
        r#"{"name": "tool_b", "description": "Another tool schema for tool B."}"#,
    );
    let report = scan_path(tmp.path(), &ScanOptions::default());
    let eval = evaluate_budget(&report, Preset::Antigravity, &BudgetOverrides::default());

    assert_eq!(eval.server_breakdown.len(), 2);
    assert_eq!(eval.server_breakdown[0].server, "small-srv");
    assert_eq!(eval.server_breakdown[0].tokens, 800);
    assert_eq!(eval.server_breakdown[0].files, 1);
    assert_eq!(eval.server_breakdown[1].server, "big-srv");
    assert_eq!(eval.server_breakdown[1].files, 2);
    assert_eq!(eval.server_breakdown[1].tool_count, 4);
}

#[test]
fn test_cli_max_injected_pass_and_fail_exit_codes() {
    let tmp = TempDir::new("v050_max_injected");
    tmp.write("AGENTS.md", "Project instructions.");
    tmp.write(
        "session.jsonl",
        r#"{"role": "system", "content": "This system message definitely uses several tokens for testing purposes."}
{"tools": [{"name": "mcp__github__search", "description": "Search code in GitHub repositories"}]}"#,
    );
    let trace_path = tmp.path().join("session.jsonl");

    let (code_pass, stdout_pass, stderr_pass) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--trace",
        trace_path.to_str().unwrap(),
        "--max-injected",
        "10000",
    ]);
    assert_eq!(code_pass, 0, "stderr: {stderr_pass}");
    assert!(stdout_pass.contains("[PASS] max-injected:"));

    let (code_fail, stdout_fail, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--trace",
        trace_path.to_str().unwrap(),
        "--max-injected",
        "5",
        "--format",
        "github",
    ]);
    assert_eq!(code_fail, 1);
    assert!(stdout_fail.contains("::error title=mcp-budget%3Amax-injected::"));
    assert!(stdout_fail.contains("exceeds max-injected budget"));
}

#[test]
fn test_cli_max_injected_without_trace_errors() {
    let tmp = TempDir::new("v050_max_inj_err");
    tmp.write("AGENTS.md", "Rules.");
    let (code, _, stderr) = run_cli(&[tmp.path().to_str().unwrap(), "--no-config", "--max-injected", "500"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("--max-injected requires --trace"));
}

#[test]
fn test_config_trace_and_max_injected_and_cli_override() {
    let tmp = TempDir::new("v050_cfg_trace");
    tmp.write("AGENTS.md", "Rules.");
    tmp.write(
        "traces/run.jsonl",
        r#"{"role": "system", "content": "One two three four five six seven eight nine ten eleven twelve."}"#,
    );
    tmp.write(
        ".mcp-budget.json",
        r#"{
  "trace": "traces/run.jsonl",
  "max_injected": 2
}"#,
    );

    let default_cfg = mcp_budget::default_config_json();
    assert!(default_cfg.contains("\"trace\": null"));
    assert!(default_cfg.contains("\"max_injected\": null"));

    let (code_cfg_fail, out_cfg_fail, stderr_cfg) = run_cli(&[tmp.path().to_str().unwrap()]);
    assert_eq!(code_cfg_fail, 1, "stderr: {stderr_cfg}");
    assert!(out_cfg_fail.contains("[FAIL] max-injected:"));

    let (code_override, out_override, stderr_ov) =
        run_cli(&[tmp.path().to_str().unwrap(), "--max-injected", "500"]);
    assert_eq!(code_override, 0, "stderr: {stderr_ov}");
    assert!(out_override.contains("[PASS] max-injected:"));
}

#[test]
fn test_format_trace_and_server_breakdown_all_formats() {
    let tmp = TempDir::new("v050_formats");
    tmp.write("AGENTS.md", "Rules file.");
    tmp.write("mcp.json", r#"{"mcpServers": {"github": {"command": "gh"}}}"#);
    let scan = scan_path(tmp.path(), &ScanOptions::default());
    let mut eval = evaluate_budget(&scan, Preset::Antigravity, &BudgetOverrides::default());

    let json_no_trace = format_json(&eval, false, 10);
    let parsed_no_trace = parse_json(&json_no_trace).unwrap();
    assert_eq!(parsed_no_trace.get("session_trace"), Some(&JsonValue::Null));
    assert_eq!(
        parsed_no_trace
            .get("server_breakdown")
            .and_then(JsonValue::as_array)
            .unwrap()
            .len(),
        1
    );

    let trace = mcp_budget::analyze_session_trace(
        r#"{"role": "system", "content": "AGENTS.md loaded"}
{"tools": [{"name": "mcp__github__list_issues", "description": "List issues"}]}"#,
        &scan,
    )
    .unwrap();
    mcp_budget::apply_session_trace(&mut eval, trace, None);

    let text = format_text(&eval, false, 10);
    assert!(text.contains("MCP servers (static):"));
    assert!(text.contains("Session trace:"));
    assert!(text.contains("github"));

    let json = format_json(&eval, false, 10);
    let parsed = parse_json(&json).expect("format_json must be valid JSON");
    assert!(parsed.get("session_trace").and_then(JsonValue::as_object).is_some());
    assert!(parsed.get("server_breakdown").and_then(JsonValue::as_array).is_some());

    let md = format_markdown(&eval, false, 10);
    assert!(md.contains("### MCP Server Breakdown (Static)"));
    assert!(md.contains("### Session Trace Comparison"));

    let html = format_html(&eval, false, 10);
    assert!(html.contains("<h2>MCP Server Breakdown (Static)</h2>"));
    assert!(html.contains("<h2>Session Trace Comparison</h2>"));
    assert!(html.contains("Injected vs Inventory"));

    let gh = format_github(&eval, false);
    assert!(gh.contains("::notice title=mcp-budget%3Asession-trace::"));
}

#[test]
fn test_cli_top_servers_limits_output() {
    let tmp = TempDir::new("v050_top_servers");
    tmp.write(
        "mcp.json",
        r#"{"mcpServers": {"alpha": {"command": "a"}, "beta": {"command": "b"}, "gamma": {"command": "c"}}}"#,
    );
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "json",
        "--top-servers",
        "1",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let servers = parsed
        .get("server_breakdown")
        .and_then(JsonValue::as_array)
        .unwrap();
    assert_eq!(servers.len(), 1);
}


#[test]
fn detects_duplicate_rule_blocks_across_files() {
    let tmp = TempDir::new("dup_rule_blocks");
    let shared_para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{shared_para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{shared_para}\n"));
    tmp.write(
        ".cursor/rules/security.mdc",
        &format!("---\ndescription: security rules\n---\n\n{shared_para}\n"),
    );

    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "json",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let reclaimable = parsed
        .get("reclaimable_tokens")
        .and_then(JsonValue::as_f64)
        .unwrap() as usize;
    assert!(reclaimable >= 24, "expected reclaimable >= 24, got {reclaimable}");
    let blocks = parsed
        .get("duplicate_rule_blocks")
        .and_then(JsonValue::as_array)
        .unwrap();
    assert_eq!(blocks.len(), 1);
    let files = blocks[0].get("files").and_then(JsonValue::as_array).unwrap();
    assert_eq!(files.len(), 3);
}

#[test]
fn ignores_short_and_frontmatter_only_duplicate_blocks() {
    let tmp = TempDir::new("dup_rule_short");
    tmp.write(
        ".cursor/rules/a.mdc",
        "---\ndescription: identical frontmatter description that is quite long indeed\n---\n\nShort line.\n",
    );
    tmp.write(
        ".cursor/rules/b.mdc",
        "---\ndescription: identical frontmatter description that is quite long indeed\n---\n\nShort line.\n",
    );

    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "json",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    assert_eq!(
        parsed
            .get("reclaimable_tokens")
            .and_then(JsonValue::as_f64)
            .unwrap() as usize,
        0
    );
    assert!(parsed
        .get("duplicate_rule_blocks")
        .and_then(JsonValue::as_array)
        .unwrap()
        .is_empty());
}

#[test]
fn duplicate_rule_blocks_render_in_markdown_and_html() {
    let tmp = TempDir::new("dup_rule_formats");
    let shared_para = "Never commit credentials, API keys, or private tokens into git repositories; always load them from a secret store.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{shared_para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{shared_para}\n"));

    let (code_md, md_out, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "markdown",
    ]);
    assert_eq!(code_md, 0);
    assert!(md_out.contains("### Duplicate Rule Blocks"));
    assert!(md_out.contains("reclaimable tokens"));

    let (code_html, html_out, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "html",
    ]);
    assert_eq!(code_html, 0);
    assert!(html_out.contains("Duplicate Rule Blocks"));
    assert!(html_out.contains("reclaimable tokens"));
}

#[test]
fn duplicate_rule_blocks_emit_summary_warn_check() {
    let tmp = TempDir::new("dup_rule_warn");
    let shared_para = "Prefer deterministic, zero-dependency checks in CI pipelines so failures remain reproducible on every runner.";
    tmp.write("AGENTS.md", &format!("{shared_para}\n"));
    tmp.write("CLAUDE.md", &format!("{shared_para}\n"));

    let (code, stdout, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--summary-only",
    ]);
    assert_eq!(code, 0);
    assert!(stdout.contains("Duplicate Rule Blocks"));
    let (strict_code, _, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--strict",
    ]);
    assert_ne!(strict_code, 0, "expected --strict to fail on duplicate-rule-blocks warning");
}


#[test]
fn sarif_output_is_valid_2_1_0_with_secret_and_budget_findings() {
    let tmp = TempDir::new("sarif_secret");
    let secret = "sk-demo-super-secret-value-987654";
    tmp.write(
        "mcp.json",
        &format!(r#"{{"mcpServers": {{"srv": {{"command": "node", "env": {{"API_KEY": "{secret}"}}}}}}}}"#),
    );
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "sarif",
    ]);
    assert_eq!(code, 1, "expected exit 1 on secret finding, stderr: {stderr}");
    assert!(!stdout.contains(secret), "raw secret leaked into SARIF output");
    let parsed = parse_json(&stdout).unwrap();
    assert_eq!(parsed.get("version").and_then(JsonValue::as_str), Some("2.1.0"));
    let runs = parsed.get("runs").and_then(JsonValue::as_array).unwrap();
    assert_eq!(runs.len(), 1);
    let driver = runs[0].get("tool").unwrap().get("driver").unwrap();
    assert_eq!(driver.get("name").and_then(JsonValue::as_str), Some("mcp-budget"));
    let results = runs[0].get("results").and_then(JsonValue::as_array).unwrap();
    let sec_res = results
        .iter()
        .find(|r| r.get("ruleId").and_then(JsonValue::as_str) == Some("plaintext-secret"))
        .expect("missing plaintext-secret SARIF result");
    assert_eq!(sec_res.get("level").and_then(JsonValue::as_str), Some("error"));
    let uri = sec_res
        .get("locations")
        .and_then(JsonValue::as_array)
        .unwrap()[0]
        .get("physicalLocation")
        .unwrap()
        .get("artifactLocation")
        .unwrap()
        .get("uri")
        .and_then(JsonValue::as_str);
    assert_eq!(uri, Some("mcp.json"));
}

#[test]
fn sarif_emits_duplicate_rule_blocks_with_related_locations() {
    let tmp = TempDir::new("sarif_dup_blocks");
    let para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{para}\n"));

    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "sarif",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let results = parsed.get("runs").and_then(JsonValue::as_array).unwrap()[0]
        .get("results")
        .and_then(JsonValue::as_array)
        .unwrap();
    let dup = results
        .iter()
        .find(|r| r.get("ruleId").and_then(JsonValue::as_str) == Some("duplicate-rule-blocks"))
        .expect("missing duplicate-rule-blocks SARIF result");
    assert_eq!(dup.get("level").and_then(JsonValue::as_str), Some("warning"));
    assert!(dup.get("locations").and_then(JsonValue::as_array).unwrap().len() == 1);
    assert!(dup.get("relatedLocations").and_then(JsonValue::as_array).unwrap().len() == 1);

    let (scode, sstdout, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "sarif",
        "--strict",
    ]);
    assert_eq!(scode, 1);
    let sparsed = parse_json(&sstdout).unwrap();
    let sresults = sparsed.get("runs").and_then(JsonValue::as_array).unwrap()[0]
        .get("results")
        .and_then(JsonValue::as_array)
        .unwrap();
    let sdup = sresults
        .iter()
        .find(|r| r.get("ruleId").and_then(JsonValue::as_str) == Some("duplicate-rule-blocks"))
        .unwrap();
    assert_eq!(sdup.get("level").and_then(JsonValue::as_str), Some("error"));
}

#[test]
fn sarif_clean_repo_emits_empty_results() {
    let tmp = TempDir::new("sarif_clean");
    tmp.write("AGENTS.md", "# Clean\n\nShort and clean rule file.\n");
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "sarif",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let results = parsed.get("runs").and_then(JsonValue::as_array).unwrap()[0]
        .get("results")
        .and_then(JsonValue::as_array)
        .unwrap();
    assert!(results.is_empty());
}


#[test]
fn cost_estimate_in_json_and_reclaimable_math() {
    let tmp = TempDir::new("cost_est_json");
    let para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{para}\n"));
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--cost-per-1m",
        "3.0",
        "--turns-per-day",
        "50",
        "--devs",
        "5",
        "--format",
        "json",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let ce = parsed.get("cost_estimate").unwrap();
    assert_eq!(ce.get("devs").and_then(JsonValue::as_f64), Some(5.0));
    assert!(ce.get("team_month_usd").and_then(JsonValue::as_f64).unwrap() > 0.0);
    assert!(ce.get("reclaimable_team_month_usd").and_then(JsonValue::as_f64).unwrap() > 0.0);
}

#[test]
fn cost_estimate_renders_in_markdown_and_html() {
    let tmp = TempDir::new("cost_est_fmt");
    tmp.write("AGENTS.md", "# Agents\n\nAlways keep context lean and deterministic.\n");
    let (c_md, md, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--cost-per-1m",
        "3.0",
        "--format",
        "markdown",
    ]);
    assert_eq!(c_md, 0);
    assert!(md.contains("### Estimated Context Burn (USD)"));
    let (c_html, html, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--cost-per-1m",
        "3.0",
        "--format",
        "html",
    ]);
    assert_eq!(c_html, 0);
    assert!(html.contains("<h2>Estimated Context Burn (USD)</h2>"));
}

#[test]
fn cost_estimate_rejects_negative_rate() {
    let tmp = TempDir::new("cost_est_neg");
    tmp.write("AGENTS.md", "# Agents\n");
    let (code, _, _) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--cost-per-1m",
        "-1",
    ]);
    assert_eq!(code, 2);
}


#[test]
fn gitlab_cq_emits_blocker_and_major_with_fingerprints() {
    let tmp = TempDir::new("gitlab_cq_full");
    let secret = "sk-demo-never-leak-gitlab-123456";
    let para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{para}\n"));
    tmp.write(
        "mcp.json",
        &format!(r#"{{"mcpServers": {{"srv": {{"command": "node", "env": {{"API_KEY": "{secret}"}}}}}}}}"#),
    );
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "gitlab-cq",
    ]);
    assert_eq!(code, 1, "stderr: {stderr}");
    assert!(!stdout.contains(secret), "raw secret leaked in gitlab-cq");
    let arr = parse_json(&stdout).unwrap();
    let items = arr.as_array().unwrap();
    let sec = items
        .iter()
        .find(|i| i.get("check_name").and_then(JsonValue::as_str) == Some("plaintext-secret"))
        .expect("missing plaintext-secret");
    assert_eq!(sec.get("severity").and_then(JsonValue::as_str), Some("blocker"));
    assert_eq!(sec.get("fingerprint").and_then(JsonValue::as_str).unwrap().len(), 16);
    assert_eq!(
        sec.get("location").unwrap().get("path").and_then(JsonValue::as_str),
        Some("mcp.json")
    );
    let dup = items
        .iter()
        .find(|i| i.get("check_name").and_then(JsonValue::as_str) == Some("duplicate-rule-blocks"))
        .expect("missing duplicate-rule-blocks");
    assert_eq!(dup.get("severity").and_then(JsonValue::as_str), Some("major"));
}

#[test]
fn gitlab_cq_clean_repo_emits_empty_array() {
    let tmp = TempDir::new("gitlab_cq_clean");
    tmp.write("AGENTS.md", "# Clean\n\nShort rule.\n");
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "gitlab-cq",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    assert!(parsed.as_array().unwrap().is_empty());
}

#[test]
fn config_file_supports_cost_estimator_fields() {
    let tmp = TempDir::new("config_cost_fields");
    tmp.write("AGENTS.md", "# Agents\n\nKeep prompts concise and deterministic.\n");
    tmp.write(
        ".mcp-budget.json",
        r#"{"cost_per_1m_usd": 3.0, "turns_per_day": 40, "devs": 4}"#,
    );
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    let ce = parsed.get("cost_estimate").unwrap();
    assert_eq!(ce.get("turns_per_day").and_then(JsonValue::as_f64), Some(40.0));
    assert_eq!(ce.get("devs").and_then(JsonValue::as_f64), Some(4.0));
    assert!(ce.get("team_month_usd").and_then(JsonValue::as_f64).unwrap() > 0.0);
}

#[test]
fn diagnostics_clean_repo_emits_empty_list() {
    let tmp = TempDir::new("diag_clean");
    tmp.write("AGENTS.md", "# Clean\n\nShort rule.\n");
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "diagnostics",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    assert_eq!(
        parsed.get("schema").and_then(JsonValue::as_str),
        Some("mcp-budget.diagnostics.v1")
    );
    assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("pass"));
    assert_eq!(
        parsed.get("version").and_then(JsonValue::as_str),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(parsed.get("diagnostics").unwrap().as_array().unwrap().is_empty());
}

#[test]
fn diagnostics_duplicate_rule_blocks_emit_per_file_with_related_files() {
    let tmp = TempDir::new("diag_dups");
    let para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{para}\n"));
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--format",
        "ide",
    ]);
    assert_eq!(code, 0, "stderr: {stderr}");
    let parsed = parse_json(&stdout).unwrap();
    assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("warn"));
    assert!(parsed.get("reclaimable_tokens").and_then(JsonValue::as_f64).unwrap() > 0.0);
    let diags = parsed.get("diagnostics").unwrap().as_array().unwrap();
    let dup_diags: Vec<&JsonValue> = diags
        .iter()
        .filter(|d| d.get("code").and_then(JsonValue::as_str) == Some("duplicate-rule-blocks"))
        .collect();
    assert_eq!(dup_diags.len(), 2, "expected one diagnostic per duplicated file");
    for d in dup_diags {
        assert_eq!(d.get("severity").and_then(JsonValue::as_str), Some("warning"));
        assert!(d.get("reclaimable_tokens").and_then(JsonValue::as_f64).unwrap() > 0.0);
        let rel = d.get("related_files").unwrap().as_array().unwrap();
        assert_eq!(rel.len(), 1);
    }
}

#[test]
fn diagnostics_strict_promotes_warnings_and_redacts_secrets() {
    let tmp = TempDir::new("diag_strict_secret");
    let secret = "sk-demo-never-leak-diag-987654";
    let para = "Always validate every external API input strictly before passing it into any database query or shell command execution path.";
    tmp.write("AGENTS.md", &format!("# Agents\n\n{para}\n"));
    tmp.write("CLAUDE.md", &format!("# Claude\n\n{para}\n"));
    tmp.write(
        "mcp.json",
        &format!(r#"{{"mcpServers": {{"srv": {{"command": "node", "env": {{"API_KEY": "{secret}"}}}}}}}}"#),
    );
    let (code, stdout, stderr) = run_cli(&[
        tmp.path().to_str().unwrap(),
        "--no-config",
        "--strict",
        "--format",
        "diagnostics",
    ]);
    assert_eq!(code, 1, "stderr: {stderr}");
    assert!(!stdout.contains(secret), "raw secret leaked in diagnostics");
    let parsed = parse_json(&stdout).unwrap();
    assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("fail"));
    let diags = parsed.get("diagnostics").unwrap().as_array().unwrap();
    assert!(diags.iter().any(|d| d.get("code").and_then(JsonValue::as_str) == Some("plaintext-secret")
        && d.get("severity").and_then(JsonValue::as_str) == Some("error")));
    assert!(diags.iter().any(|d| d.get("code").and_then(JsonValue::as_str) == Some("duplicate-rule-blocks")
        && d.get("severity").and_then(JsonValue::as_str) == Some("error")));
}
