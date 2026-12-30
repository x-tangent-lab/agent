# ADR 0002: Centralized Ask-Everything Permission Harness

Scope: Explains why `agent` configures every CLI to prompt before every action and evaluates a single fail-closed permission engine centrally instead of translating rules into each CLI's native settings format.

## Status

Accepted

## Context

Claude Code, Codex, and Antigravity each ship incompatible native permission systems: different config file schemas, different glob and command-matching semantics, workspace-local overrides, and persistent "always allow" writes into the user's home directory. Translating a unified rule table into three native formats produces subtle behavioral drift across CLIs and exposes callers to bypasses whenever one CLI changes its matcher syntax.

## Decision

1. **Ask before everything**: Every CLI is launched in its strictest prompt-everything configuration (Claude Code `--settings={"permissions":{"ask":["*"]}}` with `--setting-sources=user` and `--permission-prompt-tool=stdio`; Codex `approvalPolicy: "untrusted"` with `sandbox: "danger-full-access"` and `default_tools_approval_mode: "prompt"` on attached MCP servers; Antigravity `toolPermission: "strict"` in `.gemini/antigravity-cli/settings.json`, session mode `default`, and `PreToolUse` deny hooks in `.gemini/config/hooks.json` for tools that do not prompt).
2. **One pure policy engine (`Permissions::decide`)**: Every intercepted request is normalized to a shared `Action` (`Read`, `Look`, `Write`, `Command`, `Fetch`, `Search`, `Mcp`, `Other`) and evaluated with order-independent strictest-wins precedence (`Deny > Ask > Allow`). Empty rules allow nothing—not even reading the workspace.
3. **Fail-closed parsing and ambiguity handling**:
   - Commands match prefix words only when strictly plain (no shell operators, expansions, redirections, comments, or leading `VAR=val`).
   - URLs with backslashes, whitespace, control chars, multiple `@`, malformed brackets, or trailing double dots never match domain allow rules.
   - Directory searches (`Action::Look`) inherit any `Deny`/`Ask` rule on paths inside that directory.
   - Ambiguous or unnamed targets (empty paths/commands/tools, or concurrent distinct Codex MCP calls on one server) fail closed and never match targeted allow rules.
4. **Session-scoped approvals only**: `Decision::AllowAlways` is remembered strictly in memory inside `Session` (and only for named actions); each CLI always receives its one-shot allow/deny reply so nothing leaks into persistent user settings.
5. **Binary web search and subagents**: Because some CLIs cannot prompt before web search or subagent spawning, `search` and `subagents` are explicit booleans (`false` by default) enforced uniformly across all three CLIs.

## Alternatives Considered

- **Compile `Permissions` into native CLI rule files**: rejected because semantics diverge across CLIs (shell splitting, path normalization, rule precedence, persistent state), making cross-CLI guarantees impossible to audit.
- **Add glob syntax or dynamic callbacks inside `Permissions`**: deferred; callers needing dynamic or runtime-state policies can pass `rules = []` in `Mode::Chat` and decide every `Event::Permission` directly.

## Consequences

- Permission behavior is identical and property-tested across all three CLIs.
- Antigravity requires an explicit isolated `Run::home` because `agent` atomically writes `.gemini/antigravity-cli/settings.json` and `.gemini/config/hooks.json` whole.
- `agent` intentionally does not confine what an allowed command does inside the OS; OS sandboxing remains an orthogonal layer outside `agent`'s scope.

## Reversal Threshold

Revisit only if a future upstream CLI provides per-session inline hooks or stops supporting prompt-everything control protocols.
