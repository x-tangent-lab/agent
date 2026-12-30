# CLI, Configuration & JSONL Wire Reference

Complete reference for the `agent` command (`--features command`, built on `x-tangent-lab-clic`), its configuration schema, JSONL stdin/stdout wire protocol, exit codes, and per-CLI runtime footprint (`Needs`).

---

## Subcommands

`agent` layers TOML or JSON config files (`-c` / `--config`, repeatable, or `AGENT_CONFIG`), `AGENT_*` environment variables, and CLI flags or bare `key=value` overrides in order. Built-in `--help`, `--version`, `--unset`, `--interactive`, `--print-config`, `--print-default-config`, `--print-schema`, and `--completions` work across all subcommands.

| Subcommand | Description | Config Keys Used |
|---|---|---|
| `agent run` | Run a one-shot prompt (when `prompt` is set) or an interactive JSONL chat | All keys |
| `agent terminal` | Open the CLI's native terminal UI | `cli`, `program`, `arguments`, `env`, `cwd`, `home`, `conversation.{resume,fork,instructions,model,effort,mcp_servers}` |
| `agent status` | Offline binary, `--version`, and auth-mode probe | `cli`, `program`, `env`, `cwd`, `home` |
| `agent models` | Query available models and reasoning efforts | `cli`, `program`, `env`, `cwd`, `home` |
| `agent sessions list` | List saved sessions | `cli`, `program`, `env`, `cwd`, `home` |
| `agent sessions read --id <ID>` | Read normalized transcript (`Transcript`) | `cli`, `program`, `env`, `cwd`, `home`, `id` |
| `agent sessions fork --id <ID>` | Fork saved session into a new ID | `cli`, `program`, `env`, `cwd`, `home`, `id` |
| `agent sessions delete --id <ID>` | Delete saved session and return deleted `SessionFiles` | `cli`, `program`, `env`, `cwd`, `home`, `id` |
| `agent sessions files --id <ID>` | Inspect exact on-disk paths and total `size_bytes` | `cli`, `program`, `env`, `cwd`, `home`, `id` |
| `agent account` | Read account sign-in status and plan limits | `cli`, `program`, `env`, `cwd`, `home` |
| `agent sign-in` *(experimental)* | Sign in the account of `home` | `cli`, `program`, `env`, `cwd`, `home` |
| `agent sign-out` | Sign out the account of `home` | `cli`, `program`, `env`, `cwd`, `home` |

---

## Configuration Schema

Every key matches the Rust library types (`Run` and `Conversation`) under the same names. Unknown keys are rejected.

| Key | Type | Default | Description |
|---|---|---|---|
| `cli` | `claude-code` \| `codex` \| `antigravity` | Required | Coding agent CLI to speak to |
| `program` | String | `claude` / `codex` / `agy` | Binary name on `PATH` (no `/`) or path resolved relative to its config file / CWD |
| `arguments` | List of strings | `[]` | Extra CLI-native arguments appended after library arguments |
| `[env]` | Table of strings | `{}` | Environment variables added or overridden for the child |
| `cwd` | Path | Command CWD | Conversation working directory (resolved relative to config file / CWD) |
| `home` | Path | Process `HOME` | Isolated home directory (required for Antigravity; strips `Needs::elsewhere`) |
| `prompt` | String (`-p`) | `None` (chat) | Single prompt for a one-shot run |
| `conversation.resume` | String (`--resume`, `-r`) | `None` | Earlier conversation ID to resume |
| `conversation.fork` | Bool (`--fork-session`) | `false` | Fork the resumed session into a new ID |
| `conversation.instructions` | String (`--instructions`) | `None` | Additional instructions for the agent |
| `conversation.model` | String (`--model`, `-m`) | CLI default | Model name |
| `conversation.effort` | String (`--effort`, `-e`) | CLI default | Reasoning effort level |
| `conversation.stream` | `blocks` \| `deltas` \| `both` (`--stream`) | `blocks` | Delivery mode for text and thinking events |
| `[conversation.mcp_servers.<name>]` | Table (`--mcp-servers`) | `{}` | `transport = "stdio"` (`command`, `args`, `env`) or `transport = "http"` (`url`, `headers`) |
| `conversation.output_schema` | JSON Schema (`--output-schema`) | `None` | JSON Schema constraining the final response (TOML table or inline JSON) |
| `conversation.permissions` | `"everything"` or table (`--permissions`) | Restricted, empty | `search` (bool), `subagents` (bool), and named `[conversation.permissions.rules.<name>]` |
| `conversation.permissions.rules.<name>` | Table | — | `kind` (`read`\|`write`\|`command`\|`fetch`\|`mcp`), `decision` (`allow`\|`ask`\|`deny`), and kind-matching target (`path`, `command`, `domain`, `server`/`tool`) |
| `[conversation.used]` | Table (`--used`) | All `0` | Seed token counts (`input`, `cached`, `stored`, `output`) for resumed Claude/Antigravity sessions |

- Rule `path` values stay relative to `cwd`, not to the config file that wrote them.
- Top-level aliases (`-r`/`--resume`, `--fork-session`, `--instructions`, `-m`/`--model`, `-e`/`--effort`, `--stream`, `--mcp-servers`, `--output-schema`, `--permissions`, `--used`) are non-exclusive: canonical `--conversation.*`, `[conversation]` config tables, and `AGENT_CONVERSATION__*` env vars work alongside them.

---

## JSONL Wire Protocol (`agent run`)

### Output Events (`stdout`, one JSON line per event)

| Line | Meaning |
|---|---|
| `{"conversation":"0b0d"}` | Conversation ID (emitted once, and again if it changes). |
| `{"text":"Jupiter."}` | Complete text block (omitted when `stream = "deltas"`). |
| `{"text-delta":"Jup"}` | Incremental text chunk (omitted when `stream = "blocks"`). |
| `{"thinking":"…"}` | Complete reasoning block (omitted when `stream = "deltas"`). |
| `{"thinking-delta":"…"}` | Incremental reasoning chunk (omitted when `stream = "blocks"`). |
| `{"tool-call":{"id":"t1","action":{"command":"cargo test"},"name":"Bash","input":{…},"diffs":[…]}}` | Tool call start with unified `action`, native `name`/`input`, and optional `diffs`. |
| `{"tool-result":{"id":"t1","output":"…","failed":false}}` | Tool call completion. |
| `{"permission":{"id":"p1","action":{"command":"rm -r build"},"tool":"Bash","input":{…}}}` | Permission prompt awaiting `answer` with matching `id`. |
| `{"question":{"id":"q1","questions":[{…}]}}` | Agent question awaiting `reply` with matching `id`. |
| `{"cancelled":{"request":"p1"}}` | Pending permission or question cancelled by the CLI. |
| `{"usage":{"input":12,"cached":0,"stored":0,"output":3}}` | Cumulative conversation tokens. |
| `{"context":{"used":9341,"size":200000}}` | Context window occupancy. |
| `{"plan":{"steps":[{"description":"Run tests","status":"in-progress"}]}}` | Current agent plan/checklist. |
| `{"ended":"done"}` | Turn end: `"done"`, `"interrupted"`, `{"session-not-found":"…"}`, `{"auth-required":"…"}`, or `{"failed":"…"}`. |
| `{"other":…}` | Unmapped CLI message or non-JSON line. |

### Input Requests (`stdin` in chat mode, one JSON line per request)

| Line | Action |
|---|---|
| `{"message":"…"}` | Start a turn with plain text. |
| `{"send":{"content":[{"text":"…"},{"image":{"data":"…","media_type":"image/png"}}]}}` | Start a turn with multimodal text and base64 image blocks. |
| `{"answer":{"request":"p1","decision":"allow"}}` | Answer a permission (`allow`, `allow-always`, or `deny`). |
| `{"reply":{"request":"q1","answers":{"choice":["Yes"]}}}` | Reply to a question (omit `answers` or set `null` to decline). |
| `{"set-model":"opus"}` | Switch model for subsequent turns. |
| `{"set-effort":"high"}` | Switch reasoning effort for subsequent turns. |
| `"interrupt"` | Interrupt the active turn. |

- Blank lines on stdin are ignored; malformed lines print `agent: not a request: …` on stderr and the chat continues.
- Closing stdin lets active and queued turns finish cleanly while denying any subsequent permission/question prompts.
- One-shot runs do not read stdin. Program stderr passes straight through to command stderr.

### Errand & Query Outputs (`stdout`, single JSON line)

- `agent status`: `{"cli":"…","program":"…","installed":true,"version":"…","auth":"subscription"|"signed-out"|{"api-key":{"source":"…","warning":"…"}}}`
- `agent models`: `[{"id":"…","name":"…","description":"…","efforts":[…],"default_effort":"…","is_default":true}]`
- `agent sessions list|read|fork|delete|files`: JSON array/object of `SessionInfo`, `Transcript`, `{"id":"…"}`, or `SessionFiles`.
- `agent account` / `sign-out` / `sign-in`: `"signed-in"`, `"signed-out"`, `{"api-key":{"source":"…","warning":"…"}}`, or `{"limits":[{"covers":null,"window_minutes":10080,"used":0.12,"resets_at":1797029510}]}`. `sign-in` prints `{"link":{"url":"…","code":"…"|null}}` first and reads one line from stdin when `code` is `null`.

---

## Exit Codes

| Code | Meaning |
|---|---|
| `0` | Success (`agent status`, `models`, `sessions`, errands, or child exited 0). |
| Child status / `128 + sig` | `agent run` and `agent terminal` propagate the child's exit code or Unix signal number. |
| `1` | Config syntax/deserialization/validation error (with `clic` provenance) or `Error::ErrandFailed`. |
| `2` | CLI usage error (unknown flag or subcommand). |
| `125` | Failed to spawn program, refused run (`MissingHome`, `UnsupportedScreen`), or broken stdout pipe. |

---

## CLI Runtime Footprint (`Cli::needs`)

| Field | Claude Code | Codex | Antigravity |
|---|---|---|---|
| `destinations` (subscription) | `api.anthropic.com:443`, `platform.claude.com:443` | `chatgpt.com:443`, `auth.openai.com:443` | `daily-cloudcode-pa.googleapis.com:443`, `oauth2.googleapis.com:443`, `www.googleapis.com:443` |
| `api_destinations` | `api.anthropic.com:443` | `api.openai.com:443` | `generativelanguage.googleapis.com:443` |
| `api_key_env` | `ANTHROPIC_API_KEY` | `OPENAI_API_KEY` | `GEMINI_API_KEY`, `GOOGLE_API_KEY` |
| `login` | `.claude/.credentials.json` | `.codex/auth.json` | `.gemini/antigravity-cli/antigravity-oauth-token` |
| `conversations` | `.claude/projects` | `.codex/sessions` | `.gemini/antigravity-cli/conversations` |
| `settings` | `.claude/settings.json`, `.claude.json` | `.codex/config.toml`, `.codex/rules` | `.gemini/antigravity-cli/settings.json`, `.gemini/config/{config,hooks,mcp_config}.json` |
| `no_update` | `DISABLE_AUTOUPDATER=1` | *(none)* | `AGY_CLI_DISABLE_AUTO_UPDATE=true` |
| `elsewhere` (stripped when `home` is set) | `CLAUDE_CONFIG_DIR` | `CODEX_HOME` | `DBUS_SESSION_BUS_ADDRESS` |
