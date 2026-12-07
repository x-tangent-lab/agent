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
- Refuse at once a request of the program that is not for a permission, so that the program never waits for an answer that will not come.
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
- Give the program one prompt, or all that the caller of a chat asks for, in the order it was asked: a message, the answer to a request for a permission, an interrupt.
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

A third mode is the CLI's own screen, as when a person starts it in a terminal: a run opens it in the terminal of the caller, with the model, the instructions, the effort and the conversation to resume or fork, and the person types and answers there. The rules do not apply to it, since the library sees nothing of it: the CLI asks the person, as it is set to. Antigravity's screen has no place for instructions, and the run refuses them.

An errand goes through these programs:

| | Sign in | Read | Sign out |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude --print /usage`, which reports the usage of the plan | `claude auth logout` |
| Codex | `codex login --device-auth` | `codex app-server`, asked for the account and its limits | `codex logout` |
| Antigravity | `agy acp --login` | `agy usage --json`, reporting plan quotas or sign-in status | `agy acp`, with the `logout` of the protocol |

Claude Code and Codex also cancel the login on their servers when they sign out, and Codex does when it signs in in place of another account.

What the agent may do without asking is everything, or what rules decide:

- **Everything:** every action and every tool, without asking, searching the web included.
- **Rules**, and whether the agent may search the web. With no rule, it may do nothing, not even read the files of its folder. A rule names a kind of action, a target if it wants one, and a decision: allow, ask or deny. A rule that has no target covers every action of its kind.
  - **Read** and **write**: a path, which covers that file, or that folder and all it holds. One that has no root starts at the folder of the conversation.
  - **Command**: the first words of a command. A command is covered by its words only when it is plain: words alone, with nothing that a shell reads as an operator, a redirection or an expansion. Any other command is covered only by a rule that has no words, and is asked at least when a rule with words denies or asks, since it may run those words. A command that runs another, such as `env` or `xargs`, is covered by its own first words.
  - **Fetch**: a domain, which covers its subdomains too. A URL that holds a backslash, a space, a control character, multiple `@` in its authority or malformed brackets is asked when a domain rule denies or asks, since programs read such a URL in different ways.
  - **MCP**: a server, or one tool of it.
- **What decides:** where several rules cover an action, the strictest decides, whatever their order: deny, then ask, then allow. What no rule covers is asked. Looking through a folder counts the rules on what it holds too: a folder that holds a denied file may not be searched. A search of the web is allowed or denied, never asked, since some CLIs cannot ask before one.
- **Asked:** in a chat the caller answers, and in a one-shot run the session denies. A request names its action: to read a file, to look through a folder, to write files, to run a command, to fetch a URL, to use a tool of an MCP server, or to use another tool of the CLI, by its name. The tool and its input, as the CLI names them, come with it. An answer that allows from now on allows the same action again, for as long as the session lasts. An action that does not name what it acts on, such as the use of another tool of the CLI, is allowed this once.
- **The CLI's own:** the session allows by itself what a CLI does that acts on nothing outside the conversation, such as loading the description of a tool, keeping a list of what to do, or starting a subagent, whose own actions are asked in their turn.

How each CLI is set to ask before everything:

| | How it asks | Searching the web |
|---|---|---|
| Claude Code | A rule of its settings that asks before any tool, given for the run. The settings of the working folder are not loaded. | It asks. |
| Codex | Its policy for a folder that it does not trust, which asks before every command and every change of a file, and its sandbox off, so that what is allowed does all it does. | On or off. |
| Antigravity | Its strict mode, in a file of its home folder. | A hook, in another file of its home folder, stops each search unless the agent may search. |

## The command

`agent` is built on `clic` v1 and reads its description from TOML or JSON config files (`-c` / `--config`), `AGENT_*` environment variables, and CLI flags or bare `key=value` overrides, applied in order. `agent run` does a run, `agent terminal` opens the CLI's own screen, `agent status` checks binary installation, version, and auth mode, `agent models` lists available models and reasoning efforts, `agent sessions list|read|fork|delete|files` manages saved sessions, and `agent sign-in`, `agent account` and `agent sign-out` do an errand on the account of the home folder. Built-in `--help`, `--version`, `--print-config`, `--print-default-config`, `--unset` and `--completions` work across all subcommands.

```text
agent run -c agent.toml
agent run -c agent.toml prompt="Which planet is the largest?" conversation.model=haiku
agent terminal -c agent.toml --conversation.resume=0b0d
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
- `permissions` is `"everything"`, or a table: `search`, which is `true` when the agent may search the web, and `[conversation.permissions.rules.<name>]`, each rule under a name. A rule has `kind`, which is `read`, `write`, `command`, `fetch` or `mcp`, its target if it wants one, and `decision`, which is `allow`, `ask` or `deny`. The target is `path` for reading and writing, `command` for a command, its first words with spaces between them, `domain` for fetching, and `server` and `tool` for an MCP tool.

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
| `{"usage":{"input":12,"cached":0,"stored":0,"output":3}}` | The tokens that the conversation used so far, from its start: those the model read, of which those it read from a cache and those it wrote to one, and those it wrote. |
| `{"context":{"used":9341,"size":258400}}` | Current context window occupancy: tokens used out of the model's context size. |
| `{"plan":{"steps":[{"description":"Run tests","status":"in-progress"}]}}` | The agent's current plan or checklist of steps. |
| `{"ended":"done"}` | The turn is over. It is `"interrupted"` after an interrupt, and `{"failed":"…"}` with the reason when it failed. |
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
  - Codex runs a tool of an MCP server that says it only reads without asking, unless its settings set that server to ask.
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

No test runs the files and the commands of the first example. What it shows is what a stand-in for `claude` answers, which needs no login: `tests/stand-in/claude`. The real program prints a few more lines. The same in code is folded below it. That code starts the real `claude`, so the tests build it and do not run it. The second example is code alone, which `cargo test` runs.

### Run one prompt, or chat

One file serves both: the run is one-shot when it has a prompt, and a chat when it has none. Its rules say what the agent may do without asking.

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

Here an operation gives the prompt. Without one, the command reads the requests of a chat on its input, one line of JSON each, and the chat ends with that input. Each count of tokens covers the conversation so far.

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

In a chat, what the rules ask for is printed as a request, with the action in the same terms for every CLI, and the command waits. The line that answers it carries the id of the request. Here the first line is printed by the command and the second is typed:

```text
{"permission":{"id":"p1","action":{"command":"rm -r build"},"tool":"Bash","input":{"command":"rm -r build"}}}
{"answer":{"request":"p1","decision":"deny"}}
```

The same file signs in the home folder of the run, here that of the command, and reads its account. The command prints the link, then reads the code that its page gives, which is typed here too. The account holds the limits of the plan, here one of five hours and one of a week:

```console
$ echo 'a1b2#c3d4' | agent sign-in -c agent.toml
{"link":{"url":"https://claude.ai/oauth/authorize?code=true","code":null}}
"signed-in"
$ agent account -c agent.toml
{"limits":[{"covers":null,"window_minutes":300,"used":0.4,"resets_at":1795860000},{"covers":null,"window_minutes":10080,"used":0.5,"resets_at":1796191200}]}
```

<details>
<summary>The same in code</summary>

```rust,no_run
use agent::{
    Cli, Conversation, Covers, Decision, Error, Event, Operation, Outcome, Permissions, Request,
    Rule, Ruling, Run,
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
            instructions: Some("Answer in one word.".into()),
            permissions: Permissions::Restricted { rules, search: false },
            ..Conversation::default()
        },
        ..Run::new(Cli::ClaudeCode)
    };

    // With a prompt, the run is one-shot.
    let one_shot = Run {
        prompt: Some("Which planet is the largest?".into()),
        ..chat.clone()
    };
    let (_speaker, mut running) = one_shot.start()?;
    for event in &mut running {
        if let Event::Text(text) = event {
            println!("{text}");
        }
    }
    assert!(running.ended()?.success());

    // Without one, it is a chat: the speaker asks for each turn.
    let (speaker, mut running) = chat.start()?;
    speaker.ask(Request::Message("Which planet is the largest?".into()));
    speaker.ask(Request::Message("And the smallest?".into()));
    let mut speaker = Some(speaker);
    let mut turns = 0;
    for event in &mut running {
        match event {
            // The caller decides what the rules ask for.
            Event::Permission { id, .. } => {
                if let Some(speaker) = &speaker {
                    let decision = Decision::Deny;
                    speaker.ask(Request::Answer { request: id, decision });
                }
            }
            Event::Text(text) => println!("{text}"),
            // Letting go of the speaker ends the chat, here once both turns
            // are over.
            Event::Ended(_) => {
                turns += 1;
                if turns == 2 {
                    speaker = None;
                }
            }
            _ => {}
        }
    }
    assert!(running.ended()?.success());

    // An errand on the account of the home folder of the run: a sign-in
    // gives the link, and takes back the code that its page gives.
    let signing_in = chat.errand(Operation::SignIn)?;
    if let Some(link) = signing_in.link() {
        println!("Open {}", link.url);
        signing_in.code("a1b2#c3d4");
    }
    assert_eq!(signing_in.ended()?, Outcome::SignedIn);
    if let Outcome::Limits(limits) = chat.errand(Operation::Read)?.ended()? {
        for limit in limits {
            println!("{:.0}% used of a window of {:?} minutes", limit.used * 100.0, limit.window_minutes);
        }
    }
    Ok(())
}
```

</details>

### Translate for a program that the caller runs

A caller that starts the program itself uses a session to translate: the session gives the arguments and the bytes to write, and turns what the program writes into events. This starts no CLI: what a program would write is given as text. It also shows what a CLI needs around its program.

```rust
use std::path::Path;

use agent::{
    Action, Cli, Conversation, Covers, Decision, End, Event, Mode, Permissions, Rule, Ruling,
    Session,
};

fn main() {
    // The agent may run `cargo test`, and the rest is asked.
    let tests = Rule {
        covers: Covers::Command(Some(vec!["cargo".into(), "test".into()])),
        decision: Ruling::Allow,
    };
    let conversation = Conversation {
        resume: None,
        instructions: Some("Answer in one word.".into()),
        model: None,
        effort: None,
        permissions: Permissions::Restricted {
            rules: vec![tests],
            search: false,
        },
        ..Conversation::default()
    };
    let folder = Path::new("/work");

    // One prompt for Claude Code. The caller starts `claude` with these
    // arguments, in the folder of the conversation: they set it to ask the
    // session before any tool.
    let mut session = Session::new(Cli::ClaudeCode, Mode::OneShot, &conversation, folder);
    assert_eq!(
        session.arguments(),
        [
            "--print",
            "--output-format=stream-json",
            "--verbose",
            "--input-format=stream-json",
            r#"--settings={"permissions":{"ask":["*"]}}"#,
            "--setting-sources=user",
            "--permission-mode=default",
            "--permission-prompt-tool=stdio",
            "--append-system-prompt=Answer in one word.",
        ]
    );
    // It writes the prompt to the program's input, as a message.
    let prompt = "Which planet is the largest?";
    let message = String::from_utf8(session.message(prompt)).unwrap();
    assert!(message.contains(prompt));
    // Then it passes on what the program writes, cut wherever it comes.
    let written = concat!(
        r#"{"type":"system","subtype":"init","session_id":"0b0d"}"#,
        "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Jupiter."}]}}"#,
        "\n",
        r#"{"type":"result","subtype":"success","usage":{"input_tokens":12,"output_tokens":3}}"#,
        "\n",
    );
    let (start, end) = written.as_bytes().split_at(100);
    let mut events = session.read(start).events;
    events.extend(session.read(end).events);
    assert_eq!(events[0], Event::Conversation("0b0d".into()));
    assert_eq!(events[1], Event::Text("Jupiter.".into()));
    assert!(matches!(&events[2], Event::Usage(usage) if usage.input == 12 && usage.output == 3));
    assert_eq!(events[3], Event::Ended(End::Done));
    // The turn is over: the caller closes the program's input, and the
    // program ends.
    assert!(session.done_writing());

    // A chat with Codex, which has no place for instructions in its
    // arguments.
    let conversation = Conversation {
        instructions: None,
        ..conversation
    };
    let mut session = Session::new(Cli::Codex, Mode::Chat, &conversation, folder);
    assert_eq!(session.arguments(), ["app-server"]);
    // Once `codex` has started, the caller writes the opening, which asks
    // Codex for a thread.
    let opening = String::from_utf8(session.opening()).unwrap();
    assert!(opening.contains(r#""method":"thread/start""#));
    // Codex takes no message before the thread is open: the session holds
    // this one, and gives it when Codex says the thread is open.
    assert!(session.message("Test, then remove the build folder.").is_empty());
    let reading = session.read(b"{\"id\":1,\"result\":{\"thread\":{\"id\":\"7f3a\"}}}\n");
    assert_eq!(reading.events, [Event::Conversation("7f3a".into())]);
    let reply = String::from_utf8(reading.reply).unwrap();
    assert!(reply.contains(r#""method":"turn/start""#));
    // Codex asks before each command, in a shell of its own. What the rules
    // allow is answered at once, and the caller is not asked.
    let request = |id: u64, line: &str| {
        let params = format!(r#"{{"command":"/bin/bash -lc '{line}'"}}"#);
        let method = r#""method":"item/commandExecution/requestApproval""#;
        format!("{{\"id\":{id},{method},\"params\":{params}}}\n")
    };
    let reading = session.read(request(2, "cargo test").as_bytes());
    assert_eq!(reading.events, []);
    assert_eq!(reading.reply, b"{\"id\":2,\"result\":{\"decision\":\"accept\"}}\n");
    // The rest is asked, with its action in the terms of every CLI, and the
    // caller decides.
    let reading = session.read(request(3, "rm -r build").as_bytes());
    let Event::Permission { id, action, tool, .. } = &reading.events[0] else {
        panic!("the agent asks");
    };
    assert_eq!(*action, Action::Command("rm -r build".into()));
    assert_eq!(tool, "commandExecution");
    let answer = session.answer(id, Decision::Deny);
    assert_eq!(answer, b"{\"id\":3,\"result\":{\"decision\":\"decline\"}}\n");
    // The turn ends, and the caller may send the next message.
    let end = "{\"method\":\"turn/completed\",\"params\":{\"turn\":{\"status\":\"completed\"}}}\n";
    assert_eq!(session.read(end.as_bytes()).events, [Event::Ended(End::Done)]);

    // The CLI's own screen, which a person uses in a terminal, takes what
    // a conversation is opened with as its arguments.
    let screen = Cli::Codex.screen(&conversation).unwrap();
    assert_eq!(screen, Vec::<String>::new());
    let resumed = Conversation { resume: Some("7f3a".into()), ..conversation.clone() };
    assert_eq!(Cli::Codex.screen(&resumed).unwrap(), ["resume", "7f3a"]);

    // Antigravity reads that it is to ask before everything from files of
    // its home folder, which the caller writes before it starts it.
    let session = Session::new(Cli::Antigravity, Mode::Chat, &conversation, folder);
    let files: Vec<_> = session.files().iter().map(|(path, _)| path.to_str().unwrap()).collect();
    assert_eq!(files, [".gemini/antigravity-cli/settings.json", ".gemini/config/hooks.json"]);

    // What a program needs around it, to prepare before it starts.
    let needs = Cli::ClaudeCode.needs();
    // What a firewall or a proxy lets through.
    assert_eq!(needs.destinations, [("api.anthropic.com", 443), ("platform.claude.com", 443)]);
    // Where the login is, from the home folder of the user.
    assert_eq!(needs.login, ".claude/.credentials.json");
    // Where the conversations are kept, from that folder too: what a host
    // has to have for one of them to be resumed there.
    assert_eq!(needs.conversations, ".claude/projects");
    // What the program's environment holds, for the program to stay the
    // version that was started.
    assert_eq!(needs.no_update, [("DISABLE_AUTOUPDATER", "1")]);
    // What it must not hold, for the login to be the one of its home folder.
    assert_eq!(needs.elsewhere, ["CLAUDE_CONFIG_DIR"]);
}
```
