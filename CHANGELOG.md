# Changelog

All notable changes to `mcp-budget` are documented here.

## v1.0.0 (2027-01-01)
- First stable release: zero external Rust dependencies (`std` only), `63/63` tests passing, prebuilt Linux/Windows `x86_64` binaries with `SHA256SUMS.txt`.
- Added `CHANGELOG.md` and `CONTRIBUTING.md`.

## v0.9.0 (2027-01-01)
- Added `--format gitlab-cq` (`gitlab` / `codequality`) emitting Code Climate JSON for GitLab `artifacts:reports:codequality` with 16-hex FNV-1a fingerprints and `blocker` / `critical` / `major` severities.
- Added `cost_per_1m_usd`, `turns_per_day`, and `devs` fields to `.mcp-budget.json`.

## v0.8.0 (2027-01-01)
- Added `--cost-per-1m <USD>`, `--turns-per-day <N>`, and `--devs <N>` USD context burn & team savings estimator across `text`, `json`, `markdown`, `html`, and `action.yml`.

## v0.7.0 (2027-01-01)
- Added `--format sarif` (SARIF 2.1.0) for GitHub Code Scanning / Security tab with rule catalog, `strict`-aware levels, `relatedLocations` for duplicate rule blocks, redacted secret prefixes, and `sarif-file` input in `action.yml`.

## v0.6.0 (2027-01-01)
- Added cross-file duplicate rule block detection (`DuplicateRuleBlock` + `reclaimable_tokens`, `duplicate-rule-blocks` warn check) across all formatters.

## v0.5.0
- Added `--trace` session trace JSON/JSONL comparison and static vs injected per-server MCP breakdown.

## v0.4.0
- Added `.mcp-budget.json` auto-discovery and `--init-config`.

## v0.3.0
- Added `--write-baseline`, `--baseline` PR diff mode, and `--max-delta` gate.

## v0.2.0
- Added `--ignore`, nested-agents guard, `--format html`, and `--summary-only`.

## v0.1.0
- Initial CLI, GitHub Action, presets (`antigravity`, `claude-code`, `cursor`), and redacted secret-prefix checks.
