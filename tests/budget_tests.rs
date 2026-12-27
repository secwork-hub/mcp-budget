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
    assert_eq!(stdout.trim(), "mcp-budget 0.2.0");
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
