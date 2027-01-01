# mcp-budget

**Zero-dependency Rust CLI and GitHub Action to budget AI agent context.**

Every always-on rule file (`AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.cursor/rules/*`), skill catalog entry (`SKILL.md`), and MCP server definition competes for your agent's context window. Over time, silent bloat degrades instruction following, spikes latency, and wastes tokens—and stray plaintext API keys end up checked into MCP config files.

`mcp-budget` scans your repository offline using **pure Rust `std` (0 external dependencies)**, estimates token usage deterministically across English, Cyrillic, CJK, JSON, and code, flags duplicates and missing frontmatter, and catches hardcoded secret prefixes with **strict value redaction**.

## Privacy & Zero-Dependency Guarantee

- **0 external crates** in `Cargo.toml` — auditable pure Rust standard library only.
- **Offline by design** — no telemetry, no network calls, no LLM API requests.
- **Strict secret redaction** — when checking MCP `env`/`headers` for prefixes (`sk-`, `ghp_`, `glpat-`, `AIza`, `xoxb-`, `Bearer `), `mcp-budget` only records the file path, JSON key name, and matched prefix. **Secret values are never stored, logged, or emitted** in any output format.

## Install

Build from source:

```bash
cargo install --path .
```

Or download a prebuilt binary from [GitHub Releases](https://github.com/secwork-hub/mcp-budget/releases) (Linux `x86_64` and Windows `x86_64` with `SHA256SUMS.txt`).

## CLI Usage

```bash
mcp-budget [PATH] [OPTIONS]
```

Common examples:

```bash
# Scan current repo with default Antigravity preset
mcp-budget

# Enforce Claude Code preset and fail on warnings
mcp-budget . --preset claude-code --strict

# Ignore extra directories and show compact summary
mcp-budget . --ignore tools --ignore .hermes --summary-only

# Generate a self-contained dark-mode HTML dashboard
mcp-budget . --format html > budget.html

# Include nested AGENTS.md/CLAUDE.md/GEMINI.md inside skills/
mcp-budget . --include-nested-agents

# Emit Markdown report for PR comments / GITHUB_STEP_SUMMARY
mcp-budget . --preset cursor --format markdown

# Emit machine-readable JSON with custom caps
mcp-budget . --format json --max-rules 10000 --max-total 30000 --max-file 4000

# Emit GitHub Actions workflow annotations
mcp-budget . --format github

# Write a deterministic baseline snapshot for PR diff mode
mcp-budget . --write-baseline baseline.json

# Compare current repo against baseline and fail if total token delta exceeds 200
mcp-budget . --baseline baseline.json --max-delta 200 --format markdown

# Compare static inventory against a JSON or JSONL session trace and cap injected tokens
mcp-budget . --trace session.jsonl --max-injected 12000 --format markdown

# Cap static & trace per-server MCP breakdown output
mcp-budget . --trace session.jsonl --top-servers 5

# Generate a default .mcp-budget.json config file (or print to stdout with '-')
mcp-budget --init-config .mcp-budget.json
mcp-budget --init-config -

# Use an explicit config file or disable .mcp-budget.json auto-discovery
mcp-budget . --config custom-budget.json
mcp-budget . --no-config
```

### Options

| Flag | Description | Default |
| --- | --- | --- |
| `--config <PATH>` | Load JSON config from `PATH` (disables auto-discovery) | Auto-discovered `.mcp-budget.json` |
| `--no-config` | Disable auto-discovery of `.mcp-budget.json` | `false` |
| `--init-config <PATH\|->` | Write default `.mcp-budget.json` template (stdout for `-`) | — |
| `--preset <NAME>` | `antigravity`, `claude-code`, or `cursor` | `antigravity` |
| `--format <FMT>` | `text`, `json`, `markdown`, `github`, or `html` | `text` |
| `--max-rules <N>` | Override rules token budget | Preset default |
| `--max-other <N>` | Override skills + MCP token budget | Preset default |
| `--max-total <N>` | Enforce combined total token budget | None |
| `--max-file <N>` | Enforce per-file token cap | None |
| `--tokens-per-mcp-server <N>` | Fallback estimate per MCP server (when no `mcp/<server>/*.json` schemas exist) | `800` |
| `--top <N>` | Show top `N` context consumers | `10` |
| `--top-servers <N>` | Show top `N` MCP servers in per-server breakdown | `--top` |
| `--ignore <PATTERN>` | Skip directory name or path substring (repeatable) | None |
| `--include-nested-agents` | Include `AGENTS.md`/`CLAUDE.md`/`GEMINI.md` inside `skills/` directories | `false` |
| `--write-baseline <PATH>` | Write deterministic baseline JSON snapshot | None |
| `--baseline <PATH>` | Compare current scan against baseline JSON snapshot | None |
| `--max-delta <N>` | Fail (exit code `1`) if total token delta vs baseline exceeds `N` | None |
| `--trace <PATH>` | Compare static inventory against a JSON/JSONL session trace | None |
| `--max-injected <N>` | Fail (exit code `1`) if session-injected tokens exceed `N` | None |
| `--summary-only` | Show totals, top items, and check counts only (`text`/`markdown`) | `false` |
| `--strict` | Treat warnings as errors (exit code `1`) | `false` |
| `-V`, `--version` | Print version | — |
| `-h`, `--help` | Print help | — |

### Exit Codes

- `0` — Pass (or warnings only without `--strict`)
- `1` — Budget failure, per-file cap violation, redacted plaintext secret finding, or warning with `--strict`
- `2` — CLI usage error or missing path

## Project Config (`.mcp-budget.json`)

When scanning a directory without `--config` or `--no-config`, `mcp-budget` automatically checks for `.mcp-budget.json` in the target directory (or the parent directory when scanning a single file). **CLI flags always override config file values**, and config file values override built-in defaults.

Generate a starter config with:

```bash
mcp-budget --init-config .mcp-budget.json
```

Supported JSON keys (all optional; `null` is treated as unset; unknown keys are rejected):

```json
{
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
  "max_injected": null
}
```

## Session Trace Comparison & Per-Server MCP Breakdown

Pass `--trace <PATH>` with either a JSONL log (one JSON record per line, skipping blank lines) or a single JSON object/array trace to measure actual session-injected context against your static repository inventory:

- **System/developer instructions** — tokens from `role == "system"|"developer"`, `type == "system"`, or string/array `system` fields.
- **Tool/MCP schemas** — tokens from `tools`, `tool_definitions`, `functions`, or `mcp_servers` fields, including total definitions and unique tool names.
- **Injection ratio & lazy loading** — compares `total_injected_tokens` to static inventory `total_tokens`, and counts how many static items were referenced in the trace vs stayed on-demand/skipped.
- **Per-server MCP breakdown** — groups static MCP configs and trace tools by server prefix (`mcp__<server>__<tool>`, `mcp_<server>_<tool>`, `<server>__<tool>`, `<server>:<tool>`, or `unscoped`), sorted descending by tokens across `text`, `markdown`, `json`, and `html`.
- **Budget gate (`--max-injected <N>`)** — fails with exit code `1` (and emits a GitHub Actions error annotation in `--format github`) when `total_injected_tokens > N`.

## Presets

| Preset | Rules Budget | Other Budget (Skills + MCP) |
| --- | ---: | ---: |
| `antigravity` | `20,000` | `20,000` |
| `claude-code` | `15,000` | `30,000` |
| `cursor` | `12,000` | `25,000` |

## What Gets Scanned

- **Rules:** `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `.cursorrules`, `.cursor/rules/*.md|*.mdc`, `.gemini/**/rules/*.md`, `.claude/rules/*.md`, `rules/*.md` (`AGENTS.md`, `CLAUDE.md`, and `GEMINI.md` nested inside `skills/` are skipped by default unless `--include-nested-agents` is passed)
- **Skills:** `**/SKILL.md` (parses YAML frontmatter `name:` and `description:` for catalog tokens vs. full body tokens; detects duplicate skill names and missing frontmatter)
- **MCP Configs:** `mcp.json`, `.mcp.json`, `mcp_config.json`, `claude_desktop_config.json`, `.cursor/mcp.json`, `.gemini/**/mcp_config.json` (counts `mcpServers`, detects duplicate server names across configs, uses nearby `mcp/<server>/*.json` schema tokens if present or `--tokens-per-mcp-server` otherwise, and scans `env`/`headers` for hardcoded secret prefixes)

Noisy directories are skipped automatically: `.git`, `node_modules`, `target`, `dist`, `build`, `.venv`, `__pycache__`, `.backups`, `backups`, `vendor`, `third_party`, `fixtures`, `.next`, `.nuxt`, `.cache`, `coverage`.

## Output Examples

### `--format markdown`

```markdown
## mcp-budget Report (`antigravity` — **PASS**)

| Category | Tokens | Budget | Utilization |
| --- | ---: | ---: | ---: |
| Rules | 1240 | 20000 | 6.2% |
| Other (Skills + MCP) | 1648 | 20000 | 8.2% |
| Skills (catalog) | 48 | — | — |
| MCP (2 server(s)) | 1600 | — | — |
| **Total** | **2888** | — | — |
```

### `--format github`

```text
::notice title=mcp-budget%3Arules-budget::1240 / 20000 tokens (6.2%)
::error file=mcp.json,title=mcp-budget%3Aplaintext-secret::possible hardcoded secret in 'api.env.API_KEY' (prefix 'sk-...', value redacted)
```

### `--format json`

```json
{
  "preset": "antigravity",
  "strict": false,
  "status": "pass",
  "exit_code": 0,
  "totals": {
    "rules_tokens": 1240,
    "max_rules": 20000,
    "rules_utilization_pct": 6.2,
    "skills_tokens": 48,
    "mcp_tokens": 1600,
    "mcp_server_count": 2,
    "other_tokens": 1648,
    "max_other": 20000,
    "other_utilization_pct": 8.2,
    "total_tokens": 2888,
    "max_total": null,
    "total_utilization_pct": null
  },
  "checks": [],
  "secret_findings": [],
  "duplicate_skills": [],
  "duplicate_mcp_servers": [],
  "missing_skill_frontmatter": [],
  "server_breakdown": [],
  "baseline_diff": null,
  "session_trace": null,
  "items": []
}
```

### `--format html`

Self-contained dark-mode HTML5 dashboard with zero JavaScript, zero external URLs or fonts, strict HTML escaping, secret redaction, budget progress bars, top offenders table, and check diagnostics table.

## GitHub Action

```yaml
name: Context Budget
on:
  pull_request:

jobs:
  budget:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: secwork-hub/mcp-budget@v0.5.0
        with:
          preset: antigravity
          format: markdown
          ignore: "tools,.hermes"
          baseline: "baseline.json"
          max-delta: "200"
          trace: "session.jsonl"
          max-injected: "12000"
          strict: "true"
```

## License

MIT — see [LICENSE](LICENSE).


## Duplicate Rule Blocks (v0.6.0)

Strips YAML frontmatter, flags paragraphs (`>=48` chars, `>=12` tokens) duplicated across 2+ rule files, reports `reclaimable_tokens` in all formatters, and emits a `duplicate-rule-blocks` warning check.


## SARIF 2.1.0 / GitHub Code Scanning (v0.7.0)

```bash
mcp-budget . --format sarif > mcp-budget.sarif
```

Emits SARIF 2.1.0 with rule metadata, `error`/`warning` levels (strict-aware), primary `locations` and `relatedLocations` for cross-file duplicate rule blocks, and redacted secret-prefix findings.


## Estimated Context Burn in USD (v0.8.0)

```bash
mcp-budget . --cost-per-1m 3.0 --turns-per-day 50 --devs 5 --format markdown
```

Calculates per-turn, per-dev/month, and team/month context burn plus reclaimable duplicate-rule savings in `text`, `json`, `markdown`, and `html`.


## GitLab Code Quality (v0.9.0)

```yaml
mcp-budget:
  script:
    - mcp-budget . --format gitlab-cq > gl-code-quality-report.json
  artifacts:
    reports:
      codequality: gl-code-quality-report.json
```

Emits deterministic Code Climate JSON (`blocker` for secret prefixes, `critical`/`major` for budget & duplicate-rule issues) with 16-hex FNV-1a fingerprints. Also supports `cost_per_1m_usd`, `turns_per_day`, and `devs` in `.mcp-budget.json`.


## Stability (v1.0.0)

See [CHANGELOG.md](CHANGELOG.md) and [CONTRIBUTING.md](CONTRIBUTING.md). Zero external crates, `63/63` tests passing.


## IDE Diagnostics (`v1.1.0`)

```bash
mcp-budget . --format diagnostics > mcp-budget-diagnostics.json
```
