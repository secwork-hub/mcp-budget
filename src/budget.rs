//! Budget presets, overrides, evaluation checks, and exit-code calculation.

use crate::baseline::BaselineDiff;
use crate::scanner::{Category, DuplicateRuleBlock, FindingItem, ScanReport, SecretFinding};
use crate::trace::{compute_static_server_breakdown, ServerBreakdown, SessionTraceReport};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Antigravity,
    ClaudeCode,
    Cursor,
}

impl Preset {
    pub fn as_str(&self) -> &'static str {
        match self {
            Preset::Antigravity => "antigravity",
            Preset::ClaudeCode => "claude-code",
            Preset::Cursor => "cursor",
        }
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "antigravity" => Ok(Preset::Antigravity),
            "claude-code" | "claudecode" | "claude" => Ok(Preset::ClaudeCode),
            "cursor" => Ok(Preset::Cursor),
            other => Err(format!(
                "unknown preset '{other}' (expected antigravity, claude-code, or cursor)"
            )),
        }
    }

    pub fn defaults(&self) -> (usize, usize) {
        match self {
            Preset::Antigravity => (20_000, 20_000),
            Preset::ClaudeCode => (15_000, 30_000),
            Preset::Cursor => (12_000, 25_000),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BudgetOverrides {
    pub max_rules: Option<usize>,
    pub max_other: Option<usize>,
    pub max_total: Option<usize>,
    pub max_file: Option<usize>,
    pub tokens_per_mcp_server: usize,
    pub top: usize,
}

impl Default for BudgetOverrides {
    fn default() -> Self {
        Self {
            max_rules: None,
            max_other: None,
            max_total: None,
            max_file: None,
            tokens_per_mcp_server: 800,
            top: 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Warn,
    Fail,
}

impl CheckStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckStatus::Pass => "pass",
            CheckStatus::Warn => "warn",
            CheckStatus::Fail => "fail",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CheckResult {
    pub name: String,
    pub status: CheckStatus,
    pub message: String,
    pub file: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BudgetEvaluation {
    pub preset: Preset,
    pub max_rules: usize,
    pub max_other: usize,
    pub max_total: Option<usize>,
    pub max_file: Option<usize>,
    pub rules_tokens: usize,
    pub skills_tokens: usize,
    pub mcp_tokens: usize,
    pub other_tokens: usize,
    pub total_tokens: usize,
    pub rules_utilization_pct: f64,
    pub other_utilization_pct: f64,
    pub total_utilization_pct: Option<f64>,
    pub mcp_server_count: usize,
    pub server_breakdown: Vec<ServerBreakdown>,
    pub checks: Vec<CheckResult>,
    pub items: Vec<FindingItem>,
    pub duplicate_skills: Vec<String>,
    pub duplicate_mcp_servers: Vec<String>,
    pub duplicate_rule_blocks: Vec<DuplicateRuleBlock>,
    pub reclaimable_tokens: usize,
    pub missing_skill_frontmatter: Vec<String>,
    pub secret_findings: Vec<SecretFinding>,
    pub baseline_diff: Option<BaselineDiff>,
    pub session_trace: Option<SessionTraceReport>,
    pub cost_estimate: Option<CostEstimate>,
}

impl BudgetEvaluation {
    pub fn has_fail(&self) -> bool {
        self.checks.iter().any(|c| c.status == CheckStatus::Fail)
    }

    pub fn has_warn(&self) -> bool {
        self.checks.iter().any(|c| c.status == CheckStatus::Warn)
    }

    pub fn exit_code(&self, strict: bool) -> i32 {
        if self.has_fail() || (strict && self.has_warn()) {
            1
        } else {
            0
        }
    }

    pub fn overall_status(&self, strict: bool) -> &'static str {
        if self.has_fail() || (strict && self.has_warn()) {
            "fail"
        } else if self.has_warn() {
            "warn"
        } else {
            "pass"
        }
    }
}

pub fn evaluate_budget(
    scan: &ScanReport,
    preset: Preset,
    overrides: &BudgetOverrides,
) -> BudgetEvaluation {
    let (default_rules, default_other) = preset.defaults();
    let max_rules = overrides.max_rules.unwrap_or(default_rules);
    let max_other = overrides.max_other.unwrap_or(default_other);

    let mut rules_tokens = 0usize;
    let mut skills_tokens = 0usize;
    let mut mcp_tokens = 0usize;

    for item in &scan.items {
        match item.category {
            Category::Rules => rules_tokens += item.tokens,
            Category::Skills => skills_tokens += item.tokens,
            Category::Mcp => mcp_tokens += item.tokens,
        }
    }

    let other_tokens = skills_tokens + mcp_tokens;
    let total_tokens = rules_tokens + other_tokens;

    let rules_utilization_pct = pct(rules_tokens, max_rules);
    let other_utilization_pct = pct(other_tokens, max_other);
    let total_utilization_pct = overrides.max_total.map(|cap| pct(total_tokens, cap));

    let mut checks = Vec::new();
    checks.push(budget_check("rules-budget", rules_tokens, max_rules));
    checks.push(budget_check("other-budget", other_tokens, max_other));

    if let Some(max_total) = overrides.max_total {
        checks.push(budget_check("total-budget", total_tokens, max_total));
    }

    if let Some(max_file) = overrides.max_file {
        for item in &scan.items {
            if item.tokens > max_file {
                checks.push(CheckResult {
                    name: "max-file".to_string(),
                    status: CheckStatus::Fail,
                    message: format!(
                        "{} uses {} tokens (cap {})",
                        item.path, item.tokens, max_file
                    ),
                    file: Some(item.path.clone()),
                });
            }
        }
    }

    for dup in &scan.duplicate_skills {
        checks.push(CheckResult {
            name: "duplicate-skill".to_string(),
            status: CheckStatus::Warn,
            message: format!("duplicate skill name '{dup}' detected"),
            file: None,
        });
    }

    for dup in &scan.duplicate_mcp_servers {
        checks.push(CheckResult {
            name: "duplicate-mcp-server".to_string(),
            status: CheckStatus::Warn,
            message: format!("duplicate MCP server name '{dup}' detected across configs"),
            file: None,
        });
    }

    if !scan.duplicate_rule_blocks.is_empty() {
        checks.push(CheckResult {
            name: "duplicate-rule-blocks".to_string(),
            status: CheckStatus::Warn,
            message: format!(
                "{} duplicate rule block(s) across files (~{} reclaimable tokens)",
                scan.duplicate_rule_blocks.len(),
                scan.reclaimable_tokens
            ),
            file: None,
        });
    }

    for path in &scan.missing_skill_frontmatter {
        checks.push(CheckResult {
            name: "missing-skill-frontmatter".to_string(),
            status: CheckStatus::Warn,
            message: format!("missing name/description frontmatter in {path}"),
            file: Some(path.clone()),
        });
    }

    for secret in &scan.secret_findings {
        checks.push(CheckResult {
            name: "plaintext-secret".to_string(),
            status: CheckStatus::Fail,
            message: format!(
                "possible hardcoded secret in '{}' (prefix '{}...', value redacted)",
                secret.key, secret.prefix
            ),
            file: Some(secret.path.clone()),
        });
    }

    let mut items = scan.items.clone();
    items.sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.path.cmp(&b.path)));
    let server_breakdown = compute_static_server_breakdown(&scan.items);

    BudgetEvaluation {
        preset,
        max_rules,
        max_other,
        max_total: overrides.max_total,
        max_file: overrides.max_file,
        rules_tokens,
        skills_tokens,
        mcp_tokens,
        other_tokens,
        total_tokens,
        rules_utilization_pct,
        other_utilization_pct,
        total_utilization_pct,
        mcp_server_count: scan.mcp_server_count,
        server_breakdown,
        checks,
        items,
        duplicate_skills: scan.duplicate_skills.clone(),
        duplicate_mcp_servers: scan.duplicate_mcp_servers.clone(),
        duplicate_rule_blocks: scan.duplicate_rule_blocks.clone(),
        reclaimable_tokens: scan.reclaimable_tokens,
        missing_skill_frontmatter: scan.missing_skill_frontmatter.clone(),
        secret_findings: scan.secret_findings.clone(),
        baseline_diff: None,
        session_trace: None,
        cost_estimate: None,
    }
}

fn pct(used: usize, limit: usize) -> f64 {
    if limit == 0 {
        if used == 0 {
            0.0
        } else {
            100.0
        }
    } else {
        (used as f64 / limit as f64) * 100.0
    }
}

fn budget_check(name: &str, used: usize, limit: usize) -> CheckResult {
    let util = pct(used, limit);
    let (status, message) = if used > limit {
        (
            CheckStatus::Fail,
            format!("{used} / {limit} tokens ({util:.1}%) exceeds budget"),
        )
    } else if util >= 85.0 {
        (
            CheckStatus::Warn,
            format!("{used} / {limit} tokens ({util:.1}%) approaching budget"),
        )
    } else {
        (
            CheckStatus::Pass,
            format!("{used} / {limit} tokens ({util:.1}%)"),
        )
    };
    CheckResult {
        name: name.to_string(),
        status,
        message,
        file: None,
    }
}


/// Configuration for USD context-burn and reclaimable-savings estimation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CostConfig {
    pub cost_per_1m_usd: f64,
    pub turns_per_day: usize,
    pub workdays_per_month: usize,
    pub devs: usize,
}

/// Estimated recurring USD cost of always-on context and duplicate-rule savings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CostEstimate {
    pub cost_per_1m_usd: f64,
    pub turns_per_day: usize,
    pub workdays_per_month: usize,
    pub devs: usize,
    pub per_turn_usd: f64,
    pub per_dev_month_usd: f64,
    pub team_month_usd: f64,
    pub reclaimable_dev_month_usd: f64,
    pub reclaimable_team_month_usd: f64,
}

pub fn compute_cost_estimate(
    total_tokens: usize,
    reclaimable_tokens: usize,
    cfg: &CostConfig,
) -> CostEstimate {
    let devs = cfg.devs.max(1);
    let per_turn_usd = (total_tokens as f64 / 1_000_000.0) * cfg.cost_per_1m_usd;
    let monthly_turns = (cfg.turns_per_day * cfg.workdays_per_month) as f64;
    let per_dev_month_usd = per_turn_usd * monthly_turns;
    let team_month_usd = per_dev_month_usd * (devs as f64);
    let reclaimable_per_turn = (reclaimable_tokens as f64 / 1_000_000.0) * cfg.cost_per_1m_usd;
    let reclaimable_dev_month_usd = reclaimable_per_turn * monthly_turns;
    let reclaimable_team_month_usd = reclaimable_dev_month_usd * (devs as f64);
    CostEstimate {
        cost_per_1m_usd: cfg.cost_per_1m_usd,
        turns_per_day: cfg.turns_per_day,
        workdays_per_month: cfg.workdays_per_month,
        devs,
        per_turn_usd,
        per_dev_month_usd,
        team_month_usd,
        reclaimable_dev_month_usd,
        reclaimable_team_month_usd,
    }
}

pub fn apply_cost_estimate(eval: &mut BudgetEvaluation, cfg: &CostConfig) {
    eval.cost_estimate = Some(compute_cost_estimate(
        eval.total_tokens,
        eval.reclaimable_tokens,
        cfg,
    ));
}
