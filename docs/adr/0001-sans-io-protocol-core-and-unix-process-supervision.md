# ADR 0001: Sans-I/O Protocol Core and Unix Process Supervision

Scope: Explains why `agent` separates pure sans-I/O byte translators (`Session`, `Errand`, `Models`) from its optional Linux/macOS process-group runner (`Run`), and why it avoids async runtimes and untested OS stubs.

## Status

Accepted

## Context

Driving coding-agent CLIs over bidirectional stdio pipes introduces two distinct problem domains:

1. **Protocol translation and state management**: parsing chunked JSON lines, queuing messages until threads/sessions initialize, accumulating turn usage, enforcing permission rules, and normalizing events across three evolving wire protocols.
2. **Process lifecycle and pipe I/O**: avoiding bidirectional pipe deadlocks when a child floods stdout or stops reading stdin, draining in-flight turns before closing stdin, and guaranteeing zero leaked subprocess trees when a run ends, is dropped, or its caller dies via `SIGKILL`.

Entangling protocol logic with subprocess I/O makes protocol edge cases hard to test deterministically and forces callers that already supervise processes (containers, sandboxes, custom event loops) to pay for a redundant process manager.

## Decision

1. **Pure sans-I/O core (`default = []`)**: `Session`, `Errand`, `Models`, and `Permissions` never spawn processes, open pipes, or call OS APIs. Callers pass arbitrarily chunked bytes to `read(&[u8])` and write returned reply bytes themselves. Recorded real-CLI transcripts replay deterministically across arbitrary byte splits with zero network or token cost.
2. **Non-blocking single-loop Unix carrier (`--features run`)**: `Run::start` drives non-blocking pipes alongside an exit descriptor (`pidfd_open` on Linux 5.3+, `kqueue` `EVFILT_PROC` on macOS) in one `poll` loop with zero async-runtime dependencies (`tokio` is not pulled).
3. **Process-group isolation with parent-death guard**: Each child runs in its own process group (`process_group(0)`), paired with a lightweight `/bin/sh` guard in its own process group blocked on a pipe from the caller. When the run finishes or drops, the carrier kills the process group before reaping the leader (preventing PGID reuse races) and signals the guard to exit; if the caller crashes or receives `SIGKILL`, EOF on the pipe triggers `kill -s KILL -- "-$pgid"`.
4. **Explicit Linux and macOS target boundary**: Unsupported targets fail cleanly at compile time when `--features run` is enabled rather than shipping untested stubs.

## Alternatives Considered

- **Async runtime (`tokio::process`)**: rejected because it pulls dozens of transitive dependencies into a small protocol library while still requiring custom Unix process-group and parent-death handling.
- **Blocking reader/writer thread pairs per pipe**: rejected for Unix sessions because non-blocking `poll` with `pidfd`/`kqueue` handles backpressure, immediate stop signals, and post-exit pipe draining without leaking blocked writer threads.
- **Keeping an untested Windows Job Object backend**: rejected because Windows was neither compiled nor exercised in CI and lacked Windows shell/path parity in `Permissions`.

## Consequences

- Callers with their own process supervision can embed `agent` with `default-features = false` (`serde_json` only).
- `Run` guarantees zero orphan process trees for processes that stay within the child's process group (processes that call `setsid` or create a new process group remain outside the group, as documented in `docs/spec.md`).
- Both Linux and macOS are continuously verified in GitHub Actions CI.

## Reversal Threshold

Revisit platform scope only if Windows CI runners, Windows shell/case-insensitive path permission semantics, and end-to-end Job Object tests are added and maintained continuously.
