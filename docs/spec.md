# agent Specification

Speak to the CLI of a coding agent through one interface, whichever CLI it is: Claude Code (`claude`), Codex (`codex`), or Antigravity (`agy`). Each CLI is driven through its structured program interface so its binary can be upgraded or swapped without rewriting callers.

## Scope

- **Two-level architecture**:
  - **Level 1 (sans-I/O, `default = []`)**: `Session`, `Errand`, `Models`, `Permissions`, `Needs`, `Cli::screen`, and session parsers translate caller intent into arguments, home files, and stdin bytes, and translate program output bytes into normalized events and outcomes. Zero processes are started and zero OS APIs are called.
  - **Level 2 (Unix runner, `--features run`)**: `Run`, `Speaker`, `Running`, and `Doing` start the CLI binary on Linux (5.3+) or macOS, carry bytes without blocking, isolate home folders, spill large Claude prompts to private temp files, and terminate the entire process group when a run ends, drops, or its caller dies.
- **Three supported CLIs**: Claude Code (`Cli::ClaudeCode`), Codex (`Cli::Codex`), and Antigravity (`Cli::Antigravity`).
- **Three interaction modes**: one-shot (`Mode::OneShot`), multi-turn interactive chat (`Mode::Chat`), and the CLI's native interactive terminal screen (`Run::terminal` / `Cli::screen`).
- **Uniform capabilities across all three CLIs**:
  - Centralized ask-everything permission policy (`Permissions`, `Rule`, `Covers`, `Ruling`, `Action`).
  - Cumulative conversation token accounting (`Usage`), context window occupancy (`Context`), and agent plans (`Plan`).
  - Selectable streaming (`Stream::{Blocks, Deltas, Both}`), multimodal messages (`Message`, `Content::{Text, Image}`), MCP server attachment (`McpServer::{Stdio, Http}`), conversation forking (`fork`), JSON Schema output constraints (`output_schema`), mid-chat model and effort switching (`set_model`, `set_effort`), structured agent questions (`Event::Question`), and request cancellation (`Event::Cancelled`).
  - Model and reasoning-effort discovery (`Models` / `Run::models`), offline CLI installation/version/auth probing (`Run::status`), saved session management (`Run::sessions`, `session_read`, `session_fork`, `session_delete`, `session_files`), and complete per-CLI environment/file footprints (`Needs`).
  - Account errands (`Errand` / `Run::errand`): `Read` (sign-in status and plan rate limits), `SignOut`, and **experimental** `SignIn`.
- **Explicitly out of scope**:
  - Run timeouts or cost budgets.
  - Observing or enforcing permissions inside `Run::terminal` (the native TUI asks the person directly).
  - OS sandboxing of commands allowed by permissions: an allowed command runs with whatever OS confinement surrounds the process.
  - Reading, storing, rotating, or copying login credentials across homes (Claude Code and Codex use single-use refresh tokens; copying a login file logs the other copy out).
  - Knowing anything about downstream callers or sandbox implementations.

---

## CLI Interfaces & Modes

### Structured Chat & One-Shot Transports

Both `Mode::OneShot` and `Mode::Chat` speak through each CLI's structured chat interface. A one-shot run is a single-message chat where asked permissions are denied and asked questions are declined automatically.

| CLI | Binary | Structured Interface | Unused One-Shot Form |
|---|---|---|---|
| Claude Code | `claude` | `claude --print --output-format=stream-json --input-format=stream-json --verbose` | Plain-text `claude --print` |
| Codex | `codex` | `codex app-server` (JSON-RPC lines) | `codex exec` |
| Antigravity | `agy` | `agy acp` (Agent Client Protocol v1 JSON-RPC lines) | `agy --print` (takes no custom instructions) |

### Account Errands

| CLI | Sign In *(experimental)* | Read Account & Limits | Sign Out |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude --print /usage --output-format=stream-json --verbose` | `claude auth logout` |
| Codex | `codex login --device-auth` | `codex app-server` (`account/read`, `account/rateLimits/read`) | `codex logout` |
| Antigravity | `agy acp --login` | `agy usage --json` | `agy acp` (`logout` RPC) |

Claude Code and Codex revoke logins server-side on sign-out, and Codex revokes the previous account on sign-in.

### Interface Stability & Upstream Caveats

- Claude Code documents stream-json print mode for scripting; permission control requests and interrupts match Anthropic's SDK wire format, and `/usage` in print mode is marked experimental upstream.
- Codex labels `codex app-server` experimental, its `untrusted` approval policy internal (accepted by `app-server`, rejected in `config.toml`), and `--device-auth` beta (requires enabling device login in ChatGPT security settings).
- Antigravity speaks published ACP v1; system prompt appending uses `_meta.antigravity.systemPrompt.append`, strict tool permissions and hooks are configured via home files written whole, and `agy usage --json` / sign-out RPC formats are undocumented upstream.
- Each CLI stores conversations under `Needs::conversations` and supports resuming by ID across working directories.
- Run the opt-in live contract test suite (`cargo test -p x-tangent-lab-agent --features run --test contract -- --ignored`) before upgrading any wrapped binary.

---

## Conversation Configuration

`Conversation` opens a session with ten optional settings:

| Field | Claude Code | Codex | Antigravity |
|---|---|---|---|
| `resume` | `--resume=<id>` | `thread/resume` (`excludeTurns: true`) | `session/resume` |
| `fork` (with `resume`) | `--fork-session` | `thread/fork` (`excludeTurns: true`) | `session/fork` |
| `instructions` | `--append-system-prompt=<text>` (spilled to `--append-system-prompt-file=<tmp>` in `Run` when > 64 KiB) | `developerInstructions` on thread open | `_meta.antigravity.systemPrompt.append` |
| `model` | `--model=<name>` | `model` on thread open | `session/set_config_option` (`model`) |
| `effort` | `--effort=<level>` | `config.model_reasoning_effort` | `session/set_config_option` (`thought_level`) |
| `stream` | Adds `--include-partial-messages` for `Deltas`/`Both` | Reads delta notifications alongside completed items | Emits chunk deltas while buffering full blocks |
| `mcp_servers` | `--mcp-config=<json>` + `--strict-mcp-config` | `config.mcp_servers` (each with `default_tools_approval_mode: "prompt"`) | `mcpServers` array on session open |
| `output_schema` | `--json-schema=<json>` (auto-allows internal `StructuredOutput`; emits `structured_output` as `Event::Text` if no text block appeared) | `outputSchema` on `turn/start` | Appended as JSON Schema instruction inside `_meta.antigravity.systemPrompt.append` |
| `permissions` | Ask-all harness + `Permissions::decide` | Ask-all harness + `Permissions::decide` | Ask-all harness + `Permissions::decide` |
| `used` | Seeded into cumulative `Usage` | Ignored (Codex reports thread-wide totals) | Seeded into cumulative `Usage` |

- `fork` has no effect when `resume` is `None`.
- Omitting `model` or `effort` leaves the choice to the CLI.
- `Permissions::default()` is `Permissions::Restricted { rules: [], search: false, subagents: false }`.

---

## Session Protocol (`Session`)

- `Session::new(cli, mode, &conversation, folder)` prepares arguments, required home files (Antigravity only), and protocol state without starting any process. `folder` is the conversation's working directory where relative rule paths resolve.
- **Opening & queuing**:
  - `Session::opening()` emits nothing for Claude Code, `initialize` + `initialized` + thread open for Codex, and `initialize` + session open (`protocolVersion: 1`, empty `clientCapabilities`) for Antigravity.
  - Messages (`Session::message`, `Session::send`) sent before Codex opens its thread or before Antigravity finishes opening and applying initial settings are queued in order and flushed once ready.
  - If opening or initial configuration fails, queued messages and pending interrupts are dropped, the session becomes permanently broken (dropping future messages without staying `busy()`), and `Event::Ended` is emitted with the classified failure.
- **Mid-chat controls (`Mode::Chat` only; no-op in `Mode::OneShot`)**:
  - `Session::set_model` / `Session::set_effort`: Claude Code sends `control_request` (`set_model` / `apply_flag_settings`); Codex stores overrides for subsequent `turn/start` requests; Antigravity sends `session/set_config_option` and queues new prompts until settled. If an Antigravity mid-chat config change fails while a turn is actively running, the error surfaces as `Event::Other` so pending permissions/questions on the active turn are never cancelled; if idle, it emits `Event::Ended`.
  - `Session::interrupt`: Claude Code sends a `control_request` `interrupt`; Codex sends `turn/interrupt` immediately if a turn is running or defers until `turn/started` (dropping the deferred interrupt if the turn fails to start); Antigravity sends `session/cancel` if running or queues it after pending prompts.
- **Chunked line framing & refusal of unsupported server requests**:
  - `Session::read(&[u8])` accepts arbitrarily split byte slices, scans newly arrived bytes in linear time, skips blank lines, and emits non-JSON lines as `Event::Other(Value::String(...))`.
  - Any program request that is neither a permission nor a user question is refused immediately (`"This request is not supported."`) and also emitted as `Event::Other` so the program never deadlocks waiting for an answer.
- **Shutdown hints**:
  - `Session::done_writing()` becomes `true` in `Mode::OneShot` once `Event::Ended` arrives, telling the caller to close stdin; it is always `false` in `Mode::Chat`.
  - `Session::busy()` reports whether queued messages or an unfinished turn remain.

---

## Unified Events & Token Accounting

### Event Variants

| Event | Semantics |
|---|---|
| `Conversation(String)` | Non-empty conversation ID emitted once on open and again if it changes. |
| `Text(String)` / `TextDelta(String)` | Complete text blocks and incremental chunks, filtered by `Stream::{Blocks, Deltas, Both}`. |
| `Thinking(String)` / `ThinkingDelta(String)` | Complete non-empty reasoning blocks and incremental chunks, filtered by `Stream`. |
| `ToolCall { id, action, name, input, diffs }` | Tool invocation start with unified `Action`, native name/input, and structured file `Diff`s (`path`, `old`/`new` or unified `patch`). |
| `ToolResult { id, output, failed }` | Completion of the matching `ToolCall`. |
| `Permission { id, action, tool, input }` | Action awaiting `Session::answer(id, Decision)` in `Mode::Chat`. |
| `Question { id, questions }` | Structured user question awaiting `Session::reply(id, Option<&BTreeMap<..>>)` in `Mode::Chat` (auto-declined in `Mode::OneShot`). |
| `Cancelled { request }` | Pending permission or question cancelled mid-turn (`control_cancel_request` / `serverRequest/resolved`) or when its turn ends. |
| `Usage(Usage)` | Cumulative conversation tokens (`input`, `cached`, `stored`, `output`). |
| `Context(Context)` | Current context window occupancy (`used` out of `size`). |
| `Plan(Plan)` | Agent checklist (`explanation` + `Vec<Step>` with `StepStatus::{Pending, InProgress, Done, Skipped, Failed}`). |
| `Ended(End)` | Turn end: `Done`, `Interrupted`, `SessionNotFound(String)`, `AuthRequired(String)`, or `Failed(String)`. |
| `Other(Value)` | Unmapped JSON message or non-JSON line passed through verbatim. |

### Token Accounting (`Usage`)

- `input` includes non-cached input tokens plus `cached` (cache reads) and `stored` (cache writes).
- `output` includes generated tokens plus model reasoning tokens.
- Claude Code and Antigravity report per-turn usage, which `Session` accumulates starting from `Conversation::used`.
- Codex reports cumulative thread-wide usage (even across resumes) and is forwarded directly without adding `Conversation::used`.
- Missing fields default to `0`; monetary costs are intentionally omitted.

---

## Centralized Permissions (`Permissions`)

`Permissions::Everything` allows all actions, tools, web search, and subagents without asking. `Permissions::Restricted { rules, search, subagents }` evaluates each intercepted `Action` against `folder`:

- **Precedence**: Among all rules covering an action, the strictest wins regardless of rule order: `Deny > Ask > Allow`. Uncovered actions resolve to `Ask` (prompted in `Mode::Chat`, denied in `Mode::OneShot`). Empty `rules` allows nothing—not even reading `folder`.
- **Read / Write (`Covers::Read`, `Covers::Write`)**: Paths normalize `.` and `..` lexically without following symlinks; relative paths start at `folder`. A path rule covers that file or directory subtree by whole path components (`secrets` does not cover `secrets-public`). Empty read/write paths match only untargeted rules (`None`). Multi-file `Action::Write` evaluates every path (defaulting uncovered paths to `Ask`) and takes the strictest; empty write lists resolve to `Ask`.
- **Looking (`Action::Look`)**: Evaluated against `Read` rules; any `Deny` or `Ask` `Read` rule on a path inside the searched directory also applies, so a folder containing a denied file cannot be listed or grepped.
- **Command (`Covers::Command`)**: Targeted prefix-word rules match only *plain* commands (quoted or unquoted words with zero shell operators, redirections, comments, expansions, globs, newlines, unclosed quotes, trailing `\`, or leading `VAR=val`). Non-plain commands match only untargeted `Command(None)` rules, and resolve to at least `Ask` whenever any targeted command rule denies or asks. Codex `<bash|sh|zsh> -c|-lc '<cmd>'` wrappers are unwrapped when plain before matching.
- **Fetch (`Covers::Fetch`)**: Domain rules match exact lowercase hosts and subdomains (ignoring port, userinfo, and a single trailing DNS root dot). Malformed/ambiguous URLs (backslashes, whitespace, control characters, multiple `@` in authority, malformed brackets, trailing `..`, or missing host) match only untargeted `Fetch(None)` rules and resolve to at least `Ask` whenever any targeted fetch rule denies or asks.
- **MCP (`Covers::Mcp`)**: Matches optional `server` and/or optional `tool`. Empty `server` or `tool` (including when Codex has multiple distinct active MCP tools on the same server) matches only rules omitting that part and resolves to at least `Ask` whenever any compatible rule denies or asks.
- **Web search & subagents**: Boolean gates (`false` by default), never asked.
- **CLI-internal actions**: Non-external tools (`ToolSearch`, `TodoWrite`, `EnterPlanMode`, `ExitPlanMode`, `Skill`, `StructuredOutput` on Claude; `list_permissions`, `update_steps`, kind `think` on Antigravity; plus subagent tools when `subagents == true`) are allowed automatically by the session.
- **Ask-everything setup per CLI**:
  - **Claude Code**: `--settings={"permissions":{"ask":["*"]}}`, `--setting-sources=user`, `--permission-mode=default`, `--permission-prompt-tool=stdio`, plus `--disallowed-tools=Agent,Task,TaskStop,ListAgents,SendMessage,Workflow` when `!subagents`.
  - **Codex**: `approvalPolicy: "untrusted"`, `sandbox: "danger-full-access"`, `config.web_search: "disabled"` when `!search`, `config.features: {"multi_agent": false, "multi_agent_v2": false}` when `!subagents`, and `default_tools_approval_mode: "prompt"` on every attached `mcp_servers` entry.
  - **Antigravity**: Atomically writes `.gemini/antigravity-cli/settings.json` (`{"toolPermission":"strict"}`) and `.gemini/config/hooks.json` (`PreToolUse` deny hooks for `search_web` when `!search`, subagent tools when `!subagents`, and `schedule` + `manage_task` `send_input` when `Restricted`), and sets session mode to `default`.
- **Answering requests**:
  - `Decision::AllowAlways` is remembered strictly in memory inside `Session` for named actions (`Action::Other` and empty targets are allowed once only).
  - Every CLI receives only its one-shot allow or deny response; persistent CLI allowlists are never modified.
  - Turning over a turn cancels any unanswered requests with `Event::Cancelled`.

---

## Unix Process Runner (`--features run`)

Supported strictly on **Linux 5.3+** (`pidfd_open` + `poll`) and **macOS** (`kqueue` `EVFILT_PROC` + `poll`); compiling `--features run` on unsupported targets fails with `compile_error!`.

- **Environment & isolation**: Applies `Needs::no_update`, overlays `Run::env`, sets `cwd`, and when `Run::home` is set sets `HOME` and removes every variable in `Needs::elsewhere` (including `DBUS_SESSION_BUS_ADDRESS` for Antigravity). Required session files (Antigravity) are written atomically via same-directory temp file + rename (skipped when byte-identical); omitting `Run::home` for Antigravity fails with `Error::MissingHome`.
- **Large Claude prompts**: When `Cli::ClaudeCode` receives `conversation.instructions` > 64 KiB, `Run::start` and `Run::terminal` spill the text to a `0o600` temporary file passed via `--append-system-prompt-file` and delete it on completion/drop.
- **Deadlock-free bidirectional I/O**: A dedicated carrier thread polls non-blocking child stdin/stdout, caller requests (`Speaker`), stop notifications, and child exit simultaneously. Neither a flooding child nor a child that stops reading stdin can deadlock the runner.
- **Clean chat shutdown**: Dropping `Speaker` lets queued and active turns finish before closing child stdin, while auto-denying pending/incoming permissions and declining questions. Dropping `Running` kills the entire process group immediately and joins the carrier thread before returning.
- **Zero orphan processes**: Every supervised child runs in its own process group alongside a `/bin/sh` parent-death guard in its own process group. The process group is killed before reaping the child leader on normal exit, on drop, and upon caller death (`SIGKILL`).
- **Terminal screen (`Run::terminal`)**: Passes `Cli::screen(&conversation)` plus `Run::arguments` in the caller's terminal and process group without writing ask-everything files. Rejects invalid `resume` IDs (leading `-` or path separators) on Codex, and rejects `instructions`, `fork` (with `resume`), or `mcp_servers` on Antigravity (`Error::UnsupportedScreen`).

---

## Models, Saved Sessions, Status & Account Errands

### Model Discovery (`Models`, `Run::models`)
Returns `Vec<ModelInfo>` (`id`, `name`, `description`, `efforts`, `default_effort`, `is_default`) from Claude Code `control_request` `initialize`, Codex `model/list` (excluding hidden models), and `agy models` (stripping terminal escapes/spinner frames).

### Saved Sessions (`sessions`, `Run::sessions`, `session_read`, `session_fork`, `session_delete`, `session_files`)
- `validate_session_id` rejects empty strings, `.`, `..`, leading `-`, `/`, `\`, `..` substrings, and `\0` before any filesystem or CLI call.
- `session_files(cli, home, id)` walks CLI-owned session files without following symlinks and sums `size_bytes`.
- **Claude Code**: Streams `.claude/projects/*/*.jsonl` line-by-line for metadata (computing per-session size directly from the known project directory), reads full transcripts (`parse_claude_transcript`), forks on disk with an RFC 4122 UUID v4 and rewritten `sessionId` plus non-symlink subdir copies, and deletes only owned non-symlink paths.
- **Codex**: Uses `codex app-server` (paginated `thread/list` following `nextCursor`, `thread/read` with `includeTurns: true`, `thread/fork`) and `codex delete --force <id>`.
- **Antigravity**: Uses `agy acp` (`session/list`, `session/load` replaying `session/update` chunks in exact order, `session/fork`) and `agy conversations clean --yes <id>`.

### CLI Status (`Run::status`)
Probes `<program> --version` offline and reports `AuthMode`: `ApiKey` (with `API_KEY_WARNING`) if any variable in `Needs::api_key_env` is non-empty, else `Subscription` if `<home>/<Needs::login>` exists, else `SignedOut`. Never reads credential file contents.

### Account Errands (`Errand`, `Run::errand`, `Doing`)
- `Operation::Read` reports `Outcome::Limits(Vec<Limit>)`, `Outcome::SignedOut`, or `Outcome::ApiKey` (when an API-key env var is active and no subscription limits exist).
- `Operation::SignOut` reports `Outcome::SignedOut`.
- `Operation::SignIn` *(experimental)* extracts the OAuth URL (`Link { url, code }`) and forwards a pasted code (`Doing::code`) when required (`code.is_none()`).

---

## Limits & Open Items

- **Process-group boundary**: A grandchild that creates its own process group or session (`setsid`) leaves the supervised process group and is not reaped automatically.
- **Lexical path rules**: `Permissions::decide` does not dereference filesystem symlinks.
- **Command working directory**: `Action::Command` carries the command line without a working directory (Claude Code and Antigravity do not report shell cwd in approval payloads; Codex includes `cwd` in raw `input`).
- **Unseen CLI actions**: Codex reads/fetches via shell commands; pre-existing Codex MCP servers outside `conversation.mcp_servers` skip prompting on read-only tools unless configured with `default_tools_approval_mode = "prompt"`; Antigravity runs workspace-local hooks (though strict mode still gates tool permissions).
- **Antigravity shared homes**: Because `agy` reads `.gemini/config/hooks.json` globally per home, concurrent runs sharing a home must share the same hook profile (`Everything` vs. `Restricted`, `search`, `subagents`); differing profiles need separate homes.
- **Codex workspace doc limit**: Codex truncates workspace `AGENTS.md` at 32 KiB by default (`project_doc_max_bytes`); pass larger instructions via `conversation.instructions` or `Run::arguments`.
- **Open live-verification items**:
  - End-to-end `Operation::SignIn` flows have not yet been verified to completion against all three real binaries (in particular whether `claude auth login` requires a PTY); treat `sign-in` as experimental.
  - Whether Antigravity truncates `_meta.antigravity.systemPrompt.append` past 48 KiB is checked by the 80 KiB marker test in `crates/agent/tests/contract.rs` when run live against `agy`.

---

## Crate & Repository Layout

- `Cargo.toml`: Virtual workspace root pinning all dependency versions (`x-tangent-lab-clic`, `rustix`, `serde`, `serde_json`).
- `crates/agent/Cargo.toml`: `x-tangent-lab-agent` (`[lib] name = "agent"`, `[[bin]] name = "agent"`, `default = []`, opt-in `run`, `serde`, `command`).
- `crates/agent/src/`:
  - `lib.rs`: Public shared types, `Error`, `Cli`, `Needs`, `Conversation`, `Event`, `Session`, `#![warn(missing_docs)]`.
  - `rules.rs`: `Permissions`, `Rule`, `Covers`, `Ruling`, `Action`, fail-closed matching, and optional `serde`.
  - `claude.rs`, `codex.rs`, `antigravity.rs`: Per-CLI protocol adapters, action normalizers, diff extractors, and errand parsers.
  - `account.rs`: `Errand`, `Operation`, `Link`, `Outcome`, `AuthMode`, `CliStatus`, terminal-escape stripping, RFC 3339 timestamp parser.
  - `models.rs`: `Models` and `ModelInfo`.
  - `sessions.rs`: `SessionInfo`, `Transcript`, `Turn`, `SessionFiles`, validation, parsers, and disk-backed Claude lifecycle.
  - `run.rs`: `Run`, `Request`, `Speaker`, `Running`, `Doing`, atomic home writes, and Claude >64 KiB prompt spilling (`run` feature).
  - `os.rs`: Linux `pidfd` / macOS `kqueue` non-blocking supervision and process-group guards (`run` feature).
  - `json.rs`: JSON string-field helper.
  - `main.rs`: `agent` CLI powered by `x-tangent-lab-clic` (`command` feature).
- `crates/agent/tests/`: Unit/property (`rules.rs`), handcrafted protocol (`chat.rs`), recorded chunk-split replays (`replay.rs`, `recorded/`), account/model parsing (`account.rs`), session lifecycle (`sessions.rs`), process runner (`run.rs`, `stand-in/`, `ticks/`), CLI integration (`command.rs`), and opt-in live contract suite (`contract.rs`).
