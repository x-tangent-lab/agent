# agent

Speak to the CLI of a coding agent through one interface, whichever CLI it is: Claude Code, Codex or Antigravity.

## Scope

- Give the arguments to start a CLI's program with, for a conversation that is new or resumed, with its instructions, its model, its effort and what the agent may do without asking.
- Turn what the caller wants into the bytes to write to the program: a message, the answer to a request for a permission, an interrupt.
- Turn the bytes the program writes into events that all CLIs share: the id of the conversation, text, reasoning, a tool call and its result, a request for a permission, the tokens used, the limits of the plan, and the end of a turn. Anything else passes through as the program wrote it.
- Hold what a program cannot take yet, and give it once it can: a message for a Codex thread or an Antigravity session that is not open, an interrupt for a turn that has not started.
- Tell the caller of a one-shot run when to close the program's input: at once for a program that starts when its input ends, and when the turn has ended for one that is spoken to as in a chat.
- Deny by itself, in a one-shot run over a chat interface, what the agent asks for: nobody is there to answer.
- Refuse at once a request of the program that is not for a permission, so that the program never waits for an answer that will not come.
- Say what the program of a CLI needs around it, whoever starts it: the destinations it must reach, the file that holds its login, and the environment that keeps it from updating itself.

It speaks to each CLI in two modes, through the interface that the CLI has for it:

| | One-shot: one prompt, one turn | Chat: many turns, permissions, interrupts |
|---|---|---|
| Claude Code | `claude --print`, which writes JSON lines | the same, which reads JSON lines too |
| Codex | `codex exec --json` | `codex app-server` |
| Antigravity | `agy acp`, as a chat of one message | `agy acp`, the Agent Client Protocol |

Antigravity has a form for one prompt, `agy --print`, which the crate does not use: it takes no instructions for the agent.

## What it does not do

- Start a program, write to it, read from it or end it. The caller does, with the binary and in the folder of its choice.
- Run the screen of a CLI in a terminal.
- Keep the history of a conversation.
- Make the CLIs count tokens the same way. Claude Code and Antigravity count each turn, and Codex counts the whole conversation so far: each count says which of the two it is. Only Claude Code gives a cost.

## What it must not know

Sandboxes, or anything else of Lane. It is given a choice of CLI and bytes, and gives back arguments, bytes and events.

## How stable this is

- The one-shot interfaces of Claude Code and Codex are the ones both document for scripts.
- The chat interfaces are less settled. Claude Code asks for permissions and takes interrupts with the messages that Anthropic's own SDK uses, and Codex calls its app server experimental.
- Antigravity speaks version 1 of the Agent Client Protocol, which is a published protocol. The instructions for the agent go in a field of Antigravity's own.
- So the crate comes with a check against the real programs, to run before the binary of a CLI is swapped for another version:

  ```text
  cargo test --package agent --test contract -- --ignored
  ```

  It needs each CLI installed and logged in, and it uses tokens. `AGENT_CLAUDE`, `AGENT_CODEX` and `AGENT_ANTIGRAVITY` name the binaries to check, in place of the ones on the `PATH`, and a test runs one CLI alone when it is named: `claude_code`, `codex` or `antigravity`. `AGENT_RECORD` names a folder to keep each exchange in. The other tests replay such exchanges, cut down, at no cost.

## Requirements

Nothing to build it. To use it, the CLI of the agent, logged in.

## Examples

Each example is a complete program, and `cargo test` runs all of them. They start no CLI: what a program would write is given as text.

### Run one prompt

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

### Chat, and decide what the agent may do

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
    // What the program's environment holds, for the program to stay the
    // version that was started.
    assert_eq!(needs.no_update, [("DISABLE_AUTOUPDATER", "1")]);
}
```
