# agent

Speak to the CLI of a coding agent through one interface, whichever CLI it is: Claude Code, Codex, or Antigravity. Each CLI is used through an interface that it has for programs, so that its binary can be swapped for another version.

This describes the crate as it is on `main` on 28 December 2026.

## Scope

- It works at two levels. A session translates: it turns what the caller wants into arguments and bytes for the program of a CLI, and the bytes of that program into events. A run starts the program and carries those bytes itself.
- It speaks to Claude Code (Anthropic's `claude`), to Codex (OpenAI's `codex`) and to Antigravity (Google's `agy`).
- It speaks to each CLI in three modes: a one-shot run, of one prompt and one turn; a chat, of many turns, with permissions and interrupts; and the CLI's own screen, in the terminal of the caller.
- It decides what the agent may do, by rules that mean the same for every CLI.
- It counts the tokens that a conversation used, from its start, in the same way for every CLI.
- It does three errands on the account that a home folder holds, the same for Claude Code, Codex and Antigravity: sign in, read the account with the limits of its plan, and sign out.
- It says what the program of a CLI needs around it, whoever starts it: the subscription and API destinations it must reach, the API-key environment variables, the file that holds its login, the folder that holds its conversations, the settings and state files it creates under its home folder, the environment that keeps it from updating itself, and the variables that would put its settings or login elsewhere than under its home folder (including desktop keyring buses).
- It probes CLI installation, version, and authentication mode (`Run::status`, `agent status`), preferring subscriptions and warning when a pay-as-you-go API key is active.
- It manages saved sessions uniformly across all three CLIs (`Run::sessions`, `session_read`, `session_fork`, `session_delete`, `session_files`, and `agent sessions list|read|fork|delete|files`), normalizing transcripts into shared `Turn` / `Message` / `Event` types and exposing the exact on-disk files owned by each session.
- It does not limit how long a run takes.
- It does not see what happens in the screen of a CLI, and does not decide what the agent does there.
- It does not confine what an allowed command does: the command does all it does.
- It never reads a login. The login stays in the home folder, where the CLI writes it.
- It does not change the account of a home by itself, and does not copy a login from one home to another. Claude Code and Codex replace the token that renews a login each time they renew it, so two copies log each other out.
- It must not know what confines its program, or anything of a program that uses the crate. It is given a choice of CLI and bytes, and gives back arguments, bytes and events.

## Rules

### The interface of each CLI

A chat and a one-shot run both go through the interface that the CLI has for a chat. A one-shot run is a chat of one message that nobody answers.

| | Its program | Its interface for a chat and a one-shot run | Its form for one prompt, which the crate does not use |
|---|---|---|---|
| Claude Code | `claude` | `claude --print`, with its input and its output streamed: it reads and writes JSON lines | Its print mode with the prompt as plain text |
| Codex | `codex` | `codex app-server`: JSON-RPC messages, one per line | `codex exec` |
| Antigravity | `agy` | `agy acp`, the Agent Client Protocol in its version 1: JSON-RPC messages, one per line | `agy --print`, which takes no instructions for the agent |

An errand goes through these programs:

| | Sign in | Read | Sign out |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude --print /usage --output-format=stream-json --verbose`, which reports the usage of the plan | `claude auth logout` |
| Codex | `codex login --device-auth` | `codex app-server`, asked for the account (`account/read`) and for its limits (`account/rateLimits/read`) | `codex logout` |
| Antigravity | `agy acp --login` | `agy usage --json`, reporting plan quotas or sign-in status immediately | `agy acp`, with the `logout` request of the protocol |

How stable each interface is:

- Claude Code documents its print mode for scripts, with its input streamed too. It asks for permissions and takes interrupts with the messages that Anthropic's own SDK uses.
- Codex calls its app server experimental. Its policy for a folder that it does not trust is one that its source calls internal, and that its own settings file refuses: its app server takes it for a thread.
- Antigravity speaks version 1 of the Agent Client Protocol, which is a published protocol. The instructions for the agent go in a field of Antigravity's own.
- Antigravity reads its strict mode and its hooks from files of its home folder, which the library writes whole.
- Signing in and out are documented commands of each CLI, but for Antigravity's sign-out, which is the one of `agy acp`. What each prints is not documented.
- Codex documents its sign-in with a code as beta. An account turns it on in its security settings on ChatGPT.
- The limits of a plan come from Claude Code's report of usage in its print mode, which its SDK calls experimental, from two requests of Codex's app server, and from Antigravity's report of usage, whose lines Antigravity does not document.
- Each of the three keeps its conversations as files, in the folder that the library names, and resumes one by its id from any working folder. With the versions checked on 26 November 2026, each resumed a conversation from another folder than the one it took place in.
- The crate comes with a check against the real programs, to run before the binary of a CLI is swapped for another version. "Tests" says what it checks.

### The modes

- A one-shot run is one prompt and one turn. Nobody answers it, so what the rules ask for is denied.
- A chat is as many turns as the caller sends messages. The caller is asked what the rules ask for, and a turn can be interrupted.
- The screen is the CLI as a person starts it in a terminal. The person types and answers there, and the library sees nothing of it.

### What a conversation is opened with

A conversation takes place in the folder where its program starts. It is opened with ten things, and all can be left out.

| | Claude Code | Codex | Antigravity |
|---|---|---|---|
| `resume`: the id of an earlier conversation to go on with | `--resume=<id>` | `thread/resume` with the id, in place of `thread/start`. Codex is told not to send the turns of before again. | `session/resume` with the id, in place of `session/new` |
| `fork`: when `true` alongside `resume`, fork into a new conversation id | `--fork-session` | `thread/fork` in place of `thread/resume` | `session/fork` in place of `session/resume` |
| `instructions`: added to the ones that the CLI gives the agent | `--append-system-prompt=<text>` (or `--append-system-prompt-file=<path>` via a managed private temp file in `Run` when exceeding 64 KiB) | `developerInstructions` of the request that opens the thread | `_meta.antigravity.systemPrompt.append` of the request that opens the session |
| `model`: under the name the CLI knows it by | `--model=<name>` | `model` of the request that opens the thread | The option `model` of the session |
| `effort`: how hard the model thinks, under the name the CLI knows the level by | `--effort=<level>` | `config.model_reasoning_effort` of the request that opens the thread | The option `thought_level` of the session |
| `stream`: `blocks` (default), `deltas`, or `both` | Adds `--include-partial-messages` when `deltas` or `both` | Reads delta notifications alongside completed items | Emits chunk deltas while buffering complete blocks |
| `mcp_servers`: named `stdio` or `http` MCP servers attached to the conversation | `--mcp-config=<json>` and `--strict-mcp-config` | `config.mcp_servers` in the thread request (with `default_tools_approval_mode: "prompt"` on each entry so read-only MCP tools prompt too) | `mcpServers` array in the session request |
| `output_schema`: optional JSON Schema constraining the final response | `--json-schema=<json>` (auto-allows internal `StructuredOutput` and emits `structured_output` as `Event::Text` if no text block was emitted) | `outputSchema` on `turn/start` | Appended as a structured-output JSON Schema instruction in `_meta.antigravity.systemPrompt.append` (`agy acp` has no dedicated schema parameter) |

- Without `resume`, the conversation is new (`fork` has no effect without `resume`).
- Without `model` or `effort`, the choice is the CLI's.
- `permissions` says what the agent may do without asking. "What the agent may do" below says how.
- `used` holds the tokens that a resumed conversation used before. "The count of tokens" below says how.
- The request that opens an Antigravity session names no folder: the session is in the folder where the program runs.

### A session

- A session starts nothing and reads nothing by itself. The caller starts the program with the arguments of the session, writes to its standard input the bytes that the session gives, and passes what the program writes on its standard output to the session.
- A session is prepared for a CLI, a mode, a conversation and the folder of the conversation, from the root. The paths of the rules start at that folder.
- It gives the arguments to start the program with. Which binary to start is the caller's choice.
  - Claude Code: `--print`, `--output-format=stream-json`, `--verbose`, `--input-format=stream-json`, the four arguments that set it to ask, then those of the conversation.
  - Codex: `app-server`. What the conversation is opened with goes in the opening messages.
  - Antigravity: `acp`.
- It gives the files to write in the home folder of the program before it starts, each with its path from that folder and what it holds. Only Antigravity has some. The program needs a home folder of its own when there are any, since they take the place of what was there.
- It gives the opening: what to write once the program has started.
  - Claude Code: nothing.
  - Codex: `initialize`, `initialized`, then the request that opens the thread.
  - Antigravity: `initialize`, then the request that opens the session. The `initialize` names version 1 of the protocol, and no capability of the client.
- It gives the bytes that send a message, which starts a turn: plain text (`Session::message`) or structured multimodal content (`Session::send` with `Message` holding `Content::Text` and inline base64 `Content::Image` blocks, with `Content::image_bytes` for raw bytes). A one-shot run takes one message, its prompt.
- In a chat, it switches the model (`Session::set_model`) or reasoning effort (`Session::set_effort`) mid-conversation:
  - Claude Code: sends `control_request` `set_model` or `apply_flag_settings` (`effortLevel`).
  - Codex: stores overrides applied on subsequent `turn/start` requests.
  - Antigravity: sends `session/set_config_option` (`model` or `thought_level`) and holds subsequent prompts until settled.
  - In a one-shot run both return nothing.
- It holds what a program cannot take yet, and gives it once it can.
  - Codex takes a message once its thread is open. Messages that come before are held, and go in their order when Codex says that the thread is open.
  - Antigravity takes a message once its session is open and has taken each of its settings. Messages that come before are held, and go in their order.
  - Claude Code takes a message at once.
- When a thread or a session does not open, the messages that waited are dropped, with the interrupt that waited for them. The caller is told by a turn that ends as failed, with the reason that the program gave. Nothing is written, and later messages are dropped without leaving the session busy.
- When a setting of a session is refused, the session is not the one the caller asked for. The caller is told in the same way, and no message is sent to that session, then or later, nor does it leave the session busy.
- When the answer that opens a new session or thread names none, the turn ends as failed ("The program opened no session." or "The program opened no thread."). When the answer to a resumption leaves the id out, the id is the one that was resumed.
- It gives the bytes that stop the turn. The turn then ends as interrupted.
  - Claude Code is sent the interrupt at once. A turn that was interrupted and that says it succeeded ends as done.
  - Codex interrupts a turn by the id of the turn, which comes when the turn starts. An interrupt for a turn that was asked for and has not started waits until it starts. When that turn never comes, the interrupt is dropped, and the next turn is not stopped in its place. With no turn that runs or comes, nothing is written.
  - Antigravity is sent `session/cancel` when a turn runs. An interrupt that comes while a message waits goes after that message. With neither, nothing is written.
  - In a one-shot run an interrupt is nothing: a one-shot run stops when the caller ends its program.
- It reads the bytes that the program wrote, cut anywhere. A line whose end has not come is kept for the next read. An empty line is skipped. A line that is not JSON comes as an `other` event that holds its text.
- A read gives the events that the bytes stand for, and the bytes to write back to the program, if any.
- It refuses at once a request of the program that is neither a permission nor a user question, so that the program never waits for an answer that will not come. The refusal says "This request is not supported." The request also comes as an `other` event.
- It tells the caller of a one-shot run when to close the program's input: once the turn has ended. The program then ends by itself. It is not before, since the program reads the answers to its requests there.
- It never tells the caller of a chat to close the input. The caller ends a chat when it wants, by closing the program's input.
- It says whether a chat has work that is not over: a message that it holds, or a turn that has not ended. A program whose input is closed meanwhile may drop that work.

### Events

What a program says comes as events that all CLIs share. In the command each is one line of JSON, under the name given here.

- `conversation` is the id of the conversation, to resume it with. It comes once, and again if the id changes. An empty id is not given.
- `text` is a complete block of text the agent wrote (omitted when `stream` is `deltas`).
- `text-delta` is an incremental chunk of text the agent is writing (omitted when `stream` is `blocks`).
- `thinking` is a complete block of reasoning the agent shows (omitted when `stream` is `deltas`).
- `thinking-delta` is an incremental chunk of reasoning the agent is showing (omitted when `stream` is `blocks`).
- `tool-call` says that the agent starts to use a tool. It holds an `id`, a unified `action` in shared terms across all CLIs, the `name` and `input` of the tool as its CLI names them, and any structured file `diffs` (`path`, optional `old`, `new`, or unified `patch`).
- `tool-result` says that the use of a tool ended. It holds the `id` of its call, which came before, its `output` as text, and whether it `failed`.
- `permission` says that the agent asks whether it may do something that the rules ask for, and waits. It holds an `id`, the `action` in the terms that all CLIs share, and the `tool` and its `input` as the CLI names them, to show.
- `question` says that the agent asks the caller one or more structured questions and waits for `Session::reply` (or `Request::Reply`) with that `id`. Each question holds its `id`, optional `header`, `prompt`, selectable `options`, `multi_select`, and `secret`. In a one-shot run, or after the speaker leaves, questions are declined automatically.
- `cancelled` says that a pending `permission` or `question` request with this `request` id was cancelled by the CLI (mid-turn, on interrupt, or right before `ended`) and no longer waits for an answer or reply.
- `usage` is the tokens that the conversation used so far.
- `context` is the current occupancy of the model's context window: `used` tokens out of `size` total tokens.
- `plan` is the agent's current plan or checklist of steps, with optional `explanation` and each step's `description` and `status` (`pending`, `in-progress`, `done`, `skipped`, `failed`).
- `ended` says that the turn is over: `done`, `interrupted`, `session-not-found`, `auth-required`, or `failed`, each failure variant carrying the raw reason text.
- `other` is a message that has no meaning in these terms, as the program wrote it.

Where each event comes from:

| | Claude Code | Codex | Antigravity |
|---|---|---|---|
| `conversation` | The `session_id` of its `init` message | The id of the thread, in the answer that opens it | The id of the session, in the answer that opens it |
| `text` / `text-delta` | `text` blocks of `assistant` messages; `stream_event` `text_delta` chunks when `--include-partial-messages` is enabled | Completed `agentMessage` items; `item/agentMessage/delta` notifications | Joined `agent_message_chunk` pieces on block boundaries; each non-empty `agent_message_chunk` as a delta |
| `thinking` / `thinking-delta` | Non-empty `thinking` blocks; `stream_event` `thinking_delta` chunks | Completed `reasoning` items; `item/reasoning/summaryTextDelta` and `item/reasoning/textDelta` notifications | Joined `agent_thought_chunk` pieces on block boundaries; each non-empty `agent_thought_chunk` as a delta |
| `tool-call` | Each `tool_use` block, with unified `action` and `diffs` for `Edit`, `MultiEdit`, and `Write` | An item of type `commandExecution`, `fileChange`, `mcpToolCall`, or `webSearch` when it starts (or completes if not started), with unified `action` and unified-patch `diffs` for `fileChange` | The first `tool_call` or `tool_call_update` of a tool use, with unified `action` and `diffs` from ACP diff blocks or raw edit/write tool inputs |
| `tool-result` | Each `tool_result` block. The output is its text, or the texts of its blocks, one per line. It failed when the block says it is an error. | Such an item once it is complete. The output is what the command wrote, or else the message of the error, or else the result as JSON. It failed when its status is not `completed` or its exit code is not 0. | An update of a tool use whose status is `completed` or `failed`. The output is the non-empty texts it shows, one per line, or else the output it kept. It failed when the status is `failed`. |
| `permission` | A `can_use_tool` request (other than `AskUserQuestion`). The id is the one of the request, the tool is the name of the tool, and the input is the one of the tool. | A request for an approval. The id is the one of the request, as text. The tool is `commandExecution`, `fileChange`, `permissions` or `mcpToolCall`, and the input is what the request holds. | `session/request_permission`. The id is the one of the request, as text. The tool and the input are named as for a tool call. |
| `question` | A `can_use_tool` request for `AskUserQuestion`; replies return `allow` with `updatedInput.answers`, declines return `deny` | `item/tool/requestUserInput` server request; replies return `{"answers":{...}}` | `session/ask_question`, `session/request_user_input`, or `elicitation/create` JSON-RPC requests |
| `cancelled` | `control_cancel_request` for a pending permission or question, or any still-pending request when the turn ends | `serverRequest/resolved` for a still-pending permission or question, or any still-pending request when the turn ends | Any still-pending permission or question when the turn ends or is cancelled |
| `context` | `result` `modelUsage.<model>.contextWindow` (`size`) and last `usage.iterations` input+cache token sum (`used`) | `thread/tokenUsage/updated` `modelContextWindow` (`size`) and `last.inputTokens` (`used`) | `session/update` `usage_update` (`used` and `size`) |
| `plan` | `TodoWrite` tool call `todos` | `turn/plan/updated` notification | ACP `plan` update or `update_steps` tool call |
| `usage` then `ended` | Its `result` message gives `usage`, `context` (when present), and `ended` | `thread/tokenUsage/updated` gives `usage` and `context`. `turn/completed` ends the turn. | The answer to the prompt gives `usage`, when it has one, then `ended` |
| `done` | The result says it succeeded | The status of the turn is `completed` | The reason to stop is `end_turn` |
| `interrupted` | The result says it did not succeed, and the caller interrupted the turn | The status of the turn is `interrupted` | The reason to stop is `cancelled` |
| `session-not-found` | `startup_failure_reason: "resume_target_not_found"` or missing-session error text | `thread/resume` or `thread/fork` error reporting no rollout / missing thread | `session/resume` or `session/fork` error reporting failed to read / missing session |
| `auth-required` | `api_error: "no_credential"`, `error: "authentication_failed"`, HTTP 401, or login-required text | `codexErrorInfo: "unauthorized"`, HTTP 401, or authentication-required text | JSON-RPC `-32000` authentication error or authentication/sign-in text |
| `failed` | Any other error result. The reason is `result`, then `errors[0]`, then `subtype`. | Any other error status or refused request, with its message. | Any other stop reason or refused request, with its message. |

- Antigravity sends what it writes and what it thinks in pieces, and marks no end. Complete blocks are flushed before whatever comes next: thinking after text, text after thinking, a tool call, a context or plan update, a request for a permission or question, or the end of the turn.
- Codex tells the caller's own message back. It gives no event.

### The count of tokens

- A count holds four numbers. `input` is the tokens the model read, those it read from a cache and those it wrote to one included. `cached` is those it read from a cache. `stored` is those it wrote to a cache. `output` is the tokens it wrote, its reasoning included.
- Each count covers the conversation so far, from its start, earlier runs of its program included.
- Claude Code and Antigravity count each turn. The session adds each count to what the conversation used before.
- For a conversation that is resumed, the caller gives in `used` the last count that the earlier runs gave. The count goes on from there.
- Codex counts the whole thread itself, and tells that count again when the thread is resumed. It is taken at its word, and `used` is not added to it.
- Claude Code names the tokens it read apart from those of the cache: `input` is the three together. Its `stored` is `cache_creation_input_tokens`.
- Antigravity counts the same way, and counts the reasoning apart from the rest of what the agent wrote: `output` is both together.
- A number that a CLI leaves out is 0.
- No count holds a cost in money.

### What the agent may do

- What the agent may do without asking is everything, or what rules decide.
- **Everything** is every action and every tool, without asking, searching the web and spawning subagents included.
- **Rules** come with whether the agent may search the web and whether it may spawn subagents.
- With no rule, the agent may do nothing without asking, not even read the files of its folder. That is what a conversation has when it says nothing of permissions, with no search of the web and no subagents.
- A rule names a kind of action, a target if it wants one, and a decision: allow, ask or deny.
- A rule that has no target covers every action of its kind.
- **Read** and **write** take a path. The rule covers that file, or that folder and all it holds. A path that has no root starts at the folder of the conversation.
  - A path is matched by its names. `.` and `..` are worked out first. What a path leads to through a link of the file system is not followed.
  - A name that only starts like the one of a rule is not in it: a rule on `secrets` does not cover `secrets-public`.
  - An empty read or write path is covered only by a rule with no path target, never by a targeted path rule such as `.`.
  - Reading does not allow writing.
  - A write may name several files. Each is decided by the rules for writing that cover it, and a file that none covers is asked. The strictest of them decides. A write that names no file is asked.
- **Command** takes the first words of a command.
  - A command is covered by its words only when it is plain: words alone, quoted or not, with nothing that a shell reads as an operator, a redirection, a comment or an expansion.
  - A line is not plain when it holds one of `;`, `&`, `|`, `<`, `>`, `(`, `)`, `$`, a backquote, `{`, `}`, `*`, `?`, `[`, `]`, `~`, `#`, `!` or the end of a line outside quotes.
  - It is not plain when it holds `$`, a backquote, a backslash or `!` between double quotes, a quote that is not closed, or a backslash at its end or before the end of a line.
  - It is not plain when its first word holds `=` outside quotes, which gives the command a variable, or when it has no word.
  - A command that is not plain is covered only by a rule that has no words.
  - A command that is not plain is asked at least, when a rule with words denies or asks: it may run those words.
  - A command that runs another, such as `env` or `xargs`, is covered by its own first words.
- **Fetch** takes a domain, which covers its subdomains too. The case of letters does not count.
  - The domain is compared with the host that the URL names, without its port, without what stands before an `@`, and without a single trailing DNS root dot.
  - No domain covers a URL that holds a backslash, a space of any kind, a control character, multiple `@` in the authority, malformed `[...]` brackets, or trailing double dots, since programs read such URLs in different ways. No domain covers a URL that names no host. Such URLs are covered only by a rule that has no domain, and are asked at least when any rule with a domain denies or asks.
- **MCP** takes a server, or one tool of it. A rule that names a tool and no server covers that tool of every server.
  - An MCP action that leaves its server or its tool empty is covered only by a rule that omits that part, and is asked at least when a compatible rule denies or asks.
- **What decides.** Where several rules cover an action, the strictest decides, whatever their order: deny, then ask, then allow. What no rule covers is asked.
- **Looking through a folder**, to list it or to search what it holds, is decided by the rules for reading. The rules on what the folder holds count too, when they deny or ask: a folder that holds a denied file may not be searched. An allowed folder in it does not allow the folder above.
- **A search of the web** and **spawning subagents** are each allowed or denied, never asked, since some CLIs cannot ask before them.
- **Another tool of the CLI**, which is none of these, is covered by no rule: it is asked.

### The action that a request stands for

A request names its action in terms that all CLIs share: to read a file (`read`), to look through a folder (`look`), to write files (`write`), to run a command (`command`), to fetch a URL (`fetch`), to search the web (`search`), to use a tool of an MCP server (`mcp`), or to use another tool of the CLI, by its name (`other`).

| | Claude Code, by the name of its tool | Codex, by its request | Antigravity, by the name of its tool (falling back to call kind and locations) |
|---|---|---|---|
| `read` | `Read` | None: it reads through commands | `read_file`, `view_file` (or kind `read` with a location) |
| `look` | `Glob`, `Grep`, `LS` | None | `list_dir`, `grep_search`, `find_by_name` (or kind `search` with a location) |
| `write` | `Edit`, `MultiEdit`, `Write`, `NotebookEdit` | A change of files: each file it changes, and where it moves one | `write_file`, `write_to_file`, `edit_file`, `replace_file_content`, `multi_replace_file_content` (or kind `edit`, `delete`, `move` with locations) |
| `command` | `Bash` | A command to run | `run_command` (or kind `execute`) |
| `fetch` | `WebFetch` | None: it fetches through commands | `read_url`, `read_url_content` (or kind `fetch`) |
| `search` | `WebSearch` | None: it never asks before a search | `search_web` |
| `mcp` | A tool named `mcp__<server>__<tool>`, or `ReadMcpResourceTool` (`read_resource`) / `ListMcpResourcesTool` (`list_resources`) when `server` is given | A tool of an MCP server, which Codex asks for as the server would ask its user. The tool is the one of that server whose use has started. | `call_mcp_tool` (`ServerName` and `ToolName`), `read_resource` / `list_resources` (`ServerName`), or a prefixed tool named `mcp__<server>__<tool>`, `mcp:<server>:<tool>`, or `mcp_<server>_<tool>` |
| `other` | Any other tool, by its name | Input for a program that a command started, as `writeStdin`. Permissions that the agent asks for, as `permissions`. | Any other tool or kind, or a `read`, `search` or change with no location |
| Allowed by the session itself | `ToolSearch`, `TodoWrite`, `EnterPlanMode`, `ExitPlanMode`, `Skill`, `StructuredOutput` (plus `Agent`, `Task`, `TaskStop`, `ListAgents`, `SendMessage`, `Workflow` when `subagents` is allowed; denied otherwise) | None | `list_permissions`, `update_steps`, or kind `think` (plus `invoke_subagent`, `manage_subagents`, `send_message`, `define_subagent`, `run_workflow`, `swarm` when `subagents` is allowed; denied otherwise) |

- The session allows by itself what a CLI does that acts on nothing outside the conversation: loading the description of a tool, keeping a list of what to do, planning, reading the instructions of a skill, seeing what was granted, or (when `subagents` is allowed) starting and stopping a subagent, whose own actions are asked in their turn.
- Codex gives a command to a shell, as `<shell> -lc '<line>'`. The action is the line that the agent wrote, when the shell is `bash`, `sh` or `zsh`. Any other command is the action as Codex gives it.
- Codex names the files of a change when the change starts, before it asks. A request for a change that Codex did not say had started names no file.
- A tool of Antigravity that the library does not know by its name, or whose input does not hold what its action needs, falls back to the call's kind, locations, and input.
- Claude Code's tools that look through a folder may name none. That is the folder of the conversation.

### How each CLI is set to ask before everything

Each CLI is set to ask before everything it does, whatever the permissions. The session answers each request: what the rules allow or deny at once, and the rest by asking the caller. With everything allowed, the session allows each request.

| | How it asks | Searching the web | Subagents |
|---|---|---|---|
| Claude Code | A rule of its settings that asks before any tool, given for the run: `--settings={"permissions":{"ask":["*"]}}`, with `--permission-mode=default`. It asks on its standard output, as it does for Anthropic's SDK: `--permission-prompt-tool=stdio`. Only the settings of the user are loaded, `--setting-sources=user`: those of the working folder, which could allow more or run hooks, are not. | It asks, and the session allows or denies. | On or off: `--disallowed-tools=Agent,Task,TaskStop,ListAgents,SendMessage,Workflow` is passed unless allowed, and `can_use_tool` denies them if asked. |
| Codex | Its policy for a folder that it does not trust, `approvalPolicy` `untrusted`, which asks before every command and every change of a file. Its own sandbox is off, `danger-full-access`, so that what is allowed does all it does. | On or off: `config.web_search` is `disabled` unless the agent may search. | On or off: `config.features` sets `multi_agent` and `multi_agent_v2` to `false` unless allowed. |
| Antigravity | Its strict mode, in a file of its home folder: `.gemini/antigravity-cli/settings.json` holds `{"toolPermission":"strict"}`. The session also sets the mode of the session to `default`, in which Antigravity asks: a user may have saved another one as the mode sessions start in. Under `Permissions::Restricted`, hooks in `.gemini/config/hooks.json` also deny `schedule` and `manage_task` (`Action == "send_input"`), which Antigravity otherwise runs without prompting. | A hook, in the file `.gemini/config/hooks.json` of its home folder, stops each search with "Searching the web is not allowed." When the agent may search, no search hook is written. | A hook in `.gemini/config/hooks.json` stops `invoke_subagent`, `manage_subagents`, `send_message`, `define_subagent`, `run_workflow`, and `swarm` with "Subagents are not allowed." unless allowed, and `session/request_permission` denies them too. |

### How a request is answered

- What the rules allow or deny is answered at once, and the caller is not told.
- In a chat, what the rules ask for comes as a `permission` event, and the caller answers: allow, allow from now on, or deny.
- In a one-shot run, the session denies what the rules ask for: nobody is there to answer.
- An answer that allows from now on allows the same action again, without asking, for as long as the session lasts.
- An action that does not name what it acts on is allowed this once, and asked again: it would stand for all of its kind. Another tool of the CLI names nothing. Nor does a read with no path, a command or a URL that is empty, a write with no file, or a tool of an MCP server without its server or its name.
- Each CLI is given its plain allow or its plain denial, for this once. It is never given an answer of its own that would hold from now on, since the CLI would keep it.
  - Claude Code is given the input of the tool back as it asked it. A denial says "This action was denied."
  - Codex is given `accept` or `decline`. Permissions that the agent asks for, which would last, are given for the turn, or not at all.
  - Antigravity is given the option, among the ones it offers, that allows once or rejects once. When it offers none, the answer is that the request is cancelled.
- Each request gets one answer. An answer to a request that does not wait writes nothing: one that was answered, one that the program never made, or one that the program took back.
- The end of a turn takes back every request of that turn.

### A run

- A run names a CLI, and may name its program, arguments of the CLI's own, variables, a folder, a home folder, a prompt and a conversation.
- The run is one-shot when it has a prompt, and a chat when it has none.
- The program is the one that the run names: a path, or a name that is looked for where the system looks for programs. Without one, it is the one that the makers of the CLI install, by its name: `claude`, `codex` or `agy`.
- The program starts with the arguments of its session, then with the arguments of the CLI's own that the run names. Those pass on what the library has no word for.
- The program starts in the folder that the run names, where the conversation takes place. Without one, that is the folder of the caller.
- The program gets the environment of the caller, with what keeps it from updating itself, then the variables that the run names, which add to it or give another value there.
- A home folder that the run names is where the program keeps everything: it is the `HOME` of the program, and the variables that would put its login elsewhere are taken away. Without one, the home folder is the caller's.
- The files of the session are written in the home folder that the run names before the program starts, with the folders that lead to them. A CLI that has such files needs that home folder, and a run without it is refused: "Antigravity needs a home folder of its own, where its settings take the place of the ones there".
- The standard error of the program is the caller's own.
- Once the program has started, the run writes the opening, then the prompt of a one-shot run.
- A run gives the caller a speaker and the events. The events come in the order the program said them, and none comes once the run is over. The run goes on whether its events are taken or not.
- Through the speaker the caller of a chat asks for a plain-text message, a multimodal `send` message, the answer to a request for a permission, a reply to a question, a mid-chat model or effort switch (`set-model`, `set-effort`), or an interrupt. Each is written to the program in the order it was asked, when the program can take it. Asking does not wait for that.
- A one-shot run takes nothing after its prompt: what is asked of it through the speaker is lost.
- Neither side waits for the other. A program that writes before it reads, or that never reads, holds nothing up. When the program reads no more, what was still to be written is dropped.
- A one-shot run closes the program's input once the turn has ended and all is written. The program then ends by itself.
- A chat ends when the caller lets go of the speaker, and cuts nothing short. The turns that were asked for run to their end first, whatever the program does when its input ends. Then the program's input is closed, and the program ends by itself.
- Once the caller has let go of the speaker, what the agent asks for is denied (permissions) or declined (questions), since nobody is left to answer: requests that waited then, and any that arrive after (which are handled at once without emitting unanswerable events).
- A run leaves nothing behind. The program runs in a process group of its own, and what it started and left there is killed in three cases: when the program has ended, when the caller lets go of the run, and when the caller itself is gone, however that happened.
- Letting go of the run kills the program and what is in its group at once, and returns once that is done.
- A shell, `/bin/sh`, ends the group when the caller is gone. It waits on a pipe of the caller: the end of the pipe tells it that the caller is gone. It is in a group of its own, so that a key that interrupts the caller in a terminal does not take it too.
- When the program has ended, what it wrote before is still read. A process that it left behind may hold its output open, and is not waited for.
- The caller can wait for the program to end by itself, and is told how it ended. Nothing of the run is left then. The events that were not taken are lost.

### The CLI's own screen

- A run opens the CLI's own screen in the terminal of the caller, for its conversation, and waits for the person to leave it. It then says how the program ended.
- The program gets the arguments of its screen, then the arguments of the CLI's own that the run names. It gets the folder, the home folder and the environment that a run gives.
- The program has the terminal. It stays in the process group of the caller, which the terminal serves: what it starts there is the person's.
- The prompt of the run does not count.
- The rules do not apply, since the library sees nothing of the screen: the CLI asks the person, as it is set to. The files that set a CLI to ask are not written.

| | The arguments of its screen |
|---|---|
| Claude Code | Those of the conversation: `--resume=<id>`, `--fork-session` (when `fork` is set), `--append-system-prompt=<text>`, `--model=<name>`, `--effort=<level>`, and `--mcp-config=<json>` + `--strict-mcp-config` when MCP servers are given |
| Codex | `resume` (or `fork` when `fork` is set) and the id for a conversation that is resumed, `--model=<name>`, the settings `--config=model_reasoning_effort=<level>` and `--config=developer_instructions=<text>` (each value between quotes as JSON writes a text), and `--config=mcp_servers={...}` as a TOML inline table when MCP servers are given |
| Antigravity | `--model=<name>`, `--effort=<level>`, and `--conversation=<id>`. Its screen has no place for instructions, forking a resumed conversation, or attached MCP servers, and a run with any of those is refused with `UnsupportedScreen`. |

### Model and effort discovery

- `Models` (sans-I/O) and `Run::models` (`agent models`) query the models and supported reasoning effort levels each CLI offers as `Vec<ModelInfo>` (`id`, optional `name`, optional `description`, `efforts`, optional `default_effort`, `is_default`).
- Claude Code: `control_request` `initialize` over print stream-json (`response.models`).
- Codex: `model/list` over `codex app-server` (excluding hidden models).
- Antigravity: `agy models` (stripping terminal spinner frames and ANSI escapes).

### Saved sessions

- `SessionInfo` (`id`, optional `title`, `cwd`, `created_at`, `updated_at`, `size_bytes`), `Transcript` (`info`, `turns`), `Turn` (`user: Option<Message>`, `events: Vec<Event>`), and `SessionFiles` (`id`, `paths`, `size_bytes`) unify saved session management across all three CLIs.
- Session IDs are validated by `validate_session_id` (rejecting empty strings, `.`, `..`, `/`, `\`, and NUL) before any filesystem or CLI operation runs.
- `session_files(cli, home, id)` / `Run::session_files(id)` inspects every on-disk file and directory owned by a session under `home` without following symlinks and computes recursive `size_bytes`:
  - Claude Code: `.claude/projects/*/<id>.jsonl`, optional `.claude/projects/*/<id>/`, `.claude/file-history/<id>`, `.claude/session-env/<id>`, `.claude/sessions/<id>.json`.
  - Codex: rollout files under `.codex/sessions/` and `.codex/archived_sessions/` whose stem equals `<id>` or ends with `-<id>`.
  - Antigravity: `.gemini/antigravity-cli/conversations/<id>.{db,db-wal,db-shm,pb}`, `.gemini/antigravity-cli/brain/<id>`, `.gemini/antigravity-cli/annotations/<id>*`.
- Operations (`Run` methods and `agent sessions list|read|fork|delete|files`):
  - **Claude Code:** Streams `.claude/projects/*/*.jsonl` line-by-line when listing metadata, and reads, forks (generating an RFC 4122 UUID v4, rewriting `sessionId` per JSONL line, and copying non-symlink entries of `<id>/`), and deletes directly on disk under `<home>/.claude/projects/`.
  - **Codex:** Uses `codex app-server` (paginated `thread/list` following `nextCursor`, `thread/read` with `includeTurns: true`, `thread/fork`) and `codex delete --force <id>`.
  - **Antigravity:** Uses `agy acp` (`session/list`, `session/load` replaying `session/update` notifications, `session/fork`) and `agy conversations clean --yes <id>`.

### CLI status and authentication mode

- `Run::status` (`agent status`) checks installation and `--version` via a short-lived supervised run and reports `AuthMode` offline without reading any credential contents:
  - `AuthMode::ApiKey { source, warning }` when any variable in `Needs::api_key_env` is non-empty in the effective environment (allowed and compatible, carrying `API_KEY_WARNING`).
  - `AuthMode::Subscription` when `<home>/<Needs::login>` exists on disk.
  - `AuthMode::SignedOut` otherwise.

### What the program of a CLI needs around it

The library says it for whoever starts the program, wherever it runs (`Needs`).

| | Claude Code | Codex | Antigravity |
|---|---|---|---|
| Subscription destinations | `api.anthropic.com:443`, `platform.claude.com:443` | `chatgpt.com:443`, `auth.openai.com:443` | `daily-cloudcode-pa.googleapis.com:443`, `oauth2.googleapis.com:443`, `www.googleapis.com:443` |
| API-key destinations | `api.anthropic.com:443` | `api.openai.com:443` | `generativelanguage.googleapis.com:443` |
| API-key env vars (discouraged) | `ANTHROPIC_API_KEY` | `OPENAI_API_KEY` | `GEMINI_API_KEY`, `GOOGLE_API_KEY` |
| Subscription login file on Linux | `.claude/.credentials.json` | `.codex/auth.json` | `.gemini/antigravity-cli/antigravity-oauth-token` |
| Conversations folder | `.claude/projects` | `.codex/sessions` | `.gemini/antigravity-cli/conversations` |
| Settings paths (`Needs::settings`) | `.claude/settings.json`, `.claude.json` | `.codex/config.toml`, `.codex/rules` | `.gemini/antigravity-cli/settings.json`, `.gemini/config/{config,hooks,mcp_config}.json` |
| State paths (`Needs::state_paths`) | `.claude/{projects,sessions,session-env,file-history,history.jsonl,backups,cache,downloads,feedback,ide,plugins,shell-snapshots,skills,state,stats-cache.json,telemetry}` | `.codex/{sessions,session_index.jsonl,history.jsonl,models_cache.json,shell_snapshots,cache,plugins,skills,*.sqlite,app-server-*,ipc,mcp-oauth-locks,thread-writer-locks,version.json}` | `.gemini/antigravity-cli/{conversations,conversation_summaries.db,brain,annotations,cache,crashes,daemon,history.jsonl,implicit,log,persistent_terminals,presence,updater}`, `.gemini/config/projects` |
| No-update environment | `DISABLE_AUTOUPDATER=1` | None | `AGY_CLI_DISABLE_AUTO_UPDATE=true` |
| Variables stripped when `home` is set (`Needs::elsewhere`) | `CLAUDE_CONFIG_DIR` | `CODEX_HOME` | `DBUS_SESSION_BUS_ADDRESS` (isolates home login from desktop keyring) |

- The subscription destinations are those the program needs to work, to renew its login, and for the errands on its account. It asks for others, such as those of its telemetry, and works without them.
- A conversation that is to be resumed has to be in the folder of the conversations, under the id it has.

### An errand on an account

- An errand is on the account that a home folder holds. It signs in, reads the account, or signs out.
- **Sign in** is in place of the account that the home holds, if any. Signing in again is how the account of a home changes.
- A sign-in gives a link to open in any browser, on any machine.
  - Codex then shows a code to type on that page. A sign-in with a code needs no port of this machine that a browser comes back to.
  - The page of Claude Code and of Antigravity shows a code instead, which goes back to the program.
- **Read** says whether the home is signed in, and the limits of its plan. It takes no token.
- A limit holds the models it covers when it covers some of them, as the CLI names them, the length of its window in minutes when the CLI says it, the share of it that is used, from 0 to 1, and when the window starts again, in seconds since 1970, when the CLI says it. A window that has not started has no end yet.
- **Sign out.** Claude Code and Codex also cancel the login on their servers when they sign out, and Codex does when it signs in in place of another account.
- An errand says what came of it: signed in, signed out, or the limits of the plan. Or it says why it failed.
- An errand works at two levels, as a conversation does. At the first it starts nothing: the caller starts the program of the CLI with the arguments of the errand and the home folder as `HOME`, writes to its input what the errand gives, passes it what the program writes on its standard output and its standard error, both on one pipe, and asks for the outcome once the program has ended, saying whether it ended well.
- An errand reads the bytes that the program wrote, cut anywhere, line by line. It takes out what a terminal reads as an escape: a colour, or the target of a link that the line shows as text too. Any trailing output without a newline is included when asking for the outcome.
- The link of a sign-in is the first `https://` word that the program writes. A link may be written as it would be in HTML: `&amp;` is read as `&`.
- Codex's code is the one word that stands alone on a line, on the first such line after the link. The link is given once the code has come too.
- The code that a page gave is written to the program on a line of its own, without the spaces around it. What the program wrote before without ending its line, such as a prompt that waits for the code, is taken as a line.
- A sign-in keeps the input of its program open until the program ends, since it may wait for a code. Another errand closes it once each of its requests has its answer, which is at once when it has none.
- A sign-in succeeded when its program ended well. So did a sign-out of Claude Code or of Codex. Antigravity's sign-out succeeded when its `logout` request was answered without an error.
- Why an errand failed is what the program said last: its last line that is not empty, or the message of the error that answered a request. When the program said nothing, the reason is "the program ended without saying why".
- A time that a CLI writes as a date, such as `2026-12-03T07:14:07Z`, is turned into seconds since 1970. A fraction of a second is dropped. A time that is not written so, or that is before 1970, gives none.

How each CLI's account is read:

- **Claude Code** reports the usage of its plan in one message. A home that is signed out gets no such report: when the program ended well without one, the home is signed out, and when it did not end well, the errand failed. A report without a list of limits, as when Claude Code cannot reach its servers, is a failure: "Claude Code could not read the limits of the plan".
  - A limit covers the model that its scope names, or else the surface that it names, or else the whole plan.
  - Its window is 300 minutes when its kind is `session`, and 10080 minutes, a week, when its kind starts with `weekly`. Any other kind has no length.
  - The share used is its `percent`, as a share. A limit that has none is left out.
- **Codex** answers two requests. When the account is none, the home is signed out. When `account.type` is `apiKey`, it returns `Outcome::ApiKey` with `API_KEY_WARNING`. Otherwise each limit that it reports has up to two windows, and each window is a limit: it covers the models that the name of the limit says, or the whole plan when it has no name, with its length, the percent used and its end as Codex gives them.
- **Antigravity** runs `agy usage --json` and parses structured JSON quota reports (falling back to legacy tab-separated lines).
  - A window that starts with "Weekly" is 10080 minutes, and one that starts with "Five Hour" is 300. Any other has no length.
  - The share used is what does not remain.
  - A window that has not started says 1970, and has no end.
  - A home that is signed out is told "please sign in" or "authentication required" immediately: the home is then signed out.
  - A signed-in account with no published quota summary ("no quota summary is available") returns `Outcome::Limits(vec![])`.
- For Codex and Antigravity, whether the program ended well does not count for a read.
- At the `Run` level, when `Operation::Read` sees `Outcome::SignedOut` while an API-key environment variable from `Needs::api_key_env` is non-empty in the run's environment, `Doing::ended` returns `Outcome::ApiKey` with `API_KEY_WARNING` uniformly across all three CLIs.

At the second level, a run does the errand:

- It starts the program of the errand with the program, the folder, the home folder and the environment of the run. The conversation, the prompt and the arguments of the CLI's own do not count. A run without a home folder does the errand on the home of the caller.
- It reads what the program writes on its standard error with what it writes on its standard output.
- It gives the caller where to sign in, once the program of a sign-in has said it. The caller that waits for it is told that there is none once the program has ended without saying it, as the program of another errand does.
- It gives the program the code that the page gave.
- It waits for the program to end by itself, and says what came of the errand. It does not wait for a process that the program left behind and that holds its output open.
- It leaves nothing behind, as a run of a conversation does: the program is in a process group of its own, with the same shell that ends it when the caller is gone, and letting go of the errand kills it.

## The library

A program that uses the crate can:

- Choose a CLI, as a `Cli`: `ClaudeCode`, `Codex` or `Antigravity`.
- Ask a CLI for the name of its program as its makers install it (`Cli::program`), for the arguments of its screen for a conversation (`Cli::screen`), and for what its program needs around it (`Cli::needs`). That is a `Needs`, which holds `destinations`, `api_destinations`, `api_key_env`, `login`, `conversations`, `settings`, `state_paths`, `no_update` and `elsewhere`.
- Say what a conversation is opened with, as a `Conversation`: the id to `resume`, whether to `fork`, the `instructions`, the `model`, the `effort`, the `stream` mode (`Stream::Blocks`, `Deltas` or `Both`), named `mcp_servers` (`McpServer::Stdio` or `Http`), an optional `output_schema`, the `Permissions`, and the `Usage` it used before. A conversation that says nothing is new, with no rule, no search, and no subagents.
- Say what the agent may do, as `Permissions`: `Everything`, or `Restricted` with rules, whether the agent may search, and whether it may spawn subagents.
- Write rules, each a `Rule` that holds what it covers, a `Covers` (`Read`, `Write`, `Command`, `Fetch` or `Mcp`), and what it decides, a `Ruling` (`Allow`, `Ask` or `Deny`).
- Ask what permissions decide for an `Action` of a conversation in a folder (`Permissions::decide`).
- Translate for a program that it starts itself, with a `Session`, made by `Session::new` for a `Cli`, a `Mode` (`OneShot` or `Chat`), a conversation and a folder.
- Ask a session for the arguments (`Session::arguments`), the files of the home folder (`Session::files`), the opening (`Session::opening`), the bytes of a plain-text message (`Session::message`) or multimodal message (`Session::send` with `Message` and `Content::{Text, Image}`), the bytes of the answer to a permission request with a `Decision` (`Session::answer`), the bytes of a reply to a question (`Session::reply`), mid-chat model or effort switches (`Session::set_model`, `Session::set_effort`), and the bytes of an interrupt (`Session::interrupt`).
- Give a session what the program wrote (`Session::read`), and get a `Reading`: its `events`, and the `reply` to write back.
- Ask a session whether a one-shot run has nothing more to write (`Session::done_writing`), and whether a chat has work that is not over (`Session::busy`).
- Read what the program says as an `Event`: `Conversation`, `Text`, `TextDelta`, `Thinking`, `ThinkingDelta`, `ToolCall` (with unified `Action` and `Diff`s), `ToolResult`, `Permission`, `Question` (`Question` and `QuestionOption`), `Cancelled`, `Usage`, `Context`, `Plan` (`Step` and `StepStatus`), `Ended` with an `End` (`Done`, `Interrupted`, `SessionNotFound`, `AuthRequired`, or `Failed`), or `Other`.
- Answer a request with a `Decision`: `Allow`, `AllowAlways` or `Deny`.
- Discover available models and effort levels at the first level with `Models` (`Models::new`, `arguments`, `opening`, `read`, `done_writing`, `outcome` returning `Vec<ModelInfo>`) or through a run (`Run::models`).
- Manage saved sessions through `Run::sessions`, `Run::session_read`, `Run::session_fork`, `Run::session_delete`, and `Run::session_files` (`SessionInfo`, `Transcript`, `Turn`, `SessionFiles`), as well as the sans-I/O helpers `validate_session_id`, `session_files`, and per-CLI list/transcript parsers (`parse_claude_transcript`, `parse_codex_list`, `parse_codex_transcript`, `parse_antigravity_list`, `parse_antigravity_load`).
- Probe binary installation, version, and offline auth mode through `Run::status`, returning `CliStatus` and `AuthMode` (`Subscription`, `ApiKey`, or `SignedOut`) with `API_KEY_WARNING`.
- Describe a run, as a `Run`, which holds what the keys of the command hold. `Run::new` gives a chat with the program that the makers of a CLI install, in the folder and with the environment of the caller.
- Start a run (`Run::start`), which gives a `Speaker` and a `Running`.
- Ask through the speaker (`Speaker::ask`) for a `Request`: `Message`, `Send`, `Answer`, `Reply`, `Interrupt`, `SetModel`, or `SetEffort`. Letting go of the `Speaker` ends a chat.
- Take the events of the `Running` one by one (`Iterator::next`, non-blocking `Running::try_next`, or timed `Running::recv_timeout`), and wait for the program to end (`Running::ended`). Letting go of the `Running` kills the run.
- Ask a run which program it starts (`Run::binary`).
- Open the CLI's own screen for a run (`Run::terminal`).
- Do an errand at the first level, with an `Errand`, made by `Errand::new` for a `Cli` and an `Operation` (`SignIn`, `Read` or `SignOut`). It gives its arguments, its opening, the `Link` of a sign-in, with its `url` and its `code`, the bytes that give the program the code, whether it has nothing more to write, and its `Outcome`: `SignedIn`, `SignedOut`, `Limits` (which holds each `Limit` of the plan with its `covers`, `window_minutes`, `used` and `resets_at`), or `ApiKey`.
- Do an errand with a run (`Run::errand`), which gives a `Doing`: wait for the link (`Doing::link` or `Doing::link_timeout`), give the code (`Doing::code`), and wait for what came of it (`Doing::ended`). Letting go of the `Doing` kills the errand.
- Match errors programmatically through the `#[non_exhaustive]` typed `Error` enum (`MissingHome`, `UnsupportedScreen`, `ErrandFailed`, `Io`). Extensible public enums (`Cli`, `McpServer`, `Content`, `Event`, `End`, `StepStatus`, `Action`, `Covers`, `AuthMode`, `Operation`, `Outcome`, `Request`, `Error`) are `#[non_exhaustive]`.

The features of the crate, in `Cargo.toml`:

- `run` (on by default) enables the cross-platform process runner (`Run`, `Running`, `Speaker`, `Doing`) and brings `rustix` on Unix. Without it, the crate is a pure portable sans-I/O library.
- `serde` enables symmetric `Serialize` and `Deserialize` across public configuration, event, request, and account types without depending on `clic`.
- `command` (on by default) builds the `agent` CLI on `clic` v1 and turns on `run` and `serde`.

## The command

`agent` is built on `clic` v1 (`#[derive(Clic)]` with `overrides = "both"`): it reads TOML and JSON config files (`-c` / `--config`, repeatable, or `AGENT_CONFIG`), `AGENT_*` environment variables, and CLI flags or bare `key=value` overrides, with built-in `--help`, `--version`, `--unset`, `--interactive`, `--print-config`, `--print-default-config`, and `--completions`. The description holds what the library is given, under the same names.

- `agent run` does a run: one-shot when the description has a prompt, a chat when it has none.
- `agent terminal` opens the CLI's own screen for the same description.
- `agent status` checks binary installation, `--version`, and offline auth mode.
- `agent models` lists available models and supported reasoning effort levels.
- `agent sessions list|read|fork|delete|files` lists, reads, forks, deletes, and inspects on-disk files of saved sessions.
- `agent sign-in`, `agent account` and `agent sign-out` do an errand on the account of the home folder of that run, with its program.

The description:

| Key | Type | When it is left out | What it is |
|---|---|---|---|
| `cli` | `claude-code`, `codex` or `antigravity` | It is an error | The CLI. |
| `program` | Text | The one that the makers of the CLI install: `claude`, `codex` or `agy`. | The program of the CLI: a name, which is looked for where the system looks for programs, or a path. |
| `arguments` | List of texts | None | Arguments of the CLI's own. They follow the ones that the library gives. |
| `[env]` | Table of texts | None | Variables to add to the environment of the command, which the program gets, or to give another value there. |
| `cwd` | Path | The folder of the command | The folder the program starts in, which is where the conversation takes place. |
| `home` | Path | The home folder of the command | The home folder of the program, where it keeps its login and where the files that set it to ask are written. A run of Antigravity needs one of its own. |
| `prompt` | Text | The run is a chat | The one prompt of a one-shot run. |
| `[conversation]` | Table | Each of its keys is left out | What the conversation is opened with. |
| `conversation.resume` | Text | The conversation is new | The id of the conversation to go on with. |
| `conversation.fork` | `true` or `false` | `false` | When `true` alongside `resume`, fork into a new conversation id. |
| `conversation.instructions` | Text | None | Instructions for the agent. |
| `conversation.model` | Text | The CLI chooses | The model. |
| `conversation.effort` | Text | The CLI chooses | How hard the model thinks. |
| `conversation.stream` | `blocks`, `deltas` or `both` | `blocks` | How text and reasoning are delivered. |
| `[conversation.mcp_servers.<name>]` | Table (`transport = "stdio"` or `"http"`) | None | Named MCP server attached to the conversation (`command`/`args`/`env` for `stdio`; `url`/`headers` for `http`). |
| `conversation.output_schema` | JSON Schema (table or inline JSON) | None | Optional JSON Schema constraining the agent's final response. |
| `conversation.permissions` | `"everything"`, or a table | A table with no rule, no search, and no subagents | What the agent may do without asking. |
| `conversation.permissions.search` | `true` or `false` | `false` | Whether the agent may search the web. |
| `conversation.permissions.subagents` | `true` or `false` | `false` | Whether the agent may spawn or manage subagents. |
| `[conversation.permissions.rules.<name>]` | Table | No rule | A rule, under a name. |
| `kind`, in a rule | `read`, `write`, `command`, `fetch` or `mcp` | It is an error | The kind of action. |
| `decision`, in a rule | `allow`, `ask` or `deny` | It is an error | What the rule decides. |
| `path`, in a rule | Path | The rule covers every action of its kind | The target of a rule of kind `read` or `write`. |
| `command`, in a rule | Text | The same | The target of a rule of kind `command`: its first words, with spaces between them. |
| `domain`, in a rule | Text | The same | The target of a rule of kind `fetch`. |
| `server` and `tool`, in a rule | Texts | The same | The target of a rule of kind `mcp`. |
| `[conversation.used]` | Table of `input`, `cached`, `stored` and `output`, each a whole number | Each is 0 | The tokens that a resumed conversation used before, as the last count of its earlier runs said them. |

- A key that is none of these is an error.
- On the CLI, every `conversation.*` field also has a non-exclusive top-level alias via `clic` `remap(...)` (`--resume`/`-r`, `--fork-session` to avoid colliding with `sessions fork`, `--instructions`, `--model`/`-m`, `--effort`/`-e`, `--stream`, `--mcp-servers`, `--output-schema`, `--permissions`, and `--used`), and `--prompt` has short flag `-p`. Canonical `--conversation.*` flags, `[conversation]` config tables, and `AGENT_CONVERSATION__*` environment variables remain unchanged.
- A `program` that holds no `/` is a name. Any other is a path.
- A path of `program`, `cwd` or `home` that has no root starts where it is written: at the folder of the file that gives it, or where the command is typed when an operation gives it.
- A path of a rule stays as it is written, since it starts at the folder of the conversation.
- A rule whose target is not the one of its kind is refused, as in "`domain` is for a rule of kind `fetch`". A `command` that holds no word is refused: "`command` holds no word".
- `agent terminal` does not use `prompt`, `output_schema`, `stream`, the permissions, or `used`.
- `agent status`, `agent models`, `agent sessions`, and the three errands use `cli`, `program`, `[env]`, `cwd` and `home`, and nothing else.

`agent run` prints each event as one line of JSON:

| Line | What it says |
|---|---|
| `{"conversation":"0b0d"}` | The id of the conversation, to resume it with. |
| `{"text":"Jupiter."}` | Complete block of text the agent wrote. |
| `{"text-delta":"Jup"}` | Incremental chunk of text (when `stream` is `deltas` or `both`). |
| `{"thinking":"…"}` | Complete block of reasoning the agent shows. |
| `{"thinking-delta":"…"}` | Incremental chunk of reasoning (when `stream` is `deltas` or `both`). |
| `{"tool-call":{"id":"t1","action":{"command":"cargo test"},"name":"Bash","input":{…}}}` | The agent starts to use a tool, with its unified `action`, native `name`/`input`, and optional `diffs`. |
| `{"tool-result":{"id":"t1","output":"…","failed":false}}` | The use of that tool ended. |
| `{"permission":{"id":"p1","action":{"command":"rm -r build"},"tool":"Bash","input":{…}}}` | The agent asks whether it may do something, and waits. The action is one of `read`, `look`, `write`, `command`, `fetch`, `mcp` and `other`. |
| `{"question":{"id":"q1","questions":[{…}]}}` | The agent asks the caller one or more structured questions and waits for a reply. |
| `{"cancelled":{"request":"p1"}}` | A pending permission or question request was cancelled by the CLI and no longer waits for a reply. |
| `{"usage":{"input":12,"cached":0,"stored":0,"output":3}}` | The tokens that the conversation used so far, from its start. |
| `{"context":{"used":9341,"size":258400}}` | Current occupancy of the model's context window. |
| `{"plan":{"steps":[{"description":"Run tests","status":"in-progress"}]}}` | The agent's current plan or checklist of steps. |
| `{"ended":"done"}` | The turn is over: `"done"`, `"interrupted"`, `{"session-not-found":"…"}`, `{"auth-required":"…"}`, or `{"failed":"…"}`. |
| `{"other":…}` | A message that has no meaning in these terms, as the program wrote it. |

In a chat, `agent run` reads what to ask of the agent on its input, one line of JSON for each request:

| Line | What it asks |
|---|---|
| `{"message":"…"}` | A plain-text message for the agent, which starts a turn. |
| `{"send":{"content":[{"text":"…"},{"image":{"data":"…","media_type":"image/png"}}]}}` | A multimodal message (text and/or base64 images) for the agent, which starts a turn. |
| `{"answer":{"request":"p1","decision":"allow"}}` | The answer to the request for a permission that had this id: `allow`, `allow-always`, which allows the same action from now on, or `deny`. |
| `{"reply":{"request":"q1","answers":{"choice":["Yes"]}}}` | The reply to an agent question with this id (omit `answers` or pass `null` to decline). |
| `{"set-model":"opus"}` | Switch the model for subsequent turns. |
| `{"set-effort":"high"}` | Switch the reasoning effort level for subsequent turns. |
| `"interrupt"` | Stop the turn. |

- The end of its input ends the chat, once the turns that were asked for are over.
- An empty line is skipped. A line that is not a request is said on the standard error, as "agent: not a request: …", and the chat goes on.
- A one-shot run reads nothing.
- What the program writes on its standard error comes out on that of the command.
- When what it prints can no longer be written, as when its reader has left, the command ends the run: nobody would know what the agent does.

An errand prints what came of it as one line of JSON:

- `"signed-in"`, `"signed-out"`, `{"api-key":{"source":"OPENAI_API_KEY","warning":"…"}}` (when authenticated via a discouraged API key), or the limits of the plan, as `{"limits":[{"covers":"Fable","window_minutes":10080,"used":0.73,"resets_at":1796191200}]}`.
- A limit that covers the whole plan covers `null`. A window whose length the CLI does not say has `null` minutes. A window that has not started resets at `null`.
- `agent account` on a home that is signed out prints `"signed-out"`.
- A sign-in prints first where to sign in, as `{"link":{"url":"…","code":"75HG-QYFPV"}}`, with the code to type on the page, or `null` when the page gives one. The command then reads that code on its input, as one line.
- `agent status`, `agent models`, and `agent sessions list|read|fork|delete|files` print their result as one line of JSON on standard output.

The command ends with:

- For `agent run` and `agent terminal`, the status of the program (on Unix, 128 plus the number of the signal that ended it).
- For `agent status`, `agent models`, `agent sessions`, and errands, 0 when it printed its result, and 1 (`clic::exit::ERROR`) on `Error::ErrandFailed`, printing the reason on standard error.
- 2 (`clic::exit::USAGE`) on CLI usage errors (unknown flag or subcommand).
- 1 (`clic::exit::ERROR`) on config syntax, deserialization, or validation errors (with exact file:line or source provenance from `clic`).
- 125 (`clic::exit::FAILED`) when the program cannot be started, a run is refused by the library, or events can no longer be written to standard output.

One file serves a one-shot run and a chat. This is the first example of the README, which holds the examples that the tests run:

```toml
# agent.toml
cli = "claude-code"

[conversation]
instructions = "Answer in one word."

# The agent may read the files of its folder, but for those of `secrets`,
# and run `cargo test` with any arguments. What no rule covers is asked in a
# chat, and denied in a one-shot run.
[conversation.permissions.rules.folder]
kind = "read"
path = "."
decision = "allow"

[conversation.permissions.rules.secrets]
kind = "read"
path = "secrets"
decision = "deny"

[conversation.permissions.rules.tests]
kind = "command"
command = "cargo test"
decision = "allow"
```

```console
$ agent run -c agent.toml prompt="Which planet is the largest?"
{"conversation":"0b0d"}
{"text":"Jupiter."}
{"usage":{"input":12,"cached":0,"stored":0,"output":3}}
{"ended":"done"}
$ printf '%s\n' '{"message":"Which planet is the largest?"}' '{"message":"And the smallest?"}' | agent run -c agent.toml
{"conversation":"0b0d"}
{"text":"Jupiter."}
{"usage":{"input":12,"cached":0,"stored":0,"output":3}}
{"ended":"done"}
{"text":"Mercury."}
{"usage":{"input":24,"cached":0,"stored":0,"output":6}}
{"ended":"done"}
```

## Requirements and limits

- The sans-I/O protocol layer (`Session`, `Errand`, `Models`, `Permissions`) is pure Rust with no OS requirements and compiles on any platform when `run` is disabled.
- The process runner (`run` feature, default on) supports:
  - Linux 5.3 or later (`pidfd_open`, `poll`, process groups, and `/bin/sh` guard).
  - macOS and BSDs (`kqueue` `EVFILT_PROC`, `poll`, process groups, and `/bin/sh` guard).
  - Windows (Job Objects with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` and piped I/O threads; sets both `HOME` and `USERPROFILE`).
- To use a CLI, the host has the CLI of the agent, signed in.
- A session, and an errand at the first level, start nothing.
- A process that has left the process group of the program is not ended. A process does that by starting a group or a session of its own.
- The rules match a path by its names. What a path leads to through a link of the file system is not followed. Callers needing dynamic, glob-based, or runtime-state policies can pass empty `rules = []` in `Mode::Chat` and decide each `Event::Permission` directly.
- `Action::Command` carries the command string without a working directory: Claude Code's `Bash` approval request and Antigravity's `run_command` tool do not report the shell's working directory (Codex includes `cwd` inside the raw `input` payload).
- Codex truncates workspace `AGENTS.md` files at 32 KiB by default (`project_doc_max_bytes`); callers with larger instructions should pass them via `conversation.instructions` (`developerInstructions`) or `Run::arguments` (`-c project_doc_max_bytes=...`).
- The library does not see what a CLI does without asking:
  - Codex reads and fetches only through commands, so its reads and fetches are asked as commands.
  - Codex runs a tool of an MCP server configured outside `conversation.mcp_servers` that says it only reads without asking, unless its own settings set `default_tools_approval_mode = "prompt"`. Servers attached via `conversation.mcp_servers` automatically set `default_tools_approval_mode = "prompt"`.
  - Antigravity runs the commands of the hooks that the working folder holds. What such a hook allows by itself does not get past the strict mode, as checked on 27 November 2026.
- Antigravity's two files of its home folder are written whole and atomically (same-directory temporary file plus rename, skipped when byte-identical) in place of what was there. Because `agy acp` reads `.gemini/config/hooks.json` globally for its home folder and has no per-session hook override, concurrent runs sharing one login `home` are race-free only when they share the same `hooks.json` profile (`Everything` vs. `Restricted`, `search`, and `subagents`); concurrent runs with differing hook profiles need separate homes. When `Run::home` is set, `DBUS_SESSION_BUS_ADDRESS` is stripped so Antigravity keeps its login in that home folder instead of the shared desktop keyring; when `Run::home` is `None`, the caller's desktop session bus is preserved.
- A sign-in of Codex needs the sign-in with a code turned on in the security settings of the account on ChatGPT.
- For Antigravity, the code that a page gives works only with the program that printed the link. A code that comes after that program ended is of no use. The program gives up when its input ends without a code.
- With no login at all, a turn of Codex did not say that it was not signed in: it tried again and waited for the network. This was seen on 27 November 2026.
- The versions that are known to have passed the check against the real programs are those of 24 and 25 November 2026, with the check as it was then: Claude Code 2.1.332, Codex 0.161.0 and Antigravity 1.5.16. The exchanges that the tests replay were made on 27 November 2026, with Claude Code 2.1.332. They do not say the versions of Codex and of Antigravity.

## Files

- `src/lib.rs`: it has the README as its documentation (when `run` is enabled). It holds what all the CLIs share: the choice of a CLI, what its program needs, the modes, a conversation, the events, the count of tokens, a limit of a plan, the typed `Error`, and the session.
- `src/rules.rs`: what the agent may do: the permissions of a conversation, the rules they hold (including pure symmetric `serde`), the actions an agent asks for, and what the rules decide for each.
- `src/run.rs`: a run of the program of a CLI (`run` feature): `Run`, `Request`, `Speaker`, `Running`, and `Doing`.
- `src/os.rs`: platform-specific process supervision and non-blocking I/O (`pidfd` on Linux, `kqueue` on macOS/BSD, Job Objects and pipe threads on Windows).
- `src/models.rs`: sans-I/O model and reasoning effort catalog discovery (`ModelInfo`, `Models`).
- `src/sessions.rs`: unified session listing, transcript reading, on-disk file footprint inspection, forking, and deletion (`SessionInfo`, `Transcript`, `Turn`, `SessionFiles`).
- `src/account.rs`: what is done with the account that a home folder holds: signing in, reading whether it is signed in and the limits of its plan, signing out, `AuthMode`, and `CliStatus`.
- `src/claude.rs`: Claude Code: the arguments of its print mode, the JSON lines it reads and writes there, and the actions its tools stand for.
- `src/codex.rs`: Codex: its app server, the JSON-RPC messages of a chat there, and the actions its requests stand for.
- `src/antigravity.rs`: Antigravity: `agy acp`, the files of its home folder that set it to ask, the JSON-RPC messages of a chat there, and the actions its tools stand for.
- `src/json.rs`: reading the fields of a JSON message.
- `src/main.rs`: the `agent` command built on `clic` v1.

The files of the tests are under "Tests".

## Tests

`cargo test` runs all of these but the check against the real programs. None of them needs a login or uses a token. The tests use a stand-in for `claude`, `tests/stand-in/claude`, which is a Python script, and `tests/ticks/mod.rs`, which tells whether a program that a test started still runs.

- **The rules** (`tests/rules.rs`). What the rules decide for an action is the same in each order of the rules. A path covers what it names and what lies in it, by whole names. Looking through a folder counts what is denied or asked in it. A command is covered by its first words only when it is plain, with a list of lines that a shell reads as more than words. A domain covers itself and its subdomains, and nothing that only looks like it. An MCP rule covers a server or one tool. What no rule covers is asked, and a search is allowed or denied.
- **A chat, with messages written by hand** (`tests/chat.rs`), since the real CLIs do not send them on demand. Each request of each CLI gets one answer. Nothing is asked of a Codex thread that did not open. An interrupt for a Codex turn that never came stops no other. An Antigravity session takes messages once it is as the caller asked. What comes in pieces comes whole and in order. A one-shot run denies what is asked and ends its input with the turn. Allowing from now on allows the same action without asking, and gives each CLI its plain allow. Each CLI is set to ask before everything. The rules answer each CLI by the action it asks for. An agent known by its protocol gets what the protocol names. The count of tokens covers the whole conversation.
- **Recorded exchanges** (`tests/replay.rs`, `tests/recorded/`). Twelve exchanges that the check made with the real CLIs are replayed: each of the three, one-shot and chat, new and resumed. A line of a recording starts with `!` for what was asked of the session, with `>` for what the session then wrote, and with `<` for what the program wrote. What is long or personal was cut from the program's lines. With the program's lines, a session writes what it wrote then, gives the same kinds of events in the same order, and does both the same wherever the lines are cut. Each result of a tool follows its call. An interrupt at any point of the Codex chat asks Codex once to stop the turn of that point, and asks nothing when there is none.
- **Errands** (`tests/account.rs`), with what the real programs wrote on 27 November 2026, cut down. One byte at a time and all at once read the same. Each CLI says where to sign in its own way, and the library gives the page and the code alike. Each CLI's account is read: signed in with its limits, signed out, and for Claude Code without its servers. No test here starts a program.
- **Times** (in `src/account.rs`). Day after day from 1970 to 2400, the start of each day comes a day after the one before. The hour, a fraction of a second and an offset count, and what is not such a time gives none.
- **Runs of the stand-in** (`tests/run.rs`). A program that floods or never reads holds nothing up: a prompt of more than a million bytes and twenty thousand texts, both larger than a pipe, pass whole and in order. What a chat is asked reaches the program in order, until the caller lets go. Letting go of a chat lets its turns end and denies what is asked. A run leaves nothing behind, whether its program ends by itself or the caller lets go of it. An errand ends with its program, and leaves nothing behind.
- **Sessions** (`tests/sessions.rs`). Path-traversal session IDs are rejected. Claude Code disk-backed list, read, files, fork (UUID v4 + rewritten `sessionId` + subdir copy), and delete preserve unrelated sessions. Codex `thread/list`, `thread/read`, and rollout footprints, and Antigravity `session/list`, `session/load` replay, and DB/brain footprints normalize into shared types.
- **The command** (`tests/command.rs`). A chat reads requests and prints events line by line until its input ends. The command ends as its program ended, and with 125 when it cannot run it. A command that is killed leaves nothing behind. Arguments, variables and a folder of the description reach the program, and each path starts where it is written.
- **The README** (as the documentation of the library). The Rust code of the first two examples is built and not run, since they start real CLIs. The third example, which is sans-I/O code alone, is run. No test types the shell commands of the first two examples. One did until 6 December 2026: the decisions say why it is gone.
- **The check against the real programs** (`tests/contract.rs`). It does not run unless it is asked for:

  ```text
  cargo test --package agent --test contract -- --ignored
  ```

  - It needs each CLI installed and signed in, and it uses tokens.
  - A test runs one CLI alone when it is named: `claude_code`, `codex` or `antigravity`.
  - `AGENT_CLAUDE`, `AGENT_CODEX` and `AGENT_ANTIGRAVITY` name the binaries to check, in place of the ones on the `PATH`.
  - `AGENT_ANTIGRAVITY_HOME` names a home folder of Antigravity's own, which holds its login.
  - `AGENT_RECORD` names a folder to keep each exchange in.
  - It probes `Run::status` (installed, version, and signed-out detection in an empty home) and `Run::models` (non-empty model catalog), and reads each account (signed in with limits up to 1.0, and signed out in an empty home).
  - It runs each CLI through a session, in a folder of its own, with `Stream::Both` and `subagents: false`. In one-shot runs the agent reads a file with a tool, follows its instructions, emits streaming deltas and context window occupancy, keeps the conversation where the library says, resumes with accumulated token counts, forks into a distinct conversation ID, satisfies a JSON `output_schema`, preserves an 80 KiB `instructions` tail marker, and reports `End::SessionNotFound` when resuming a missing ID. It then exercises `Run::sessions`, `session_files`, `session_read`, `session_fork`, and `session_delete`. In a chat the agent asks before running a command and does it once allowed from now on, switches model and effort mid-chat, edits a file reporting `Action::Write` with structured diffs, does not do what is denied, stops when interrupted, and another program resumes the chat. For Codex it also attaches a read-only stdio MCP server and verifies `default_tools_approval_mode = "prompt"` triggers `Event::Permission`.
  - It runs with rules. It runs nothing with everything allowed, and it does not sign in or out.

## Decisions

- **Through the interface that each CLI documents.** An outside program is used through its stable and documented interface, so that its binary can be swapped for another version. This is a rule of the owner, in `AGENTS.md`. The check against the real programs is there for it.
- **No wrapper program and no JavaScript.** On 24 November 2026 the owner decided that each CLI is spoken to directly, by the crate, in place of a wrapper program for each agent that speaks the Agent Client Protocol. Both wrappers were JavaScript.
- **Three modes for the three CLIs.** On 25 November 2026 the owner asked for a one-shot run, a chat and the CLI's own screen, for all three.
- **A library and a command.** On 25 November 2026 the owner decided that a crate that does a job is both. The command does the job from a description that holds what the library is given, under the same names, and can do nothing that the library cannot.
- **A limit is stated, and no more.** On 25 November 2026 the README of this crate said how a caller covers one of its limits. The owner answered: "What did I say about not spilling information between library / crates ?" The rule since then covers the README, the comments, the messages and the examples of the crate: when the crate has a limit, it states the limit and stops, and gives no advice that points outside the crate.
- **A tool of its own.** On 25 and 26 November 2026 the library was read as a tool that another project could use, and was given what it lacked for that, each approved by the owner: any agent that is known by the protocol alone, an answer that allows from now on of which nothing outlasts the run, a run that leaves nothing behind also when its caller is killed, arguments, variables and a folder passed on to the program, a chat whose turns end before its input is closed, and where each CLI keeps its conversations.
- **A chain.** On 26 November 2026 the owner designed how a command takes its description: "just a list of strings, multiple toml / override can be chained". Things that have keys are tables under names, never a list, which is why each rule is under a name. The owner's reason: with a list, "should we override ? or extend ?" has no answer. A path is "relative to the file it is in (or the working dir when passed as argument)".
- **Few examples.** On 26 November 2026 the owner asked that a README show few examples, each with several capabilities and a comment for each.
- **The library is frozen.** On 26 November 2026 the owner wrote: "ok, looks good. those libraries should be stable from now on. do not make a change to those libraries without my approval (bug fixing, adding feature, etc)." The rule is in `AGENTS.md`: nothing in the library changes without the owner's yes, not to fix a bug, not to add a feature. Whoever finds something wrong or missing says what it is and what the change would be, and waits.
- **Every CLI or none.** On 27 November 2026 the owner wrote: "if we add something to lib/agent, it needs to be present in all the agent CLIs." A field or an event that one CLI alone fills makes a caller treat CLIs apart, which is what the library is there to avoid. What is added is read from the live interface of each CLI, not from the files it keeps.
- **No cost in money.** Claude Code alone gave one, and it was taken out. The owner: "we don't add the dollar cost if only Claude has it. we need to UNIFY the interface, not handle things differently based on which CLI we use."
- **The library matches the rules.** On 27 November 2026 the owner asked for one system: "our permission system in lib/agent would be unified, and we convert it to whatever the CLIs speak". Of two ways to build it, the owner chose the one named B: each CLI is set to ask before everything, and the library answers each request from the rules. Turning the rules into each CLI's own settings was turned down. It covers "the whole model", the parts that Codex calls beta or experimental included, with the check against the real programs to catch a version that breaks them.
- **Everything stays.** The owner, the same day: "B, and we still keep a yolo mode, correct ?" It is a mode that is asked for by its name.
- **No rule means nothing.** The owner: "no rules in a restricte mode means it can't read it's folder."
- **One-shot runs go over the chat interfaces.** The owner said yes on 27 November 2026 to dropping `codex exec`, the CLIs' own sandboxes and the flags that bypass them.
- **A search of the web is allowed or denied, never asked.** The owner, 27 November 2026.
- **Settings that a CLI reads from files only** go in a folder that the caller gives the agent, never in the real home of the user. The owner, 27 November 2026: "we can give and specify agents a 'folder' they can write stuff in (like a home)".
- **The count covers the whole conversation**, for all three. The owner: "codex already does that, for the others we can just accumulate". The owner said yes to the caller giving, on a resume, the count it last got.
- **Tokens written to a cache are counted**, under the name `stored`. The owner, 27 November 2026.
- **The limits of a plan belong to the account.** The owner: "plan limit are a state of the account, not the conversation", and "Add it now for all three". They are read outside any conversation, and a conversation has no event for them.
- **Tokens may be spent on checks against the real programs.** The owner said yes on 27 November 2026.
- **Subscription logins first.** On 20 November 2026 the owner decided "subscription only", relaxed it on 22 November 2026, and confirmed on 6 December 2026: subscription first, API-key allowed and compatible but discouraged. `Needs` exposes both subscription and API destinations plus API-key env vars, `Run::status` (`agent status`) and Codex's `Operation::Read` report `AuthMode::ApiKey` / `Outcome::ApiKey` with `API_KEY_WARNING` whenever an API key is active.
- **Sign-in through the library.** On 27 November 2026 the owner asked that the library "handle subscription login seamlessly and uniformly", "so we can switch account and re-log when necessary", and: "we want lib/agent to automate that process for us, and hide the annoying terminal procedure". The library carries the link and the code. The owner chose this after being told Anthropic's line, that developers "may not collect, store, or intermediate Claude.ai credentials or session tokens": the library never reads or keeps a login.
- **Antigravity is kept.** The owner said "Keep it" on 27 November 2026, after being told what Google's FAQ says: "Wrapping `agy` inside third-party coding agents or applications, or automating account rotation, is not supported under consumer plans."
- **An account changes only when the caller chooses.** The owner, 27 November 2026. The library never changes the account of a home by itself.
- **One sign-in for each home.** The owner, 27 November 2026. A login is never copied.
- **The crate is to be finished.** On 27 November 2026 the owner approved the plan for accounts with: "ok, we need to finalize lib/agent at some point, we can't continue to spend hours working on this". The plan was the three errands at both levels, with the three verbs of the command, a command of several verbs in the `clic` crate, the destinations where each CLI renews its login, and a fix for the keyring that homes share. What is agreed is built with the least work, with no new thread of research and no feature on top.
- **A repository of its own, and no `test-support`.** On 5 December 2026 the owner wrote of the libraries: "I'm thinking about moving the libraries to their own individual repo, to make sure they are developped independently, with their initial spec." On 6 December 2026 the owner was asked whether to move this one, keeping the three tests that used `test-support` and dropping the test of the README, and answered: "yes, and no dependency on test-support". `test-support` is a crate of the repository that this crate came from. Three tests used it to tell whether a program that a test started still runs: what they need of it is now `tests/ticks/mod.rs`. The fourth typed the commands that the README shows, with the stand-in, and compared what they print: it is removed, and nothing takes its place.
- **No public generic ACP target.** On 6 December 2026 the owner decided to remove generic `Cli::Acp` compatibility ("let's remove our compatibility to ACP (we should only look at ACP in term of what we are missing)"). ACP remains strictly internal to Antigravity's `agy acp` transport, and serves as a reference for capabilities to unify across Claude Code, Codex and Antigravity.
- **Cross-platform standard on `clic` v1, with versioned JSONL schema in the long-term plan.** On 6 December 2026 the owner decided to evolve the crate into a cross-platform standard built on `clic` v1.0.0, keeping the CLI JSONL protocol unversioned for now while the API matures, and keeping a versioned wire contract + generated JSON Schema for non-Rust tools in the long-term plan.
- **Unified rich events and selectable streaming.** On 6 December 2026 the owner approved delivering both incremental streaming deltas and complete blocks (`Stream::{Blocks, Deltas, Both}`), attaching unified `Action` and structured `Diff`s to `Event::ToolCall`, and normalizing context window usage (`Event::Context`), plan updates (`Event::Plan`), and user questions (`Event::Question` + `Session::reply` / `Request::Reply`) across all three CLIs.
- **Unified conversation inputs, mid-chat controls, and model discovery.** On 6 December 2026 the owner approved adding MCP server attachment (`McpServer`), multimodal inline image messages (`Message` / `Content`), conversation forking (`fork`), structured JSON output schemas (`output_schema`), mid-chat model and effort switching (`set_model` / `set_effort`), Antigravity screen `--effort`, and unified model catalog discovery (`Models` / `Run::models` / `agent models`).
- **Unified session management, complete CLI footprint, and status probing.** On 6 December 2026 the owner requested unified session management and full visibility into every file and setting each CLI creates so tools can control all three agents uniformly (`src/sessions.rs`, expanded `Needs`, `Run::status` / `agent status`, and `DBUS_SESSION_BUS_ADDRESS` isolation for Antigravity custom homes).
- **No denial reason on `Session::answer` / `Request::Answer`.** On 28 December 2026 the owner confirmed keeping denial reasons out of `answer` under `Every CLI or none`: Claude Code's `can_use_tool` accepts a denial message, while Codex approval responses and Antigravity ACP `session/request_permission` have no wire field for one.
- **Typed `End` failure variants and `Event::Cancelled`.** On 28 December 2026 the owner approved adding non-breaking `End::SessionNotFound(String)` and `End::AuthRequired(String)` variants alongside `End::Failed(String)`, plus `Event::Cancelled { request }` for mid-turn and turn-end request dismissal.
- **Unasked restricted tools, atomic home writes, large Claude prompts, and Codex MCP approval.** On 28 December 2026 the owner approved blocking Antigravity `schedule` and `manage_task` (`send_input`) under `Permissions::Restricted`, expanding Claude `SUBAGENT_TOOLS`, writing home config files atomically via same-directory rename, spilling Claude `instructions` > 64 KiB to `--append-system-prompt-file`, and setting `default_tools_approval_mode = "prompt"` on attached Codex `mcp_servers`.
- **Keep `project_doc_max_bytes` and rule globs out of `Conversation` / `rules.rs`.** On 28 December 2026 the owner chose to keep `Conversation` free of Codex-specific `project_doc_max_bytes` knobs (documenting `conversation.instructions` or `Run::arguments` instead) and to defer rule globs, versioned JSONL schemas, terminal observability, and turn/cost caps while documenting caller-side dynamic policy (`rules = []` in `Mode::Chat`).

## Long-term plan

- **Self-describing cross-language JSONL standard:** Once the event, request, config, and session schemas stabilize, add a wire protocol version and generate a machine-readable JSON Schema directly from the Rust types so tools in TypeScript, Python, Go, and editors can generate typed clients automatically.

Not confirmed by the owner:

- Antigravity's hooks of the working folder are documented as a limit and not stopped. This was decided without the owner, after the owner asked "wy do we care about hooks ?".
- An answer that allows from now on is remembered only for an action that names what it acts on. Otherwise an empty command would have stood for every command.
- Codex signs in with a code to type, not with a page that comes back to a port of this machine: a browser on another machine cannot come back to that port.
- Each sign-in goes through the command that the CLI has for it. Codex's app server also has a request that starts a login, and the protocol has one to authenticate. They are not used.
- Whether a home is signed in is read with the limits of its plan. Claude Code and Codex each have a command that says only whether a home is signed in, and Antigravity has none. They are not used.
- Claude Code signs in with its own login and not with a token that lasts, as its setup-token command gives one: such a token cannot read the limits of a plan.
- The rules of a description reach the library in the order of their names. The order of rules decides nothing.
- No automatic change from a subscription login to an API key. This is a reading of the owner's decision, not the owner's words.

## Not built

- **What a CLI does in its own screen, read through the hooks of the CLI.** It was planned in November 2026 as the part of the screen mode that was left to do. The owner has not approved it, and the crate sees nothing of a screen.

## Open

- **Whether a sign-in through the library succeeds with each real program.** On 27 November 2026 none had been run to its end. One sign-in for each CLI, done by the owner, would settle it.
- **Whether `claude auth login` needs a terminal.** Its documents contradict each other. The library starts it without one.
- **Whether Antigravity truncates `_meta.antigravity.systemPrompt.append` past 48 KiB.** Covered by the 80 KiB `instructions` check in `tests/contract.rs` when run live against `agy`.
