# Contributing

`mcp-budget` keeps a strict **zero external dependencies** policy (`[dependencies]` in `Cargo.toml` stays empty).

## Local checks

```bash
cargo test -q
cargo clippy --all-targets -- -D warnings
cargo build --release
```

## Pull Request workflow

1. Branch from `main` (do not push directly to `main`).
2. Add tests in `tests/budget_tests.rs` for any new flag, config key, or output format.
3. Never emit raw secret values in any formatter (`text`, `json`, `markdown`, `github`, `html`, `sarif`, `gitlab-cq`).
4. Open a PR and verify GitHub Actions `CI` passes.
