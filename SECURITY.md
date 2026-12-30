# Security Policy

## Supported Versions

Security fixes are released on the latest `0.x` minor release (and the latest major release once `1.0.0` is tagged).

## Reporting a Vulnerability

**Do not open a public GitHub issue for security vulnerabilities.**

Report vulnerabilities privately through GitHub Security Advisories:

- https://github.com/x-tangent-lab/agent/security/advisories/new

Include as much of the following as you can:
- Affected component and version (`Session`, `Permissions` / `rules`, `claude` / `codex` / `antigravity` adapter, `Errand`, `Models`, saved `sessions`, `Run` / process-group supervision, `serde` layer, or the `agent` CLI) plus the wrapped CLI binary version.
- Minimal reproduction configuration, wire transcript, or Rust API invocation and OS/kernel details.
- Impact assessment (permission-rule or deny-precedence bypass, shell metacharacter or URL host parser differential, CLI flag injection or path/symlink escape in session management, unprompted tool execution or subagent/web-search escape, credential or desktop keyring leakage across isolated homes, or orphan process-tree leaks).

## Response Timeline

- **Acknowledgement:** within 72 hours.
- **Triage & plan:** within 7 days.
- **Fix & coordinated disclosure:** we coordinate fix release and advisory publication with the reporter before publishing details.
