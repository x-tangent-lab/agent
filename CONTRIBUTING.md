# Contributing to `agent`

## Contribution Mode: Issues Only

`agent` is **open source, not open contribution**.

- **Welcome:** bug reports, upstream CLI protocol-break reports, edge-case reproductions, security reports (via [SECURITY.md](SECURITY.md)), and scoped feature proposals filed through [GitHub Issues](https://github.com/x-tangent-lab/agent/issues).
- **Not accepted:** external pull requests. Pull request creation is restricted to repository collaborators in GitHub settings so changes stay small, consistent, and tightly reviewed.

You are always free to fork and modify `agent` under the terms of `MIT OR Apache-2.0`.

## Filing a High-Signal Issue

Use the structured issue templates under `.github/ISSUE_TEMPLATE/`:

1. **Bug reports:** include the exact `agent` version, upstream CLI name and `--version` (`claude`, `codex`, or `agy`), OS/kernel/toolchain, affected surface (sans-I/O `Session`/`Errand`/`Models`, `Permissions` rules, saved sessions, process runner `Run`, `serde`, or the `agent` CLI), minimal configuration or Rust reproduction, actual behavior, and expected behavior.
2. **Feature requests:** describe the concrete cross-CLI capability (realizable across Claude Code, Codex, and Antigravity) that cannot be expressed cleanly today and why it belongs inside `agent`'s scope.
3. **Security bugs:** never file a public issue; follow [SECURITY.md](SECURITY.md).
