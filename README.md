# agent

Speak to the CLI of a coding agent through one interface, whichever CLI it is: Claude Code, Codex, Antigravity, or any other that speaks the Agent Client Protocol.

## Scope

It works at two levels. A session translates: it turns what the caller wants into bytes for the program of a CLI, and the bytes of that program into events. A run starts the program and carries those bytes itself.

A session:

- Give the arguments to start a CLI's program with, for a conversation that is new or resumed, with its instructions, its model, its effort and what the agent may do without asking.
- Turn what the caller wants into the bytes to write to the program: a message, the answer to a request for a permission, an interrupt.
- Turn the bytes the program writes into events that all CLIs share: the id of the conversation, text, reasoning, a tool call and its result, a request for a permission, the tokens used, the limits of the plan, and the end of a turn. Anything else passes through as the program wrote it.
- Hold what a program cannot take yet, and give it once it can: a message for a Codex thread or an Antigravity session that is not open, an interrupt for a turn that has not started.
- Tell the caller of a one-shot run when to close the program's input: at once for a program that starts when its input ends, and when the turn has ended for one that is spoken to as in a chat.
- Deny by itself, in a one-shot run over a chat interface, what the agent asks for: nobody is there to answer.
- Refuse at once a request of the program that is not for a permission, so that the program never waits for an answer that will not come.
- Say what the program of a CLI needs around it, whoever starts it: the destinations it must reach, the file that holds its login, the folder that holds its conversations, and the environment that keeps it from updating itself.

A run:

- Start the program of a CLI that a description names, with the arguments of its conversation and the environment that keeps it from updating itself. The folder and the rest of the environment are those of the caller, unless the description names others.
- Pass on what the library has no word for: arguments of the CLI's own, which follow the ones of the library.
- Give the program one prompt, or all that the caller of a chat asks for, in the order it was asked: a message, the answer to a request for a permission, an interrupt.
- Give the caller the events of the program in the order they came, then how the program ended.
- Wait on neither side: a program that writes before it reads, or that never reads, holds nothing up.
- End a chat when the caller lets go of it, and cut nothing short: the turns that were asked for run to their end first, whatever the program does when its input ends. What the agent asks for meanwhile is denied, since nobody is left to answer.
- Leave nothing behind. The program runs in a process group of its own, and what it started and left there is killed when the program has ended, when the caller lets go of the run, and when the caller itself is gone, however that happened.

It speaks to each CLI in two modes, through the interface that the CLI has for it:

| | One-shot: one prompt, one turn | Chat: many turns, permissions, interrupts |
|---|---|---|
| Claude Code | `claude --print`, which writes JSON lines | the same, which reads JSON lines too |
| Codex | `codex exec --json` | `codex app-server` |
| Antigravity | `agy acp`, as a chat of one message | `agy acp`, the Agent Client Protocol |
| Any other agent of that protocol | Its program with the arguments of the caller, as a chat of one message | The same |

Antigravity has a form for one prompt, `agy --print`, which the crate does not use: it takes no instructions for the agent.

What the agent may do without asking has three levels. The one in the middle is the setting that each CLI has between asking and everything, so the line is where that CLI draws it:

| | `ask` | `edits` | `everything` |
|---|---|---|---|
| Claude Code | Its default mode: it asks before it changes a file or runs a command. | Its mode that accepts edits: it changes the files of its folder, and asks before a command. | Every guard off. |
| Codex | It asks before a command it does not know as safe. In a one-shot run, what it runs may write nothing. | It asks when it wants to go beyond its folder. What it runs may write in the folder, and nowhere else. | Every guard off. |
| Antigravity | Its default mode: it asks before edits and commands. | Its mode that accepts edits. | Every guard off. |
| Any other agent of the protocol | It asks as it is set to, and the caller answers each request. | The session allows by itself what stays in the folder and runs nothing: to read, to search, and to change, move or delete a file. | The session allows by itself all that the agent asks for. |

An answer that allows from now on is what each CLI offers for the request it answers, and a plain allow where the CLI offers nothing of the kind. Nothing of it outlasts the run of the program:

- **Claude Code** suggests rules with a request. They are taken for this run of its program, and none is written to a file of settings.
- **Codex** offers to allow for the session, for some requests. It also offers to allow with a rule for the commands of this kind, which is never taken: Codex writes that rule to its settings, where it would outlast the run.
- **Antigravity** offers an option that holds from now on, for some requests.

## The command

`agent run` does a run from the description that follows it as a chain, which the `cli-support` crate reads: TOML files and operations on single keys, applied in order.

```text
agent run turn.toml
agent run turn.toml prompt="Which planet is the largest?" conversation.model=haiku
```

The description holds what the library is given, under the same names:

- `cli` is `claude-code`, `codex` or `antigravity`. Or it is `acp`, for a program that the library knows by the Agent Client Protocol alone: `arguments` then hold what makes the program speak it.
- `program` is the program of that CLI: a name, which is looked for where the system looks for programs, or a path. A path that has no root starts where it is written: at the folder of the file that gives it, or where the command is typed when an operation gives it.
- `arguments` are arguments of the CLI's own, for what the library has no word for. They follow the ones that the library gives.
- `[env]` holds variables to add to the environment of the command, which the program gets, or to give another value there.
- `cwd` is the folder the program starts in, which is where the conversation takes place. Without it, that is the folder of the command. One that has no root starts where it is written, as `program` does.
- `prompt` is the one prompt of a one-shot run. Without it, the run is a chat.
- `[conversation]` holds `resume`, `instructions`, `model`, `effort` and `permissions`, which is `ask`, `edits` or `everything`. All can be left out, and the agent then asks.

It prints each event as one line of JSON:

| Line | What it says |
|---|---|
| `{"conversation":"0b0d"}` | The id of the conversation, to resume it with. |
| `{"text":"Jupiter."}` | Text the agent wrote. |
| `{"thinking":"…"}` | Reasoning the agent shows. |
| `{"tool-call":{"id":"t1","name":"Bash","input":{…}}}` | The agent starts to use a tool. |
| `{"tool-result":{"id":"t1","output":"…","failed":false}}` | The use of that tool ended. |
| `{"permission":{"id":"p1","tool":"Bash","input":{…}}}` | The agent asks whether it may do something, and waits. |
| `{"usage":{"counts":"turn","input":12,"cached":0,"output":3,"cost":null}}` | The tokens that were used, by the turn or by the whole `conversation`. |
| `{"limits":[{"window_minutes":300,"used":0.4,"resets_at":1790000000}]}` | How much of the account's plan is used. |
| `{"ended":"done"}` | The turn is over. It is `"interrupted"` after an interrupt, and `{"failed":"…"}` with the reason when it failed. |
| `{"other":…}` | A message that has no meaning in these terms, as the program wrote it. |

In a chat, it reads what to ask of the agent on its input, one line of JSON for each request. The end of its input ends the chat, once the turns that were asked for are over:

| Line | What it asks |
|---|---|
| `{"message":"…"}` | A message for the agent, which starts a turn. |
| `{"answer":{"request":"p1","decision":"allow"}}` | The answer to the request for a permission that had this id: `allow`, `allow-always` or `deny`. |
| `"interrupt"` | Stop the turn. |

A line that is not a request is said on the standard error, and the chat goes on. A one-shot run reads nothing.

The command ends with the status of the program, with 128 plus the number of the signal that ended the program, as in a shell, and with 125 when it cannot run what it is given. What the program writes on its standard error comes out on that of the command.

## What it does not do

- End a process that has left the process group of the program, which a process does by starting a group or a session of its own.
- Limit how long a run takes.
- Run the screen of a CLI in a terminal.
- Know what an agent needs around it when it is known by its protocol alone: the destinations it must reach, where its login is, and what keeps it from updating itself.
- Keep the history of a conversation, or list, move or remove the conversations that a CLI keeps. It says which folder holds them, and they are the CLI's: how it lays them out there is not part of what it documents.
- Make the CLIs count tokens the same way. Claude Code and Antigravity count each turn, and Codex counts the whole conversation so far: each count says which of the two it is. Only Claude Code gives a cost.

## What it must not know

Sandboxes, or anything else of Lane. It is given a choice of CLI and bytes, and gives back arguments, bytes and events.

## How stable this is

- The one-shot interfaces of Claude Code and Codex are the ones both document for scripts.
- The chat interfaces are less settled. Claude Code asks for permissions and takes interrupts with the messages that Anthropic's own SDK uses, and Codex calls its app server experimental.
- Antigravity speaks version 1 of the Agent Client Protocol, which is a published protocol. The instructions for the agent go in a field of Antigravity's own.
- Any other agent of that protocol is spoken to with what the protocol names, and nothing else. A model and an effort are the options of a session that the protocol names `model` and `thought_level`: an agent that has none refuses them, and the caller is told. The protocol has no place for instructions, so they are the start of the first message of a new conversation. And no setting for what an agent may do without asking, so the session allows it as the agent asks for it, as far as the agent asks.
- Each of the three keeps its conversations as files, in the folder that the library names, and resumes one by its id from any working folder: with the versions checked on 26 November 2026, each resumed a conversation from another folder than the one it took place in.
- So the crate comes with a check against the real programs, to run before the binary of a CLI is swapped for another version:

  ```text
  cargo test --package agent --test contract -- --ignored
  ```

  It needs each CLI installed and logged in, and it uses tokens. `AGENT_CLAUDE`, `AGENT_CODEX` and `AGENT_ANTIGRAVITY` name the binaries to check, in place of the ones on the `PATH`, and a test runs one CLI alone when it is named: `claude_code`, `codex` or `antigravity`. The test `acp` speaks to Antigravity's program as to an agent that is known by the protocol alone. `AGENT_RECORD` names a folder to keep each exchange in. The other tests replay such exchanges, cut down, at no cost.

## Requirements

Linux 5.3 or later for a run, which watches the program through a file descriptor of its process, and `/bin/sh`, which ends the program when its caller is gone. To use it, the CLI of the agent, logged in.

## Examples

`cargo test` runs each example that is a file, with a stand-in for `claude` that needs no login and answers what is shown here: `tests/stand-in/claude`. The real program prints a few more lines, such as the limits of the plan. The same in code is folded below each. It starts the real `claude`, so the tests build it and do not run it.

### Run one prompt

```toml
# ask.toml
cli = "claude-code"
program = "claude"
prompt = "Which planet is the largest?"

[conversation]
instructions = "Answer in one word."
```

```console
$ agent run ask.toml
{"conversation":"0b0d"}
{"text":"Jupiter."}
{"usage":{"counts":"turn","input":12,"cached":0,"output":3,"cost":null}}
{"ended":"done"}
```

<details>
<summary>The same in code</summary>

```rust,no_run
use agent::{Cli, Conversation, Event, Run};

fn main() -> std::io::Result<()> {
    let run = Run {
        prompt: Some("Which planet is the largest?".into()),
        conversation: Conversation {
            instructions: Some("Answer in one word.".into()),
            ..Conversation::default()
        },
        ..Run::new(Cli::ClaudeCode, "claude")
    };
    let (_speaker, mut running) = run.start()?;
    for event in &mut running {
        if let Event::Text(text) = event {
            println!("{text}");
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

</details>

### Chat

```toml
# chat.toml
cli = "claude-code"
program = "claude"

[conversation]
instructions = "Answer in one word."
```

```console
$ printf '%s\n' '{"message":"Which planet is the largest?"}' '{"message":"And the smallest?"}' | agent run chat.toml
{"conversation":"0b0d"}
{"text":"Jupiter."}
{"usage":{"counts":"turn","input":12,"cached":0,"output":3,"cost":null}}
{"ended":"done"}
{"text":"Mercury."}
{"usage":{"counts":"turn","input":12,"cached":0,"output":3,"cost":null}}
{"ended":"done"}
```

<details>
<summary>The same in code</summary>

```rust,no_run
use agent::{Cli, Conversation, Event, Request, Run};

fn main() -> std::io::Result<()> {
    let run = Run {
        conversation: Conversation {
            instructions: Some("Answer in one word.".into()),
            ..Conversation::default()
        },
        ..Run::new(Cli::ClaudeCode, "claude")
    };
    let (speaker, mut running) = run.start()?;
    speaker.ask(Request::Message("Which planet is the largest?".into()));
    speaker.ask(Request::Message("And the smallest?".into()));
    // Letting go of the speaker ends the chat, once the program has taken
    // both messages.
    drop(speaker);
    for event in &mut running {
        if let Event::Text(text) = event {
            println!("{text}");
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

</details>

### Decide what the agent may do

An agent that asks, in a chat, prints a request and waits. The line that answers it carries the id of the request. Here the first line is printed by the command and the second is typed:

```text
{"permission":{"id":"p1","tool":"Bash","input":{"command":"rm -r build"}}}
{"answer":{"request":"p1","decision":"deny"}}
```

<details>
<summary>The same in code</summary>

```rust,no_run
use agent::{Cli, Conversation, Decision, Event, Request, Run};

fn main() -> std::io::Result<()> {
    let (speaker, mut running) = Run::new(Cli::ClaudeCode, "claude").start()?;
    speaker.ask(Request::Message("Remove the build folder.".into()));
    let mut speaker = Some(speaker);
    for event in &mut running {
        match (event, &speaker) {
            (Event::Permission { id, .. }, Some(asking)) => {
                let decision = Decision::Deny;
                asking.ask(Request::Answer { request: id, decision });
            }
            // One turn is enough here.
            (Event::Ended(_), _) => speaker = None,
            (event, _) => println!("{event:?}"),
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

</details>

The examples that follow are for a caller that starts the program itself and uses a session to translate. Each is a complete program that `cargo test` runs. They start no CLI: what a program would write is given as text.

### Translate one prompt for a program that the caller runs

```rust
use agent::{Cli, Conversation, End, Event, Mode, Permissions, Session};

fn main() {
    let conversation = Conversation {
        resume: None,
        instructions: Some("Answer in one word.".into()),
        model: None,
        effort: None,
        permissions: Permissions::Ask,
    };
    let mut session = Session::new(Cli::ClaudeCode, Mode::OneShot, &conversation);

    // The caller starts `claude` with these arguments, in the folder of the
    // conversation.
    assert_eq!(
        session.arguments(),
        [
            "--print",
            "--output-format=stream-json",
            "--verbose",
            "--permission-mode=default",
            "--append-system-prompt=Answer in one word.",
        ]
    );
    // It writes the prompt to the program's input, and closes that input
    // when the session says it has nothing more to write: Claude Code
    // starts when its input ends.
    let prompt = "Which planet is the largest?";
    assert_eq!(session.message(prompt), prompt.as_bytes());
    assert!(session.done_writing());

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
}
```

### Translate a chat for a program that the caller runs

```rust
use agent::{Cli, Conversation, Decision, End, Event, Mode, Permissions, Session};

fn main() {
    let conversation = Conversation {
        resume: None,
        instructions: None,
        model: None,
        effort: None,
        permissions: Permissions::Ask,
    };
    let mut session = Session::new(Cli::Codex, Mode::Chat, &conversation);
    assert_eq!(session.arguments(), ["app-server"]);

    // Once `codex` has started, the caller writes the opening, which asks
    // Codex for a thread.
    let opening = String::from_utf8(session.opening()).unwrap();
    assert!(opening.contains(r#""method":"thread/start""#));

    // Codex takes no message before the thread is open: the session holds
    // this one, and gives it when Codex says the thread is open.
    assert!(session.message("Remove the build folder.").is_empty());
    let reading = session.read(b"{\"id\":1,\"result\":{\"thread\":{\"id\":\"7f3a\"}}}\n");
    assert_eq!(reading.events, [Event::Conversation("7f3a".into())]);
    let reply = String::from_utf8(reading.reply).unwrap();
    assert!(reply.contains(r#""method":"turn/start""#));
    assert!(reply.contains("Remove the build folder."));

    // The agent asks before it runs a command, and the caller decides.
    let request = concat!(
        r#"{"id":0,"method":"item/commandExecution/requestApproval","#,
        r#""params":{"command":"rm -r build"}}"#,
        "\n",
    );
    let reading = session.read(request.as_bytes());
    let Event::Permission { id, tool, input } = &reading.events[0] else {
        panic!("the agent asks");
    };
    assert_eq!(tool, "commandExecution");
    assert_eq!(input["command"], "rm -r build");
    let answer = session.answer(id, Decision::Deny);
    assert_eq!(answer, b"{\"id\":0,\"result\":{\"decision\":\"decline\"}}\n");

    // The turn ends, and the caller may send the next message.
    let end = "{\"method\":\"turn/completed\",\"params\":{\"turn\":{\"status\":\"completed\"}}}\n";
    assert_eq!(session.read(end.as_bytes()).events, [Event::Ended(End::Done)]);
}
```

### Prepare what a program needs

```rust
use agent::Cli;

fn main() {
    let needs = Cli::ClaudeCode.needs();

    // What a firewall or a proxy lets through.
    assert_eq!(needs.destinations, [("api.anthropic.com", 443)]);
    // Where the login is, from the home folder of the user.
    assert_eq!(needs.login, ".claude/.credentials.json");
    // Where the conversations are kept, from that folder too: what a host
    // has to have for one of them to be resumed there.
    assert_eq!(needs.conversations, ".claude/projects");
    // What the program's environment holds, for the program to stay the
    // version that was started.
    assert_eq!(needs.no_update, [("DISABLE_AUTOUPDATER", "1")]);
}
```
