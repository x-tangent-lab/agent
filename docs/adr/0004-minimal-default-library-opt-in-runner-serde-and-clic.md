# ADR 0004: Minimal Default Library with Opt-In Runner, Serde, and CLI

Scope: Explains why `x-tangent-lab-agent` sets `default = []` (`serde_json` alone) and places process supervision (`run`), public config/event serialization (`serde`), and the `clic`-powered `agent` CLI (`command`) behind opt-in Cargo features.

## Status

Accepted

## Context

`agent` serves three distinct audiences:

1. **Sans-I/O protocol embedders** supervising CLI processes inside their own runtime, sandbox, or event loop, who want minimal compile times and zero OS/CLI dependencies.
2. **Rust applications** wanting ready-made non-blocking process supervision (`Run`, `Speaker`, `Running`, `Doing`) and/or `serde` serialization of `Conversation`, `Event`, `Request`, and session types without pulling a CLI argument parser.
3. **Shell scripts, CI pipelines, and non-Rust callers** installing the standalone `agent` binary (`agent run`, `agent terminal`, `agent status`, `agent models`, `agent sessions`, account errands) with layered TOML/JSON configs, `AGENT_*` env vars, flags, and JSONL stdio.

Bundling `clic` and `rustix` in default features penalizes every library consumer with binary-only dependencies and complicates future SemVer commitments because removing default features is a breaking change.

## Decision

1. **Minimal default build (`default = []`)**: Default features expose the full sans-I/O protocol layer (`Session`, `Errand`, `Models`, `Permissions`, `Needs`, `Cli::screen`, and session parsers) depending solely on `serde_json`.
2. **Three orthogonal opt-in features**:
   - `run`: enables `Run`, `Speaker`, `Running`, `Doing`, and Unix process supervision via `rustix` (Linux and macOS only).
   - `serde`: enables symmetric `Serialize`/`Deserialize` on public configuration, event, request, model, session, and account types without pulling `clic`.
   - `command` (implies `run` and `serde`): builds the `agent` binary (`doc = false`) on `x-tangent-lab-clic` with TOML/JSON config layering, `AGENT_*` environment variables, interactive prompts, shell completions, and non-exclusive top-level CLI remaps (`-m`, `-e`, `-r`, `-p`, `--fork-session`, etc.).
3. **Library-first CLI parity**: The `agent` command holds every option under the same names as `Run` and `Conversation`, reuses `agent`'s `Rule` serde validation directly, and adds no agent capability that the library cannot perform.
4. **Virtual workspace packaging**: The repository lives under `crates/agent/` publishing `x-tangent-lab-agent` (`[lib] name = "agent"`, `[[bin]] name = "agent"`) with an explicit `include` allowlist keeping recorded test fixtures and Python stand-ins out of the `.crate` archive.

## Alternatives Considered

- **Enable `run` and `command` by default**: rejected because downstream library crates would unconditionally compile `clic`, `toml`, `winnow`, `syn`, and proc-macros when they only need `agent`'s library API.
- **Split `agent` and `agent-cli` into separate published crates**: rejected because keeping one crate with `[[bin]] required-features = ["command"]` guarantees exact lockstep parity between library and CLI versions while keeping `cargo install x-tangent-lab-agent --features command` straightforward.

## Consequences

- `cargo tree --no-default-features` stays at 5 total crates (`serde_json` and its small helpers).
- CI verifies every feature tier (`default`, `serde`, `run`, `command`, `--all-features`) on both Linux and macOS, plus static `x86_64-unknown-linux-musl` builds and `cargo package`.

## Reversal Threshold

Feature flags are additive in `1.x`; default features must stay settled before `v1.0.0`.
