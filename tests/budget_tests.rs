use mcp_budget::{
    estimate_tokens, evaluate_budget, format_github, format_json, format_markdown, format_text,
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
    assert_eq!(stdout.trim(), "mcp-budget 0.1.0");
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
