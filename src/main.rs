use mcp_budget::{
    apply_baseline_diff, compute_baseline_diff, evaluate_budget, format_github, format_html,
    format_json, format_markdown, format_markdown_summary, format_text, format_text_summary,
    read_baseline, scan_path, write_baseline, BudgetOverrides, Preset, ScanOptions,
};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Text,
    Json,
    Markdown,
    Github,
    Html,
}

impl OutputFormat {
    fn parse(value: &str) -> Result<Self, String> {
        match value.to_ascii_lowercase().as_str() {
            "text" => Ok(OutputFormat::Text),
            "json" => Ok(OutputFormat::Json),
            "markdown" | "md" => Ok(OutputFormat::Markdown),
            "github" | "gha" => Ok(OutputFormat::Github),
            "html" => Ok(OutputFormat::Html),
            other => Err(format!(
                "unknown format '{other}' (expected text, json, markdown, github, or html)"
            )),
        }
    }
}

struct CliArgs {
    path: PathBuf,
    preset: Preset,
    format: OutputFormat,
    overrides: BudgetOverrides,
    ignore_dirs: Vec<String>,
    include_nested_agents: bool,
    summary_only: bool,
    strict: bool,
    write_baseline: Option<PathBuf>,
    baseline: Option<PathBuf>,
    max_delta: Option<usize>,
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
    --preset <NAME>             antigravity | claude-code | cursor (default: antigravity)\n\
    --format <FMT>              text | json | markdown | github | html (default: text)\n\
    --max-rules <N>             Override rules token budget\n\
    --max-other <N>             Override skills + MCP token budget\n\
    --max-total <N>             Enforce combined total token budget\n\
    --max-file <N>              Enforce per-file token cap\n\
    --tokens-per-mcp-server <N> Default token estimate per MCP server (default: 800)\n\
    --top <N>                   Show top N items (default: 10)\n\
    --ignore <PATTERN>          Skip directory name or path substring (repeatable)\n\
    --include-nested-agents     Include AGENTS.md/CLAUDE.md/GEMINI.md inside skills/\n\
    --write-baseline <PATH>     Write deterministic baseline JSON snapshot\n\
    --baseline <PATH>           Compare current scan against baseline JSON snapshot\n\
    --max-delta <N>             Fail if total token delta vs baseline exceeds N\n\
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
    let mut preset = Preset::Antigravity;
    let mut format = OutputFormat::Text;
    let mut overrides = BudgetOverrides::default();
    let mut ignore_dirs = Vec::new();
    let mut include_nested_agents = false;
    let mut summary_only = false;
    let mut strict = false;
    let mut write_baseline_path: Option<PathBuf> = None;
    let mut baseline_path: Option<PathBuf> = None;
    let mut max_delta: Option<usize> = None;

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
            "--preset" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --preset".to_string())?;
                preset = Preset::parse(&val)?;
            }
            "--format" => {
                let val = args
                    .next()
                    .ok_or_else(|| "missing value for --format".to_string())?;
                format = OutputFormat::parse(&val)?;
            }
            "--max-rules" => {
                overrides.max_rules = Some(parse_usize_arg("--max-rules", args.next())?);
            }
            "--max-other" => {
                overrides.max_other = Some(parse_usize_arg("--max-other", args.next())?);
            }
            "--max-total" => {
                overrides.max_total = Some(parse_usize_arg("--max-total", args.next())?);
            }
            "--max-file" => {
                overrides.max_file = Some(parse_usize_arg("--max-file", args.next())?);
            }
            "--tokens-per-mcp-server" => {
                overrides.tokens_per_mcp_server =
                    parse_usize_arg("--tokens-per-mcp-server", args.next())?;
            }
            "--top" => {
                overrides.top = parse_usize_arg("--top", args.next())?;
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

    if max_delta.is_some() && baseline_path.is_none() {
        return Err("--max-delta requires --baseline <PATH>".to_string());
    }

    Ok(Some(CliArgs {
        path: path.unwrap_or_else(|| PathBuf::from(".")),
        preset,
        format,
        overrides,
        ignore_dirs,
        include_nested_agents,
        summary_only,
        strict,
        write_baseline: write_baseline_path,
        baseline: baseline_path,
        max_delta,
    }))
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

    if !cli.path.exists() {
        eprintln!("error: path '{}' does not exist", cli.path.display());
        return ExitCode::from(2);
    }

    let scan = scan_path(
        &cli.path,
        &ScanOptions {
            tokens_per_mcp_server: cli.overrides.tokens_per_mcp_server,
            ignore_dirs: cli.ignore_dirs,
            include_nested_agents: cli.include_nested_agents,
        },
    );
    let mut eval = evaluate_budget(&scan, cli.preset, &cli.overrides);

    if let Some(baseline_path) = &cli.baseline {
        let snapshot = match read_baseline(baseline_path) {
            Ok(snap) => snap,
            Err(err) => {
                eprintln!("error: {err}");
                return ExitCode::from(2);
            }
        };
        let diff = compute_baseline_diff(&snapshot, &eval);
        apply_baseline_diff(&mut eval, diff, cli.max_delta);
    }

    if let Some(write_path) = &cli.write_baseline {
        if let Err(err) = write_baseline(write_path, &eval) {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    }

    let output = match cli.format {
        OutputFormat::Text => {
            if cli.summary_only {
                format_text_summary(&eval, cli.strict, cli.overrides.top)
            } else {
                format_text(&eval, cli.strict, cli.overrides.top)
            }
        }
        OutputFormat::Json => format_json(&eval, cli.strict, cli.overrides.top),
        OutputFormat::Markdown => {
            if cli.summary_only {
                format_markdown_summary(&eval, cli.strict, cli.overrides.top)
            } else {
                format_markdown(&eval, cli.strict, cli.overrides.top)
            }
        }
        OutputFormat::Github => format_github(&eval, cli.strict),
        OutputFormat::Html => format_html(&eval, cli.strict, cli.overrides.top),
    };
    print!("{output}");

    ExitCode::from(eval.exit_code(cli.strict) as u8)
}
