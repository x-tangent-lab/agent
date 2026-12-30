# ADR 0003: Uniform Cross-CLI Surface (Every Backend or None)

Scope: Explains why `agent` exposes only capabilities realizable across Claude Code, Codex, and Antigravity, bridges per-backend wire gaps internally, and refuses to read or copy CLI credentials.

## Status

Accepted

## Context

Coding-agent CLIs expose overlapping features with wildly inconsistent wire formats and vendor-only extras (such as dollar cost reporting on Claude Code alone, per-turn vs. cumulative token counters, separate one-shot subcommands like `codex exec` and `agy --print`, and differing approval response schemas). Exposing single-vendor fields or keeping a generic unvalidated protocol target forces every caller to branch on backend identity—defeating the purpose of a unified interface.

## Decision

1. **Every CLI or none**: Public types, options, and events expose only capabilities that work across Claude Code, Codex, and Antigravity (for example, dollar costs and permission denial-reason text are intentionally omitted because not all three CLIs carry them). Unmapped wire messages pass through transparently as `Event::Other(Value)`.
2. **One chat transport for both `OneShot` and `Chat`**: One-shot runs reuse each CLI's structured chat transport (`claude --print` stream-json, `codex app-server`, `agy acp`) with one prompt and automatic denial of asked permissions/questions—avoiding drift against simplified one-shot CLI flags (`codex exec`, `agy --print`).
3. **Bridge behavioral gaps internally**:
   - Cumulative `Usage` is accumulated across turns for Claude Code and Antigravity (starting from `Conversation::used` on resume), while Codex's thread-wide totals are passed through directly.
   - `Event::Text` / `TextDelta`, `Thinking` / `ThinkingDelta`, `ToolCall` with unified `Action` and `Diff`s, `Context`, `Plan`, `Question`, `Cancelled`, and typed `End::{SessionNotFound, AuthRequired}` are normalized uniformly across all three adapters.
   - Saved session management (`sessions`, `session_read`, `session_fork`, `session_delete`, `session_files`), model discovery (`Models`), and offline `Run::status` present identical Rust types across disk-backed Claude Code and RPC-backed Codex/Antigravity.
4. **No generic public ACP target**: ACP remains strictly internal to Antigravity's `agy acp` adapter rather than a separate public `Cli` variant, keeping the contract tightly tested against real binaries.
5. **Never read or copy credentials**: Login tokens stay in the home folder where each CLI stores them. Single-use OAuth refresh tokens are never copied across homes (which logs both copies out), and `Needs::elsewhere` strips redirect env vars (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `DBUS_SESSION_BUS_ADDRESS`) when `Run::home` is set.

## Alternatives Considered

- **Expose vendor-specific optional fields (`Option<VendorExtras>`)**: rejected because it leaks backend identity into every caller and creates a sprawling compatibility surface.
- **Route one-shot runs through `codex exec` and `agy --print`**: rejected because `agy --print` lacks custom instructions and `codex exec` diverges from `codex app-server` approval and event semantics.

## Consequences

- Callers write one integration against `Session` or `Run` and swap `Cli::{ClaudeCode, Codex, Antigravity}` cleanly.
- Upstream experimental/beta wire formats (`codex app-server`, `claude --print /usage`, `agy usage --json`) require running the opt-in live contract suite (`tests/contract.rs`) before upgrading wrapped binaries.

## Reversal Threshold

Revisit if a fourth coding-agent CLI is added to `Cli` (which is `#[non_exhaustive]`): any newly added public field or event must work across all supported CLIs.
