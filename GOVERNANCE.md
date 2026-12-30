# Governance

## Maintainers and Decision Authority

`agent` is maintained by `x-tangent-lab`. Maintainers own cross-CLI protocol normalization, permission policy invariants, process supervision boundaries, public library and CLI API stability, security response, and releases.

## Contribution Mode

`agent` operates in **`issues-only`** mode: source code is open and public issue reporting is welcome, while code changes are authored and merged exclusively by repository collaborators. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licensing

All crate sources, tests, scripts, and documentation in this repository are dual-licensed under **`MIT OR Apache-2.0`** ([LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE)).

## Versioning and Deprecations

- `agent` follows [Semantic Versioning 2.0.0](https://semver.org/).
- While in `0.x`, breaking library API, configuration, or CLI JSONL changes may occur across minor releases (`0.x` → `0.(x+1)`) and are called out explicitly in [CHANGELOG.md](CHANGELOG.md).
- Extensible public enums (`Cli`, `McpServer`, `Content`, `Event`, `End`, `StepStatus`, `Action`, `Covers`, `AuthMode`, `Operation`, `Outcome`, `Request`, `Error`) are marked `#[non_exhaustive]` so additive variants remain source-compatible.
- Once `1.0.0` is released, breaking removals require at least one release carrying explicit deprecation warnings (`#[deprecated]`) and a migration note in [CHANGELOG.md](CHANGELOG.md).
- The supported Rust compiler floor (`rust-version`) is continuously verified in CI.
