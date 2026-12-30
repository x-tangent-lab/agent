# agent Documentation

Index of the guide, normative specification, CLI and JSONL wire reference, and architecture decision records for `agent`.

## Reading Path

- **Start here:** [`README.md`](../README.md) — overview, installation, architecture diagram, quick start, feature matrix, platform support, and CLI/ToS notes.
- **User guide & cookbook:** [`guide.md`](guide.md) — decision guide and end-to-end recipes for one-shot runs, streaming chats, permission rules, multimodal/MCP/structured outputs, saved sessions, sans-I/O embedding, and the `agent` CLI.
- **Normative specification:** [`spec.md`](spec.md) — complete contract for Claude Code, Codex, and Antigravity adapters, unified events, token accounting, centralized permissions, Unix process supervision, model/session/status APIs, and experimental account errands.

## Reference Manuals

| Document | Scope |
|---|---|
| [`reference/cli-and-jsonl.md`](reference/cli-and-jsonl.md) | Complete `agent` CLI subcommands, TOML/JSON/`AGENT_*`/flag schema, top-level remaps, JSONL event and request wire lines, errand outputs, exit codes, and `Needs` footprint table. |

## Architecture Decision Records

| ADR | Decision |
|---|---|
| [`adr/0001-sans-io-protocol-core-and-unix-process-supervision.md`](adr/0001-sans-io-protocol-core-and-unix-process-supervision.md) | Split pure byte-in/byte-out protocol state machines from non-blocking Linux (`pidfd`) and macOS (`kqueue`) process-group supervision with `/bin/sh` parent-death guards. |
| [`adr/0002-centralized-ask-everything-permission-harness.md`](adr/0002-centralized-ask-everything-permission-harness.md) | Run every CLI in strict ask-before-everything mode and evaluate one fail-closed, order-independent permission engine instead of translating rules into divergent vendor DSLs. |
| [`adr/0003-uniform-cross-cli-surface-every-backend-or-none.md`](adr/0003-uniform-cross-cli-surface-every-backend-or-none.md) | Expose only capabilities realizable across Claude Code, Codex, and Antigravity, bridge per-backend gaps internally, and never read or copy CLI login tokens. |
| [`adr/0004-minimal-default-library-opt-in-runner-serde-and-clic.md`](adr/0004-minimal-default-library-opt-in-runner-serde-and-clic.md) | Keep `default = []` (`serde_json` alone) and isolate the Unix runner (`run`), public serialization (`serde`), and `clic`-powered CLI (`command`) behind opt-in features. |

## Code, Agent Bundles & Policies

- **Rust crate:** [`crates/agent/src/lib.rs`](../crates/agent/src/lib.rs), [`crates/agent/src/main.rs`](../crates/agent/src/main.rs)
- **Repository CI description:** [`ci.cimple`](../ci.cimple)
- **Agent bundles:** [`llms.txt`](../llms.txt), [`llms-full.txt`](../llms-full.txt)
- **Policies:** [`CHANGELOG.md`](../CHANGELOG.md), [`CONTRIBUTING.md`](../CONTRIBUTING.md), [`GOVERNANCE.md`](../GOVERNANCE.md), [`SECURITY.md`](../SECURITY.md)
