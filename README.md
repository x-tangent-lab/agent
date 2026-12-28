# agent

Speak to the CLI of a coding agent through one interface, whichever CLI it is: Claude Code, Codex, or Antigravity.

## Scope

It works at two levels. A session translates: it turns what the caller wants into bytes for the program of a CLI, and the bytes of that program into events. A run starts the program and carries those bytes itself. An errand on an account works at both levels too.

A session:

- Give the arguments to start a CLI's program with, for a conversation that is new, resumed, or forked, with its instructions, model, effort, streaming mode, attached MCP servers, optional output JSON schema, and what the agent may do without asking. And the files to write in the program's home folder, for a CLI that reads some of its settings only from there.
- Turn what the caller wants into the bytes to write to the program: a plain-text or multimodal (text + image) message, the answer to a request for a permission, a reply to an agent question, a mid-chat model or effort switch, an interrupt.
- Turn the bytes the program writes into events that all CLIs share: the id of the conversation, text and reasoning (as complete blocks, incremental deltas, or both), a tool call (with its unified action and file diffs) and its result, a request for a permission, a question from the agent, the tokens that the conversation used so far, context window occupancy, plan updates, and the end of a turn. Anything else passes through as the program wrote it.
- Decide what the agent may do, by rules that mean the same for every CLI. Each CLI is set to ask before everything it does, and the session answers each request: what the rules allow or deny at once, and the rest by asking the caller. A request names its action in terms that all CLIs share.
- Hold what a program cannot take yet, and give it once it can: a message for a Codex thread or an Antigravity session that is not open, an interrupt for a turn that has not started.
- Tell the caller of a one-shot run when to close the program's input: once the turn has ended.
- Deny by itself, in a one-shot run, what the rules ask for: nobody is there to answer.
- Refuse at once a request of the program that is neither a permission nor a user question, so that the program never waits for an answer that will not come.
- Say what the program of a CLI needs around it, whoever starts it: subscription and API destinations, API-key env vars, login file, conversations folder, settings and state paths under the home folder, auto-update disabling env, and variables stripped for isolated home folders (including desktop keyring isolation for Antigravity).
- Manage saved sessions uniformly across all three CLIs: list saved sessions, read normalized transcripts (`Turn` / `Message` / `Event`), inspect exact on-disk files and disk usage, fork a saved session, and delete it cleanly.
- Probe CLI installation, `--version`, and authentication mode (subscription first; pay-as-you-go API keys allowed and compatible with a discouragement warning).

An errand, on the account that a home folder holds, the same for Claude Code, Codex and Antigravity:

- **Sign in**, in place of the account that the home holds, if any: give the arguments to start the CLI's own sign-in with, and turn what it writes into a link to open in any browser, on any machine. Codex then shows a code to type on that page. The page of Claude Code and of Antigravity shows a code instead, which goes back to the program. The login stays in the home, where the CLI writes it: the library never reads it. Signing in again is how the account of a home changes.
- **Read** the account: whether the home is signed in, and the limits of its plan, each with the models it covers when it covers some of them, the length of its window, the share of it that is used, and when it starts again. It takes no token.
- **Sign out.**
- Say what came of it, or why it failed, as the program said it.

A run:

- Start the program of a CLI that a description names, with the arguments of its conversation and the environment that keeps it from updating itself, once the files of its home folder are written. The folder, the home folder and the rest of the environment are those of the caller, unless the description names others. A home folder that it names is where the program keeps everything: the variables that would put its login elsewhere are taken away.
- Pass on what the library has no word for: arguments of the CLI's own, which follow the ones of the library.
- Give the program one prompt, or all that the caller of a chat asks for, in the order it was asked: a plain-text or multimodal message, the answer to a request for a permission, a reply to a question, a mid-chat model or effort switch, an interrupt.
- Give the caller the events of the program in the order they came, then how the program ended.
- Or open the CLI's own screen in the terminal of the caller, and wait for the person to leave it.
- Wait on neither side: a program that writes before it reads, or that never reads, holds nothing up.
- End a chat when the caller lets go of it, and cut nothing short: the turns that were asked for run to their end first, whatever the program does when its input ends. What the agent asks for meanwhile is denied, since nobody is left to answer.
- Leave nothing behind. The program runs in a process group of its own, and what it started and left there is killed when the program has ended, when the caller lets go of the run, and when the caller itself is gone, however that happened.
- Do an errand on the account of its home folder: start the program of the errand, give the caller where to sign in, give the program the code that the page gave, and say what came of it. It leaves nothing behind either.

It speaks to each CLI in two modes: a chat, of many turns, with permissions and interrupts, and a one-shot run, of one prompt and one turn, which is a chat of one message that nobody answers. Both go through the interface that the CLI has for a chat:

| | Its interface |
|---|---|
| Claude Code | `claude --print`, which reads and writes JSON lines |
| Codex | `codex app-server` |
| Antigravity | `agy acp`, the Agent Client Protocol |

Each CLI also has a form for one prompt, which the crate does not use, so that a one-shot run goes as a chat does: Claude Code's print mode takes the prompt as plain text, Codex has `codex exec`, and Antigravity has `agy --print`.

A third mode is the CLI's own screen, as when a person starts it in a terminal: a run opens it in the terminal of the caller, with the model, the instructions, the effort, the MCP servers and the conversation to resume or fork, and the person types and answers there. The rules do not apply to it, since the library sees nothing of it: the CLI asks the person, as it is set to. Antigravity's screen has no place for instructions, forking a resumed conversation, or attached MCP servers, and the run refuses them.

An errand goes through these programs:

| | Sign in | Read | Sign out |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude --print /usage`, which reports the usage of the plan | `claude auth logout` |
| Codex | `codex login --device-auth` | `codex app-server`, asked for the account and its limits | `codex logout` |
| Antigravity | `agy acp --login` | `agy usage --json`, reporting plan quotas or sign-in status | `agy acp`, with the `logout` of the protocol |

Claude Code and Codex also cancel the login on their servers when they sign out, and Codex does when it signs in in place of another account.

What the agent may do without asking is everything, or what rules decide:

- **Everything:** every action and every tool, without asking, searching the web and spawning subagents included.
- **Rules**, and whether the agent may search the web or spawn subagents. With no rule, it may do nothing, not even read the files of its folder. A rule names a kind of action, a target if it wants one, and a decision: allow, ask or deny. A rule that has no target covers every action of its kind.
  - **Read** and **write**: a path, which covers that file, or that folder and all it holds. One that has no root starts at the folder of the conversation.
  - **Command**: the first words of a command. A command is covered by its words only when it is plain: words alone, with nothing that a shell reads as an operator, a redirection or an expansion. Any other command is covered only by a rule that has no words, and is asked at least when a rule with words denies or asks, since it may run those words. A command that runs another, such as `env` or `xargs`, is covered by its own first words.
  - **Fetch**: a domain, which covers its subdomains too. A URL that holds a backslash, a space, a control character, multiple `@` in its authority or malformed brackets is asked when a domain rule denies or asks, since programs read such a URL in different ways.
  - **MCP**: a server, or one tool of it.
- **What decides:** where several rules cover an action, the strictest decides, whatever their order: deny, then ask, then allow. What no rule covers is asked. Looking through a folder counts the rules on what it holds too: a folder that holds a denied file may not be searched. A search of the web and spawning subagents are each allowed or denied, never asked, since some CLIs cannot ask before them.
- **Asked:** in a chat the caller answers, and in a one-shot run the session denies. A request names its action: to read a file, to look through a folder, to write files, to run a command, to fetch a URL, to use a tool of an MCP server, or to use another tool of the CLI, by its name. The tool and its input, as the CLI names them, come with it. An answer that allows from now on allows the same action again, for as long as the session lasts. An action that does not name what it acts on, such as the use of another tool of the CLI, is allowed this once.
- **The CLI's own:** the session allows by itself what a CLI does that acts on nothing outside the conversation, such as loading the description of a tool, keeping a list of what to do, or (when `subagents` is allowed) starting a subagent, whose own actions are asked in their turn.

How each CLI is set to ask before everything:

| | How it asks | Searching the web | Subagents |
|---|---|---|---|
| Claude Code | A rule of its settings that asks before any tool, given for the run. The settings of the working folder are not loaded. | It asks. | On or off: `--disallowed-tools=Agent,Task,TaskStop,ListAgents,SendMessage,Workflow` unless allowed, and `can_use_tool` denies them if asked. |
| Codex | Its policy for a folder that it does not trust, which asks before every command and every change of a file, and its sandbox off, so that what is allowed does all it does. | On or off. | On or off (`multi_agent` and `multi_agent_v2` disabled unless allowed). |
| Antigravity | Its strict mode, in a file of its home folder, plus hooks that block `schedule` and `manage_task` `send_input` when restricted. | A hook, in another file of its home folder, stops each search unless the agent may search. | A hook in `.gemini/config/hooks.json` stops subagent tools unless allowed, and `session/request_permission` denies them too. |

## The command

`agent` is built on `clic` v1 and reads its description from TOML or JSON config files (`-c` / `--config`), `AGENT_*` environment variables, and CLI flags or bare `key=value` overrides, applied in order. `agent run` does a run, `agent terminal` opens the CLI's own screen, `agent status` checks binary installation, version, and auth mode, `agent models` lists available models and reasoning efforts, `agent sessions list|read|fork|delete|files` manages saved sessions, and `agent sign-in`, `agent account` and `agent sign-out` do an errand on the account of the home folder. On the CLI, every `conversation.*` key also has a non-exclusive top-level alias (`--model`/`-m`, `--effort`/`-e`, `--resume`/`-r`, `--fork-session`, `--instructions`, `--stream`, `--mcp-servers`, `--output-schema`, `--permissions`, `--used`), `--prompt` has `-p`, and built-in `--help`, `--version`, `--print-config`, `--print-default-config`, `--unset` and `--completions` work across all subcommands.

```text
agent run -c agent.toml
agent run -c agent.toml -p "Which planet is the largest?" -m haiku
agent terminal -c agent.toml -r 0b0d --fork-session
agent status cli=claude-code
agent models cli=codex
agent sessions list cli=claude-code
agent sign-in -c agent.toml home=agents/reviewer
```

The description holds what the library is given, under the same names:

- `cli` is `claude-code`, `codex` or `antigravity`.
- `program` is the program of that CLI: a name, which is looked for where the system looks for programs, or a path. A path that has no root starts where it is written: at the folder of the file that gives it, or where the command is typed when an operation gives it. Without it, it is the one that the makers of the CLI install, by its name: `claude`, `codex` or `agy`.
- `arguments` are arguments of the CLI's own, for what the library has no word for. They follow the ones that the library gives.
- `[env]` holds variables to add to the environment of the command, which the program gets, or to give another value there.
- `cwd` is the folder the program starts in, which is where the conversation takes place. Without it, that is the folder of the command. One that has no root starts where it is written, as `program` does.
- `home` is the home folder of the program, where it keeps its login and where the files that set it to ask are written. Antigravity needs one of its own. One that has no root starts where it is written.
- `prompt` is the one prompt of a one-shot run. Without it, the run is a chat.
- `[conversation]` holds `resume`, `fork`, `instructions`, `model`, `effort`, `stream` (`blocks`, `deltas`, or `both`), `mcp_servers` (named `stdio` or `http` tables), `output_schema` (JSON Schema), `permissions` and `used`. All can be left out.
- `used` holds the tokens that a conversation which is resumed used before, as the last count of its earlier runs said them: `input`, `cached`, `stored` and `output`. The count goes on from there. Codex counts the whole conversation itself, and is taken at its word.
- `permissions` is `"everything"`, or a table: `search`, which is `true` when the agent may search the web, `subagents`, which is `true` when the agent may spawn or manage subagents (both `false` when omitted), and `[conversation.permissions.rules.<name>]`, each rule under a name. A rule has `kind`, which is `read`, `write`, `command`, `fetch` or `mcp`, its target if it wants one, and `decision`, which is `allow`, `ask` or `deny`. The target is `path` for reading and writing, `command` for a command, its first words with spaces between them, `domain` for fetching, and `server` and `tool` for an MCP tool.

It prints each event as one line of JSON:

| Line | What it says |
|---|---|
| `{"conversation":"0b0d"}` | The id of the conversation, to resume it with. |
| `{"text":"Jupiter."}` | Complete block of text the agent wrote. |
| `{"text-delta":"Jup"}` | Incremental chunk of text (when `stream` is `deltas` or `both`). |
| `{"thinking":"…"}` | Complete block of reasoning the agent shows. |
| `{"thinking-delta":"…"}` | Incremental chunk of reasoning (when `stream` is `deltas` or `both`). |
| `{"tool-call":{"id":"t1","action":{"command":"cargo test"},"name":"Bash","input":{…}}}` | The agent starts to use a tool, with its unified `action`, native `name`/`input`, and optional `diffs` for file edits. |
| `{"tool-result":{"id":"t1","output":"…","failed":false}}` | The use of that tool ended. |
| `{"permission":{"id":"p1","action":{"command":"rm -r build"},"tool":"Bash","input":{…}}}` | The agent asks whether it may do something, and waits. The action is one of `read`, `look`, `write`, `command`, `fetch`, `mcp` and `other`. |
| `{"question":{"id":"q1","questions":[{…}]}}` | The agent asks the caller one or more questions and waits for a reply. |
| `{"cancelled":{"request":"p1"}}` | A pending permission or question request was cancelled by the CLI and no longer waits for a reply. |
| `{"usage":{"input":12,"cached":0,"stored":0,"output":3}}` | The tokens that the conversation used so far, from its start: those the model read, of which those it read from a cache and those it wrote to one, and those it wrote. |
| `{"context":{"used":9341,"size":258400}}` | Current context window occupancy: tokens used out of the model's context size. |
| `{"plan":{"steps":[{"description":"Run tests","status":"in-progress"}]}}` | The agent's current plan or checklist of steps. |
| `{"ended":"done"}` | The turn is over: `"done"`, `"interrupted"`, `{"session-not-found":"…"}`, `{"auth-required":"…"}`, or `{"failed":"…"}`. |
| `{"other":…}` | A message that has no meaning in these terms, as the program wrote it. |

In a chat, it reads what to ask of the agent on its input, one line of JSON for each request. The end of its input ends the chat, once the turns that were asked for are over:

| Line | What it asks |
|---|---|
| `{"message":"…"}` | A plain-text message for the agent, which starts a turn. |
| `{"send":{"content":[{"text":"…"},{"image":{"data":"…","media_type":"image/png"}}]}}` | A multimodal message (text and/or base64 images) for the agent, which starts a turn. |
| `{"answer":{"request":"p1","decision":"allow"}}` | The answer to the request for a permission that had this id: `allow`, `allow-always`, which allows the same action from now on, or `deny`. |
| `{"reply":{"request":"q1","answers":{"choice":["Yes"]}}}` | The reply to an agent question with this id (omit `answers` or set `null` to decline). |
| `{"set-model":"opus"}` | Switch the model for subsequent turns. |
| `{"set-effort":"high"}` | Switch the reasoning effort level for subsequent turns. |
| `"interrupt"` | Stop the turn. |

A line that is not a request is said on the standard error, and the chat goes on. A one-shot run reads nothing.

The command ends with the status of the program (on Unix, 128 plus the signal number when terminated by a signal), with 2 on CLI usage errors, with 1 on config/validation errors or failed errands, and with 125 when it cannot start the program or write events. What the program writes on its standard error comes out on that of the command.

An errand prints what came of it as one line of JSON: `"signed-in"`, `"signed-out"`, `{"api-key":{"source":"OPENAI_API_KEY","warning":"…"}}` (when authenticated via a discouraged API key), or the limits of the plan, as `{"limits":[{"covers":"Fable","window_minutes":10080,"used":0.73,"resets_at":1796191200}]}`. A limit that covers the whole plan covers `null`, and a window that has not started resets at `null`. A sign-in prints first where to sign in, as `{"link":{"url":"…","code":"75HG-QYFPV"}}`, with the code to type on the page, or `null` when the page gives one: the command then reads that code on its input. An errand that failed says why on the standard error, and the command ends with 1.

## What it does not do

- End a process that has left the process group of the program, which a process does by starting a group or a session of its own.
- Limit how long a run takes.
- See what happens in the screen of a CLI, or decide what the agent does there.
- Change the account of a home by itself, or copy a login from one home to another: Claude Code and Codex replace the token that renews a login each time they renew it, so that two copies log each other out.
- Confine what an allowed command does: it does all it does. That is the job of a sandbox around the program.
- See what a CLI does without asking:
  - Codex reads and fetches only through commands, so its reads and fetches are asked as commands.
  - Codex runs a tool of an MCP server configured outside `conversation.mcp_servers` that says it only reads without asking, unless its settings set `default_tools_approval_mode = "prompt"`. Servers attached via `conversation.mcp_servers` automatically set `default_tools_approval_mode = "prompt"`.
  - Antigravity runs the commands of the hooks that the working folder holds.

## What it must not know

Sandboxes, or anything of a project that uses it. It is given a choice of CLI and bytes, and gives back arguments, bytes and events.

## How stable this is

- Claude Code documents its print mode for scripts, with its input streamed too. It asks for permissions and takes interrupts with the messages that Anthropic's own SDK uses.
- Codex calls its app server experimental. Its policy for a folder that it does not trust is one that its source calls internal, and that its own settings file refuses: its app server takes it for a thread.
- Antigravity reads its strict mode and its hooks from files of its home folder, which the library writes whole.
- Antigravity speaks version 1 of the Agent Client Protocol, which is a published protocol. The instructions for the agent go in a field of Antigravity's own.
- Signing in and out are documented commands of each CLI, but for Antigravity's sign-out, which is the one of the protocol. What each prints is not documented: the library takes the first link it prints, and Codex's code, alone on the first line of one word after it. Codex documents its sign-in with a code as beta, and an account turns it on in its security settings on ChatGPT.
- The limits of a plan come from Claude Code's report of usage in its print mode, which its SDK calls experimental, from two requests of Codex's app server, and from Antigravity's report of usage, whose lines it does not document.
- Each of the three keeps its conversations as files, in the folder that the library names, and resumes one by its id from any working folder: with the versions checked on 26 November 2026, each resumed a conversation from another folder than the one it took place in.
- So the crate comes with a check against the real programs, to run before the binary of a CLI is swapped for another version:

  ```text
  cargo test --package agent --test contract -- --ignored
  ```

  It needs each CLI installed and signed in, and it uses tokens. It reads each account, and that of a home that is signed out. `AGENT_CLAUDE`, `AGENT_CODEX` and `AGENT_ANTIGRAVITY` name the binaries to check, in place of the ones on the `PATH`, and a test runs one CLI alone when it is named: `claude_code`, `codex` or `antigravity`. `AGENT_ANTIGRAVITY_HOME` names a home folder of Antigravity's own, which holds its login. `AGENT_RECORD` names a folder to keep each exchange in. The other tests replay such exchanges, cut down, at no cost.

## Requirements

The sans-I/O protocol layer (`Session`, `Errand`, `Permissions`) is pure portable Rust and compiles on any platform (with `--no-default-features`). The process runner (`run` feature, on by default) supports Linux 5.3+ (`pidfd_open` + `/bin/sh` guard), macOS and BSDs (`kqueue` + `/bin/sh` guard), and Windows (Job Objects). To run a real agent, its CLI must be installed and signed in.

## Examples

No test runs the files and shell commands of the first two examples; their Rust equivalents folded below each one are compiled (not run) by `cargo test`, since they start real CLIs. The third example is pure sans-I/O Rust code, which `cargo test` runs directly.

### 1. Run one prompt, or an interactive chat

One TOML file serves both: adding `prompt=...` runs one-shot; omitting it runs an interactive JSONL chat. Overrides can be passed as `--flag` or bare `key=value`, or via `AGENT_*` environment variables.

```toml
# agent.toml
cli = "claude-code"

[conversation]
instructions = "Answer concisely."
# Deliver incremental deltas as they arrive AND complete blocks once finished
# (`blocks` is the default; `deltas` emits chunks only).
stream = "both"

# Permission rules: allow reading the workspace except `secrets/`, allow
# running `cargo test`, and ask before everything else (denied in one-shot).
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

One-shot run with streaming deltas, unified tool actions/diffs, context window usage, and token counts:

```console
$ agent run -c agent.toml prompt="Fix the typo in lib.rs" conversation.model=haiku
{"conversation":"0b0d"}
{"tool-call":{"id":"t1","action":{"write":["lib.rs"]},"name":"Edit","input":{"file_path":"lib.rs","old_string":"teh","new_string":"the"},"diffs":[{"path":"lib.rs","old":"teh","new":"the"}]}}
{"tool-result":{"id":"t1","output":"ok","failed":false}}
{"text-delta":"Fixed"}
{"text-delta":"."}
{"text":"Fixed."}
{"usage":{"input":1240,"cached":900,"stored":0,"output":18}}
{"context":{"used":1240,"size":200000}}
{"ended":"done"}
```

Interactive JSONL chat: send plain-text or multimodal messages, switch model/effort mid-chat, answer permissions, reply to agent questions, or interrupt a turn. Ending stdin finishes any in-flight turns cleanly:

```console
$ agent run -c agent.toml
{"message":"Review this screenshot and clean build/"}
{"send":{"content":[{"text":"What is shown here?"},{"image":{"data":"iVBORw0KGgo…","media_type":"image/png"}}]}}
{"set-model":"opus"}
{"set-effort":"high"}
```

When the agent asks for permission or asks a structured question, `agent` prints the event and waits for a matching reply carrying the same `id`:

```text
# Printed by `agent`:
{"permission":{"id":"p1","action":{"command":"rm -r build"},"tool":"Bash","input":{"command":"rm -r build"}}}
# Written to stdin:
{"answer":{"request":"p1","decision":"deny"}}

# Printed by `agent`:
{"question":{"id":"q1","questions":[{"id":"target","header":"Target","prompt":"Which OS?","options":[{"label":"Linux"},{"label":"macOS"}],"multi_select":false,"secret":false}]}}
# Written to stdin (omit `answers` or pass `null` to decline):
{"reply":{"request":"q1","answers":{"target":["Linux"]}}}

# Stop a running turn:
"interrupt"
```

<details>
<summary>The same in code</summary>

```rust,no_run
use std::collections::BTreeMap;

use agent::{
    Cli, Content, Conversation, Covers, Decision, Error, Event, Message, Permissions, Request,
    Rule, Ruling, Run, Stream,
};

fn main() -> Result<(), Error> {
    let rule = |covers, decision| Rule { covers, decision };
    let rules = vec![
        rule(Covers::Read(Some(".".into())), Ruling::Allow),
        rule(Covers::Read(Some("secrets".into())), Ruling::Deny),
        rule(Covers::Command(Some(vec!["cargo".into(), "test".into()])), Ruling::Allow),
    ];
    let chat = Run {
        conversation: Conversation {
            instructions: Some("Answer concisely.".into()),
            stream: Stream::Both, // incremental deltas + complete blocks
            permissions: Permissions::Restricted {
                rules,
                search: false,
                subagents: false,
            },
            ..Conversation::default()
        },
        ..Run::new(Cli::ClaudeCode)
    };

    // One-shot run: setting `prompt` closes stdin automatically when the turn ends.
    let one_shot = Run {
        prompt: Some("Fix the typo in lib.rs".into()),
        ..chat.clone()
    };
    let (_speaker, mut running) = one_shot.start()?;
    for event in &mut running {
        match event {
            Event::TextDelta(chunk) => print!("{chunk}"),
            Event::ToolCall { action, diffs, .. } => eprintln!("{action:?} ({} diffs)", diffs.len()),
            Event::Context(ctx) => eprintln!("context: {}/{}", ctx.used, ctx.size),
            Event::Plan(plan) => eprintln!("plan: {} steps", plan.steps.len()),
            _ => {}
        }
    }
    assert!(running.ended()?.success());

    // Interactive chat: multimodal messages, mid-chat switches, permissions, and questions.
    let (speaker, mut running) = chat.start()?;
    speaker.ask(Request::SetModel("opus".into()));
    speaker.ask(Request::SetEffort("high".into()));
    speaker.ask(Request::Send(Message {
        content: vec![
            Content::Text("What is shown here?".into()),
            Content::image_bytes(b"\x89PNG\r\n\x1a\n", "image/png"),
        ],
    }));
    let mut speaker = Some(speaker);
    for event in &mut running {
        match event {
            Event::Permission { id, .. } => {
                if let Some(s) = &speaker {
                    s.ask(Request::Answer { request: id, decision: Decision::Deny });
                }
            }
            Event::Question { id, questions } => {
                if let Some(s) = &speaker {
                    let answers = questions
                        .into_iter()
                        .map(|q| (q.id, vec!["Linux".into()]))
                        .collect::<BTreeMap<_, _>>();
                    s.ask(Request::Reply { request: id, answers: Some(answers) });
                }
            }
            Event::Text(text) => println!("{text}"),
            // Dropping the speaker finishes active turns and exits cleanly.
            Event::Ended(_) => speaker = None,
            _ => {}
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

</details>

### 2. MCP servers, structured output, forking, status, models, sessions, and accounts

Attach `stdio` or `http` MCP servers, constrain output with a JSON Schema, fork conversations, and manage CLIs, models, saved sessions, and accounts uniformly across `claude-code`, `codex`, and `antigravity`:

```toml
# structured.toml
cli = "codex"
home = "agents/reviewer" # isolated home folder (also isolates Antigravity from desktop keyring)

[conversation]
model = "gpt-6.2-sol"
effort = "medium"

# Attach local (stdio) and remote (http) MCP servers.
[conversation.mcp_servers.docs]
transport = "stdio"
command = "npx"
args = ["-y", "@example/docs-mcp"]
env = { DOCS_MODE = "readonly" }

[conversation.mcp_servers.tracker]
transport = "http"
url = "https://tracker.example.com/mcp"
headers = { Authorization = "Bearer token" }

# Constrain the final answer with a JSON Schema.
[conversation.output_schema]
type = "object"
required = ["approved", "summary"]

[conversation.output_schema.properties.approved]
type = "boolean"

[conversation.output_schema.properties.summary]
type = "string"
```

```console
# Check binary installation, version, and auth mode (warns if an API key overrides subscription):
$ agent status cli=claude-code
{"cli":"claude-code","program":"claude","installed":true,"version":"2.1.337 (Claude Code)","auth":"subscription"}

# Discover available models and supported reasoning effort levels:
$ agent models cli=codex
[{"id":"gpt-6.2-sol","name":"GPT-6.2-Sol","description":"…","efforts":["low","medium","high","xhigh","max"],"default_effort":"medium","is_default":true}]

# Run with MCP servers + structured output, then fork the resulting session:
$ agent run -c structured.toml prompt="Review src/lib.rs"
{"conversation":"019a…"}
{"text":"{\"approved\":true,\"summary\":\"Looks good.\"}"}
{"ended":"done"}
$ agent run -c structured.toml conversation.resume=019a… conversation.fork=true prompt="Check security too"

# Open the CLI's own interactive terminal UI on a resumed or forked session:
$ agent terminal -c structured.toml --conversation.resume=019a…

# Manage saved sessions uniformly (list, read normalized turns, inspect disk files, fork, delete):
$ agent sessions list -c structured.toml
[{"id":"019a…","title":"Review src/lib.rs","cwd":"/work","created_at":1796119200,"updated_at":1796119210,"size_bytes":4096}]
$ agent sessions read -c structured.toml id=019a…
{"info":{"id":"019a…",…},"turns":[{"user":{"content":[{"text":"Review src/lib.rs"}]},"events":[…]}]}
$ agent sessions files -c structured.toml id=019a…
{"id":"019a…","paths":["agents/reviewer/.codex/sessions/2026/12/06/rollout-…-019a….jsonl"],"size_bytes":4096}
$ agent sessions fork -c structured.toml id=019a…
{"id":"019b…"}
$ agent sessions delete -c structured.toml id=019a…
{"id":"019a…","paths":[…],"size_bytes":4096}

# Account sign-in, quota check, and sign-out for the home folder:
$ echo 'a1b2#c3d4' | agent sign-in -c structured.toml
{"link":{"url":"https://…","code":null}}
"signed-in"
$ agent account -c structured.toml
{"limits":[{"covers":null,"window_minutes":10080,"used":0.12,"resets_at":1797029510}]}
$ agent sign-out -c structured.toml
"signed-out"

# Inspect merged configuration with provenance or generate shell completions (built into `clic` v1):
$ agent run -c structured.toml --print-config
$ agent --completions zsh
```

<details>
<summary>The same in code</summary>

```rust,no_run
use std::collections::BTreeMap;

use agent::{Cli, Conversation, Error, McpServer, Operation, Outcome, Run};
use serde_json::json;

fn main() -> Result<(), Error> {
    let mut mcp_servers = BTreeMap::new();
    mcp_servers.insert(
        "docs".into(),
        McpServer::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@example/docs-mcp".into()],
            env: BTreeMap::from([("DOCS_MODE".into(), "readonly".into())]),
        },
    );
    mcp_servers.insert(
        "tracker".into(),
        McpServer::Http {
            url: "https://tracker.example.com/mcp".into(),
            headers: BTreeMap::from([("Authorization".into(), "Bearer token".into())]),
        },
    );

    let run = Run {
        home: Some("agents/reviewer".into()),
        conversation: Conversation {
            model: Some("gpt-6.2-sol".into()),
            effort: Some("medium".into()),
            mcp_servers,
            output_schema: Some(json!({
                "type": "object",
                "required": ["approved", "summary"],
                "properties": {
                    "approved": {"type": "boolean"},
                    "summary": {"type": "string"}
                }
            })),
            ..Conversation::default()
        },
        ..Run::new(Cli::Codex)
    };

    // Offline installation, version, and auth-mode check.
    let status = run.status();
    println!("installed={} version={:?} auth={:?}", status.installed, status.version, status.auth);

    // Query available models and effort levels.
    for model in run.models()? {
        println!("{} ({:?})", model.id, model.efforts);
    }

    // List, read, inspect files, fork, and delete saved sessions.
    for session in run.sessions()? {
        let files = run.session_files(&session.id)?;
        let transcript = run.session_read(&session.id)?;
        println!("{} ({} turns, {} bytes)", session.id, transcript.turns.len(), files.size_bytes);
    }
    let forked_id = run.session_fork("019a")?;
    let _removed = run.session_delete(&forked_id)?;

    // Account errands: sign-in, read plan limits, sign-out.
    let signing_in = run.errand(Operation::SignIn)?;
    if let Some(link) = signing_in.link() {
        println!("Open {}", link.url);
        if link.code.is_none() {
            signing_in.code("a1b2#c3d4");
        }
    }
    assert_eq!(signing_in.ended()?, Outcome::SignedIn);
    if let Outcome::Limits(limits) = run.errand(Operation::Read)?.ended()? {
        for limit in limits {
            println!("{:.0}% used", limit.used * 100.0);
        }
    }
    assert_eq!(run.errand(Operation::SignOut)?.ended()?, Outcome::SignedOut);
    Ok(())
}
```

</details>

### 3. Translate for a program that the caller runs (sans-I/O)

A caller that supervises processes itself (or compiles with `--no-default-features`) uses `Session`, `Models`, and `Cli::needs` directly: zero processes started, zero OS dependencies.

```rust
use std::collections::BTreeMap;
use std::path::Path;

use agent::{
    Action, Cli, Content, Context, Conversation, Covers, Decision, End, Event, Message, Mode,
    Models, Permissions, Plan, Rule, Ruling, Session, StepStatus, Stream,
};

fn main() {
    // Rules: allow `cargo test`, ask before everything else.
    let tests = Rule {
        covers: Covers::Command(Some(vec!["cargo".into(), "test".into()])),
        decision: Ruling::Allow,
    };
    let conversation = Conversation {
        instructions: Some("Answer in one word.".into()),
        stream: Stream::Both, // deliver both live deltas and complete blocks
        permissions: Permissions::Restricted {
            rules: vec![tests],
            search: false,
            subagents: false,
        },
        ..Conversation::default()
    };
    let folder = Path::new("/work");

    // 1. One-shot Claude Code session with streaming deltas, tool diffs, and context occupancy.
    let mut session = Session::new(Cli::ClaudeCode, Mode::OneShot, &conversation, folder);
    assert!(session.arguments().iter().any(|a| a == "--include-partial-messages"));
    let message = String::from_utf8(session.message("Fix a.rs")).unwrap();
    assert!(message.contains("Fix a.rs"));
    let written = concat!(
        r#"{"type":"system","subtype":"init","session_id":"0b0d","model":"haiku"}"#, "\n",
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Done."}}}"#, "\n",
        r#"{"type":"assistant","message":{"model":"haiku","content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"a.rs","old_string":"a","new_string":"b"}},{"type":"text","text":"Done."}]}}"#, "\n",
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":12,"output_tokens":3,"iterations":[{"input_tokens":12}]},"modelUsage":{"haiku":{"contextWindow":200000}}}"#, "\n",
    );
    let (start, end) = written.as_bytes().split_at(120);
    let mut events = session.read(start).events;
    events.extend(session.read(end).events);
    assert_eq!(events[0], Event::Conversation("0b0d".into()));
    assert_eq!(events[1], Event::TextDelta("Done.".into()));
    assert!(matches!(&events[2], Event::ToolCall { action: Action::Write(_), diffs, .. } if diffs.len() == 1));
    assert_eq!(events[3], Event::Text("Done.".into()));
    assert!(matches!(&events[4], Event::Usage(u) if u.input == 12 && u.output == 3));
    assert_eq!(events[5], Event::Context(Context { used: 12, size: 200_000 }));
    assert_eq!(events[6], Event::Ended(End::Done));
    assert!(session.done_writing());

    // 2. Interactive Codex chat: queued multimodal message, mid-chat switch, permissions, plans, and questions.
    let mut session = Session::new(Cli::Codex, Mode::Chat, &conversation, folder);
    assert_eq!(session.arguments(), ["app-server"]);
    assert!(String::from_utf8(session.opening()).unwrap().contains(r#""method":"thread/start""#));
    assert!(session.set_model("gpt-6.2-sol").is_empty());
    assert!(session.set_effort("high").is_empty());
    // Messages sent before the thread opens are queued automatically.
    let multimodal = Message {
        content: vec![
            Content::Text("Inspect this.".into()),
            Content::image_bytes(b"PNG", "image/png"),
        ],
    };
    assert!(session.send(&multimodal).is_empty());
    let reading = session.read(b"{\"id\":1,\"result\":{\"thread\":{\"id\":\"7f3a\"}}}\n");
    assert_eq!(reading.events, [Event::Conversation("7f3a".into())]);
    let turn = String::from_utf8(reading.reply).unwrap();
    assert!(turn.contains(r#""method":"turn/start""#) && turn.contains("data:image/png;base64,UE5H"));

    // Plan update, auto-allowed command, asked command, and user question.
    let plan_line = "{\"method\":\"turn/plan/updated\",\"params\":{\"plan\":[{\"step\":\"Test\",\"status\":\"inProgress\"}]}}\n";
    assert!(matches!(
        &session.read(plan_line.as_bytes()).events[0],
        Event::Plan(Plan { steps, .. }) if steps[0].status == StepStatus::InProgress
    ));
    let allow_req = "{\"id\":2,\"method\":\"item/commandExecution/requestApproval\",\"params\":{\"command\":\"/bin/bash -lc 'cargo test'\"}}\n";
    assert_eq!(session.read(allow_req.as_bytes()).reply, b"{\"id\":2,\"result\":{\"decision\":\"accept\"}}\n");
    let ask_req = "{\"id\":3,\"method\":\"item/commandExecution/requestApproval\",\"params\":{\"command\":\"/bin/bash -lc 'rm -r build'\"}}\n";
    let Event::Permission { id, action, .. } = &session.read(ask_req.as_bytes()).events[0] else {
        panic!("expected permission");
    };
    assert_eq!(*action, Action::Command("rm -r build".into()));
    assert_eq!(session.answer(id, Decision::Deny), b"{\"id\":3,\"result\":{\"decision\":\"decline\"}}\n");
    let q_req = "{\"id\":4,\"method\":\"item/tool/requestUserInput\",\"params\":{\"questions\":[{\"id\":\"k\",\"header\":\"H\",\"question\":\"Pick?\"}]}}\n";
    let Event::Question { id: qid, .. } = &session.read(q_req.as_bytes()).events[0] else {
        panic!("expected question");
    };
    let reply = session.reply(qid, Some(&BTreeMap::from([("k".into(), vec!["yes".into()])])));
    assert!(String::from_utf8(reply).unwrap().contains(r#""answers":["yes"]"#));

    // Terminal screen arguments (resume and fork).
    let forked = Conversation { resume: Some("7f3a".into()), fork: true, ..conversation.clone() };
    assert_eq!(Cli::Codex.screen(&forked).unwrap()[0], "fork");

    // 3. Sans-I/O model catalog probe and complete CLI footprint (`Needs`).
    let mut probe = Models::new(Cli::Antigravity);
    probe.read(b"gemini-3.8-flash-low  Gemini 3.8 Flash (Low)\n");
    assert_eq!(probe.outcome(true).unwrap()[0].id, "gemini-3.8-flash-low");

    let needs = Cli::Antigravity.needs();
    assert_eq!(needs.login, ".gemini/antigravity-cli/antigravity-oauth-token");
    assert_eq!(needs.api_key_env, ["GEMINI_API_KEY", "GOOGLE_API_KEY"]);
    assert_eq!(needs.elsewhere, ["DBUS_SESSION_BUS_ADDRESS"]);
    assert!(!needs.settings.is_empty() && !needs.state_paths.is_empty());
}
```
