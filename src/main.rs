use mcp_budget::{
    apply_baseline_diff, apply_cost_estimate, apply_session_trace, compute_baseline_diff,
    default_config_json,
    discover_config, evaluate_budget, format_diagnostics, format_github, format_gitlab_codequality,
    format_html_with_servers,
    format_json_with_servers, format_markdown_summary_with_servers, format_markdown_with_servers, format_sarif,
    format_text_summary_with_servers, format_text_with_servers, read_baseline, read_config,
    read_session_trace, resolve_config_baseline, scan_path, write_baseline, write_default_config,
    BudgetOverrides, CostConfig, Preset, ProjectConfig, ScanOptions,
};
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Text,
    Json,
    Markdown,
    Github,
    Html,
    Sarif,
    GitlabCq,
    Diagnostics,
}

impl OutputFormat {
    fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "text" => Ok(OutputFormat::Text),
            "json" => Ok(OutputFormat::Json),
            "markdown" | "md" => Ok(OutputFormat::Markdown),
            "github" | "gha" => Ok(OutputFormat::Github),
            "html" => Ok(OutputFormat::Html),
            "sarif" => Ok(OutputFormat::Sarif),
            "gitlab-cq" | "gitlab" | "codequality" => Ok(OutputFormat::GitlabCq),
            "diagnostics" | "ide" => Ok(OutputFormat::Diagnostics),
            other => Err(format!(
                "unknown format '{other}' (expected text, json, markdown, github, html, sarif, gitlab-cq, or diagnostics)"
            )),
        }
    }
}

struct CliArgs {
    path: PathBuf,
    preset: Option<Preset>,
    format: Option<OutputFormat>,
    max_rules: Option<usize>,
    max_other: Option<usize>,
    max_total: Option<usize>,
    max_file: Option<usize>,
    tokens_per_mcp_server: Option<usize>,
    top: Option<usize>,
    top_servers: Option<usize>,
    ignore_dirs: Vec<String>,
    include_nested_agents: bool,
    summary_only: bool,
    strict: bool,
    write_baseline: Option<PathBuf>,
    baseline: Option<PathBuf>,
    max_delta: Option<usize>,
    trace: Option<PathBuf>,
    max_injected: Option<usize>,
    config: Option<PathBuf>,
    no_config: bool,
    init_config: Option<String>,
    cost_per_1m: Option<f64>,
    turns_per_day: Option<usize>,
    devs: Option<usize>,
}

fn print_help() {
    println!(
        "mcp-budget {}\n\
Zero-dependency CLI to budget AI agent context (rules, skills, and MCP servers).\n\n\
USAGE:\n\
    mcp-budget [PATH] [OPTIONS]\n\n\
ARGS:\n\
    [PATH]                      Directory to scan (default: .)\n\n\
OPTIONS:\n\
    --config <PATH>             Load JSON config from PATH (disables auto-discovery)\n\
    --no-config                 Disable auto-discovery of .mcp-budget.json\n\
    --init-config <PATH|->      Write default .mcp-budget.json template (or stdout for -)\n\
    --preset <NAME>             antigravity | claude-code | cursor (default: antigravity)\n\
    --format <FMT>              text | json | markdown | github | html | sarif | gitlab-cq | diagnostics (default: text)\n\
    --max-rules <N>             Override rules token budget\n\
    --max-other <N>             Override skills + MCP token budget\n\
    --max-total <N>             Enforce combined total token budget\n\
    --max-file <N>              Enforce per-file token cap\n\
    --tokens-per-mcp-server <N> Default token estimate per MCP server (default: 800)\n\
    --top <N>                   Show top N items (default: 10)\n\
    --top-servers <N>           Show top N MCP servers (default: --top)\n\
    --ignore <PATTERN>          Skip directory name or path substring (repeatable)\n\
    --include-nested-agents     Include AGENTS.md/CLAUDE.md/GEMINI.md inside skills/\n\
    --write-baseline <PATH>     Write deterministic baseline JSON snapshot\n\
    --baseline <PATH>           Compare current scan against baseline JSON snapshot\n\
    --max-delta <N>             Fail if total token delta vs baseline exceeds N\n\
    --trace <PATH>              Compare static inventory against JSON/JSONL session trace\n\
    --max-injected <N>          Fail if session-injected tokens exceed N\n\
    --cost-per-1m <USD>         Estimate monthly context burn in USD per 1M input tokens\n\
    --turns-per-day <N>         Turns per dev per workday for cost estimate (default: 50)\n\
    --devs <N>                  Team size for cost estimate (default: 1)\n\
    --summary-only              Show totals, top items, and check counts only (text/markdown)\n\
    --strict                    Treat warnings as errors (exit code 1)\n\
    -V, --version               Print version information\n\
    -h, --help                  Print help information",
        env!("CARGO_PKG_VERSION")
    );
}

fn parse_usize_arg(flag: &str, value: Option<String>) -> Result<usize, String> {
    let raw = value.ok_or_else(|| format!("missing value for {flag}"))?;
    raw.parse::<usize>()
        .map_err(|_| format!("invalid integer '{raw}' for {flag}"))
}

fn parse_args<I: IntoIterator<Item = String>>(iter: I) -> Result<Option<CliArgs>, String> {
    let mut args = iter.into_iter();
    let _bin = args.next();

    let mut path: Option<PathBuf> = None;
    let mut preset: Option<Preset> = None;
    let mut format: Option<OutputFormat> = None;
    let mut max_rules: Option<usize> = None;
    let mut max_other: Option<usize> = None;
    let mut max_total: Option<usize> = None;
    let mut max_file: Option<usize> = None;
    let mut tokens_per_mcp_server: Option<usize> = None;
    let mut top: Option<usize> = None;
    let mut top_servers: Option<usize> = None;
    let mut ignore_dirs = Vec::new();
    let mut include_nested_agents = false;
    let mut summary_only = false;
    let mut strict = false;
    let mut write_baseline_path: Option<PathBuf> = None;
    let mut baseline_path: Option<PathBuf> = None;
    let mut max_delta: Option<usize> = None;
    let mut trace_path: Option<PathBuf> = None;
    let mut max_injected: Option<usize> = None;
    let mut config_path: Option<PathBuf> = None;
    let mut no_config = false;
    let mut init_config: Option<String> = None;
    let mut cost_per_1m: Option<f64> = None;
    let mut turns_per_day: Option<usize> = None;
    let mut devs: Option<usize> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("mcp-budget {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "--config" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --config".to_string())?;
                config_path = Some(PathBuf::from(val));
            }
            "--no-config" => no_config = true,
            "--init-config" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --init-config".to_string())?;
                init_config = Some(val);
            }
            "--strict" => strict = true,
            "--include-nested-agents" => include_nested_agents = true,
            "--summary-only" => summary_only = true,
            "--ignore" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --ignore".to_string())?;
                ignore_dirs.push(val);
            }
            "--write-baseline" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --write-baseline".to_string())?;
                write_baseline_path = Some(PathBuf::from(val));
            }
            "--baseline" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --baseline".to_string())?;
                baseline_path = Some(PathBuf::from(val));
            }
            "--max-delta" => {
                max_delta = Some(parse_usize_arg("--max-delta", args.next())?);
            }
            "--trace" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --trace".to_string())?;
                trace_path = Some(PathBuf::from(val));
            }
            "--max-injected" => {
                max_injected = Some(parse_usize_arg("--max-injected", args.next())?);
            }
            "--preset" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --preset".to_string())?;
                preset = Some(Preset::parse(&val)?);
            }
            "--format" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --format".to_string())?;
                format = Some(OutputFormat::parse(&val)?);
            }
            "--max-rules" => {
                max_rules = Some(parse_usize_arg("--max-rules", args.next())?);
            }
            "--max-other" => {
                max_other = Some(parse_usize_arg("--max-other", args.next())?);
            }
            "--max-total" => {
                max_total = Some(parse_usize_arg("--max-total", args.next())?);
            }
            "--max-file" => {
                max_file = Some(parse_usize_arg("--max-file", args.next())?);
            }
            "--tokens-per-mcp-server" => {
                tokens_per_mcp_server = Some(parse_usize_arg(
                    "--tokens-per-mcp-server",
                    args.next(),
                )?);
            }
            "--top" => {
                top = Some(parse_usize_arg("--top", args.next())?);
            }
            "--top-servers" => {
                top_servers = Some(parse_usize_arg("--top-servers", args.next())?);
            }
            "--cost-per-1m" => {
                let raw = args.next().ok_or_else(|| "missing value for --cost-per-1m".to_string())?;
                let val: f64 = raw.parse().map_err(|_| format!("invalid float '{raw}' for --cost-per-1m"))?;
                if !val.is_finite() || val < 0.0 {
                    return Err(format!("invalid --cost-per-1m '{raw}' (must be finite and >= 0)"));
                }
                cost_per_1m = Some(val);
            }
            "--turns-per-day" => {
                let v = parse_usize_arg("--turns-per-day", args.next())?;
                if v == 0 {
                    return Err("--turns-per-day must be >= 1".to_string());
                }
                turns_per_day = Some(v);
            }
            "--devs" => {
                let v = parse_usize_arg("--devs", args.next())?;
                if v == 0 {
                    return Err("--devs must be >= 1".to_string());
                }
                devs = Some(v);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option '{other}'"));
            }
            positional => {
                if path.is_some() {
                    return Err(format!("unexpected extra argument '{positional}'"));
                }
                path = Some(PathBuf::from(positional));
            }
        }
    }

    if config_path.is_some() && no_config {
        return Err("cannot use --config and --no-config together".to_string());
    }

    Ok(Some(CliArgs {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        preset,
        format,
        max_rules,
        max_other,
        max_total,
        max_file,
        tokens_per_mcp_server,
        top,
        top_servers,
        ignore_dirs,
        include_nested_agents,
        summary_only,
        strict,
        write_baseline: write_baseline_path,
        baseline: baseline_path,
        max_delta,
        trace: trace_path,
        max_injected,
        config: config_path,
        no_config,
        init_config,
        cost_per_1m,
        turns_per_day,
        devs,
    }))
}

fn load_effective_config(cli: &CliArgs) -> Result<(Option<PathBuf>, ProjectConfig), String> {
    if cli.no_config {
        return Ok((None, ProjectConfig::default()));
    }
    if let Some(cfg_path) = &cli.config {
        let cfg = read_config(cfg_path)?;
        return Ok((Some(cfg_path.clone()), cfg));
    }
    if let Some(discovered) = discover_config(&cli.path) {
        let cfg = read_config(&discovered)?;
        return Ok((Some(discovered), cfg));
    }
    Ok((None, ProjectConfig::default()))
}

fn main() -> ExitCode {
    let cli = match parse_args(env::args()) {
        Ok(Some(args)) => args,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };

    if let Some(target) = &cli.init_config {
        if target == "-" {
            print!("{}", default_config_json());
            return ExitCode::SUCCESS;
        }
        let path = Path::new(target);
        if let Err(err) = write_default_config(path) {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
        return ExitCode::SUCCESS;
    }

    if !cli.path.exists() {
        eprintln!("error: path '{}' does not exist", cli.path.display());
        return ExitCode::from(2);
    }

    let (config_path, cfg) = match load_effective_config(&cli) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    };

    let cfg_format = match cfg.format.as_deref() {
        Some(raw) => match OutputFormat::parse(raw) {
            Ok(fmt) => Some(fmt),
            Err(err) => {
                eprintln!("error: invalid config format: {err}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let preset = cli.preset.or(cfg.preset).unwrap_or(Preset::Antigravity);
    let format = cli.format.or(cfg_format).unwrap_or(OutputFormat::Text);
    let defaults = BudgetOverrides::default();
    let overrides = BudgetOverrides {
        max_rules: cli.max_rules.or(cfg.max_rules),
        max_other: cli.max_other.or(cfg.max_other),
        max_total: cli.max_total.or(cfg.max_total),
        max_file: cli.max_file.or(cfg.max_file),
        tokens_per_mcp_server: cli
            .tokens_per_mcp_server
            .or(cfg.tokens_per_mcp_server)
            .unwrap_or(defaults.tokens_per_mcp_server),
        top: cli.top.or(cfg.top).unwrap_or(defaults.top),
    };
    let ignore_dirs = if !cli.ignore_dirs.is_empty() {
        cli.ignore_dirs
    } else {
        cfg.ignore.unwrap_or_default()
    };
    let include_nested_agents =
        cli.include_nested_agents || cfg.include_nested_agents.unwrap_or(false);
    let summary_only = cli.summary_only || cfg.summary_only.unwrap_or(false);
    let strict = cli.strict || cfg.strict.unwrap_or(false);
    let baseline = cli.baseline.or_else(|| {
        cfg.baseline.as_deref().map(|b| match &config_path {
            Some(cp) => resolve_config_baseline(cp, b),
            None => PathBuf::from(b),
        })
    });
    let max_delta = cli.max_delta.or(cfg.max_delta);
    let trace = cli.trace.or_else(|| {
        cfg.trace.as_deref().map(|t| match &config_path {
            Some(cp) => resolve_config_baseline(cp, t),
            None => PathBuf::from(t),
        })
    });
    let max_injected = cli.max_injected.or(cfg.max_injected);
    let top_servers = cli.top_servers.unwrap_or(overrides.top);

    if max_delta.is_some() && baseline.is_none() {
        eprintln!("error: --max-delta requires --baseline <PATH>");
        return ExitCode::from(2);
    }
    if max_injected.is_some() && trace.is_none() {
        eprintln!("error: --max-injected requires --trace <PATH>");
        return ExitCode::from(2);
    }

    let scan = scan_path(
        &cli.path,
        &ScanOptions {
            tokens_per_mcp_server: overrides.tokens_per_mcp_server,
            ignore_dirs,
            include_nested_agents,
        },
    );
    let mut eval = evaluate_budget(&scan, preset, &overrides);

    if let Some(baseline_path) = &baseline {
        let snapshot = match read_baseline(baseline_path) {
            Ok(snap) => snap,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(2);
            }
        };
        let diff = compute_baseline_diff(&snapshot, &eval);
        apply_baseline_diff(&mut eval, diff, max_delta);
    }

    if let Some(trace_path) = &trace {
        let trace_report = match read_session_trace(trace_path, &scan) {
            Ok(report) => report,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(2);
            }
        };
        apply_session_trace(&mut eval, trace_report, max_injected);
    }

    if let Some(write_path) = &cli.write_baseline {
        if let Err(err) = write_baseline(write_path, &eval) {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    }

    if let Some(rate) = cli.cost_per_1m.or(cfg.cost_per_1m_usd) {
        apply_cost_estimate(
            &mut eval,
            &CostConfig {
                cost_per_1m_usd: rate,
                turns_per_day: cli.turns_per_day.or(cfg.turns_per_day).unwrap_or(50),
                workdays_per_month: 22,
                devs: cli.devs.or(cfg.devs).unwrap_or(1),
            },
        );
    }

    let output = match format {
        OutputFormat::Text => {
            if summary_only {
                format_text_summary_with_servers(&eval, strict, overrides.top, top_servers)
            } else {
                format_text_with_servers(&eval, strict, overrides.top, top_servers)
            }
        }
        OutputFormat::Json => format_json_with_servers(&eval, strict, overrides.top, top_servers),
        OutputFormat::Markdown => {
            if summary_only {
                format_markdown_summary_with_servers(&eval, strict, overrides.top, top_servers)
            } else {
                format_markdown_with_servers(&eval, strict, overrides.top, top_servers)
            }
        }
        OutputFormat::Github => format_github(&eval, strict),
        OutputFormat::Sarif => format_sarif(&eval, strict),
        OutputFormat::GitlabCq => format_gitlab_codequality(&eval, strict),
        OutputFormat::Html => format_html_with_servers(&eval, strict, overrides.top, top_servers),
        OutputFormat::Diagnostics => format_diagnostics(&eval, strict),
    };
    print!("{output}");

    ExitCode::from(eval.exit_code(strict) as u8)
}
