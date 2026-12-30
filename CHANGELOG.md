# Changelog

Notable changes to `agent` across its sans-I/O coding-agent protocol library, permission engine, Unix process runner, serialization layer, and optional CLI command.

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning 2.0.0](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-30

Initial public pre-release.

### Added
- **Unified sans-I/O protocol core (`x-tangent-lab-agent`, `default = []`):** Pure portable Rust adapters (`Session`, `Errand`, `Models`, `Permissions`, `Needs`, `Cli::screen`, and session parsers) depending solely on `serde_json` for **Claude Code** (`claude --print` stream-json), **Codex** (`codex app-server`), and **Antigravity** (`agy acp` v1).
- **Rich normalized events and controls:** Unified `Event` stream across all three CLIs covering conversation IDs, selectable streaming (`Stream::{Blocks, Deltas, Both}`), tool calls with shared `Action` classifications and structured `Diff`s, permissions, structured `Question`s, `Cancelled` request notifications, cumulative `Usage`, context window `Context`, `Plan` steps, and typed `End::{Done, Interrupted, SessionNotFound, AuthRequired, Failed}` outcomes; supports multimodal `Message` (`Content::{Text, Image}`), named `McpServer::{Stdio, Http}`, conversation forking, `output_schema`, mid-chat `set_model`/`set_effort`, and interrupts.
- **Centralized ask-everything permission harness:** Runs every CLI in prompt-everything mode and enforces one order-independent, fail-closed policy engine (`Deny > Ask > Allow`, lexical path matching with `Action::Look` descendant checks, plain-command shell guards, strict URL host parsing, fail-closed MCP matching, session-scoped `AllowAlways`, and boolean `search`/`subagents` gates).
- **Linux and macOS process supervision (`--features run`):** Non-blocking `poll` carrier using `pidfd_open` on Linux 5.3+ and `kqueue` `EVFILT_PROC` on macOS, isolated process groups with `/bin/sh` parent-death guards, atomic isolated home writes with `Needs::elsewhere` scrubbing (including `DBUS_SESSION_BUS_ADDRESS` keyring isolation for Antigravity), >64 KiB Claude prompt file spilling, offline `Run::status`, `Run::models`, uniform saved session management (`sessions`, `session_read`, `session_fork`, `session_delete`, `session_files`), native terminal pass-through (`Run::terminal`), and account errands (`Read`, `SignOut`, and experimental `SignIn`).
- **Opt-in `serde` and `agent` CLI (`--features serde`, `--features command`):** Symmetric serialization without pulling `clic`, plus the `agent` CLI powered by `x-tangent-lab-clic` (`0.1.2`) with TOML/JSON config layering, `AGENT_*` env vars, non-exclusive top-level remaps (`-m`, `-e`, `-r`, `-p`, `--fork-session`), JSONL stdin/stdout chats, and shell completions.
- **Documentation & release hygiene:** `#![warn(missing_docs)]` rustdoc coverage, dual `MIT OR Apache-2.0` licensing, specification, user guide, CLI/JSONL reference, ADRs (`docs/`), architecture diagram, agent-readable bundles (`llms.txt`, `llms-full.txt`), `deny.toml` policy, GitHub-hosted Linux + macOS CI via pinned `cimple`, and keyless crates.io OIDC + SLSA-attested Linux (`x86_64-unknown-linux-musl`) and macOS (`aarch64-apple-darwin`) CLI binaries.
