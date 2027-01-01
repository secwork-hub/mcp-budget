//! Project config (`.mcp-budget.json`) discovery, parsing, and generation.

use crate::budget::Preset;
use crate::json::{parse_json, JsonValue};
use std::fs;
use std::path::{Path, PathBuf};

pub const CONFIG_FILENAME: &str = ".mcp-budget.json";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectConfig {
    pub preset: Option<Preset>,
    pub format: Option<String>,
    pub max_rules: Option<usize>,
    pub max_other: Option<usize>,
    pub max_total: Option<usize>,
    pub max_file: Option<usize>,
    pub tokens_per_mcp_server: Option<usize>,
    pub top: Option<usize>,
    pub ignore: Option<Vec<String>>,
    pub include_nested_agents: Option<bool>,
    pub summary_only: Option<bool>,
    pub strict: Option<bool>,
    pub baseline: Option<String>,
    pub max_delta: Option<usize>,
    pub trace: Option<String>,
    pub max_injected: Option<usize>,
    pub cost_per_1m_usd: Option<f64>,
    pub turns_per_day: Option<usize>,
    pub devs: Option<usize>,
}

fn opt_pos_usize(key: &str, val: &JsonValue) -> Result<Option<usize>, String> {
    match opt_usize(key, val)? {
        Some(0) => Err(format!("config field '{key}' must be >= 1")),
        other => Ok(other),
    }
}

fn opt_nonneg_f64(key: &str, val: &JsonValue) -> Result<Option<f64>, String> {
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    let num = val
        .as_f64()
        .ok_or_else(|| format!("config field '{key}' must be a number"))?;
    if !num.is_finite() || num < 0.0 {
        return Err(format!("config field '{key}' must be finite and >= 0"));
    }
    Ok(Some(num))
}

fn opt_usize(key: &str, val: &JsonValue) -> Result<Option<usize>, String> {
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    val.as_usize()
        .map(Some)
        .ok_or_else(|| format!("config field '{key}' must be a non-negative integer"))
}

fn opt_bool(key: &str, val: &JsonValue) -> Result<Option<bool>, String> {
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    val.as_bool()
        .map(Some)
        .ok_or_else(|| format!("config field '{key}' must be a boolean"))
}

fn opt_string(key: &str, val: &JsonValue) -> Result<Option<String>, String> {
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    val.as_str()
        .map(|s| Some(s.to_string()))
        .ok_or_else(|| format!("config field '{key}' must be a string"))
}

fn opt_string_vec(key: &str, val: &JsonValue) -> Result<Option<Vec<String>>, String> {
    if matches!(val, JsonValue::Null) {
        return Ok(None);
    }
    let arr = val
        .as_array()
        .ok_or_else(|| format!("config field '{key}' must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("config field '{key}' entries must be strings"))?;
        out.push(s.to_string());
    }
    Ok(Some(out))
}

pub fn parse_config(content: &str) -> Result<ProjectConfig, String> {
    let root = parse_json(content).map_err(|e| format!("invalid config JSON: {e}"))?;
    let map = root
        .as_object()
        .ok_or_else(|| "config JSON root must be an object".to_string())?;

    let mut cfg = ProjectConfig::default();

    for (key, val) in map {
        match key.as_str() {
            "preset" => {
                cfg.preset = match opt_string("preset", val)? {
                    Some(raw) => Some(Preset::parse(&raw)?),
                    None => None,
                };
            }
            "format" => cfg.format = opt_string("format", val)?,
            "max_rules" => cfg.max_rules = opt_usize("max_rules", val)?,
            "max_other" => cfg.max_other = opt_usize("max_other", val)?,
            "max_total" => cfg.max_total = opt_usize("max_total", val)?,
            "max_file" => cfg.max_file = opt_usize("max_file", val)?,
            "tokens_per_mcp_server" => {
                cfg.tokens_per_mcp_server = opt_usize("tokens_per_mcp_server", val)?
            }
            "top" => cfg.top = opt_usize("top", val)?,
            "ignore" => cfg.ignore = opt_string_vec("ignore", val)?,
            "include_nested_agents" => {
                cfg.include_nested_agents = opt_bool("include_nested_agents", val)?
            }
            "summary_only" => cfg.summary_only = opt_bool("summary_only", val)?,
            "strict" => cfg.strict = opt_bool("strict", val)?,
            "baseline" => cfg.baseline = opt_string("baseline", val)?,
            "max_delta" => cfg.max_delta = opt_usize("max_delta", val)?,
            "trace" => cfg.trace = opt_string("trace", val)?,
            "max_injected" => cfg.max_injected = opt_usize("max_injected", val)?,
            "cost_per_1m_usd" => cfg.cost_per_1m_usd = opt_nonneg_f64("cost_per_1m_usd", val)?,
            "turns_per_day" => cfg.turns_per_day = opt_pos_usize("turns_per_day", val)?,
            "devs" => cfg.devs = opt_pos_usize("devs", val)?,
            other => return Err(format!("unknown config key '{other}'")),
        }
    }

    Ok(cfg)
}

pub fn read_config(path: &Path) -> Result<ProjectConfig, String> {
    let content = fs::read_to_string(path)
        .map_err(|e| format!("failed to read config '{}': {e}", path.display()))?;
    parse_config(&content)
        .map_err(|e| format!("invalid config '{}': {e}", path.display()))
}

pub fn discover_config(scan_path: &Path) -> Option<PathBuf> {
    let dir = if scan_path.is_dir() {
        scan_path
    } else {
        scan_path.parent()?
    };
    let candidate = dir.join(CONFIG_FILENAME);
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

pub fn resolve_config_baseline(config_path: &Path, baseline: &str) -> PathBuf {
    let p = Path::new(baseline);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    match config_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(p),
        _ => p.to_path_buf(),
    }
}

pub fn default_config_json() -> String {
    r#"{
  "preset": "antigravity",
  "format": "text",
  "max_rules": 20000,
  "max_other": 20000,
  "max_total": null,
  "max_file": null,
  "tokens_per_mcp_server": 800,
  "top": 10,
  "ignore": [],
  "include_nested_agents": false,
  "summary_only": false,
  "strict": false,
  "baseline": null,
  "max_delta": null,
  "trace": null,
  "max_injected": null,
  "cost_per_1m_usd": null,
  "turns_per_day": null,
  "devs": null
}
"#
    .to_string()
}

pub fn write_default_config(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create config directory '{}': {e}",
                    parent.display()
                )
            })?;
        }
    }
    fs::write(path, default_config_json())
        .map_err(|e| format!("failed to write config '{}': {e}", path.display()))
}
