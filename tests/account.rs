//! Errands on an account, with what the real programs wrote on 27 November
//! 2026, cut down: where to sign in, what came of it, and the limits of a
//! plan. No test here starts a program.

use agent::{Cli, Errand, Error, Limit, Link, ModelInfo, Models, Operation, Outcome};

fn failed(result: Result<Outcome, Error>) -> String {
    match result {
        Err(Error::ErrandFailed(reason)) => reason,
        other => panic!("expected errand failure, got {other:?}"),
    }
}

fn outcome_eq(a: &Result<Outcome, Error>, b: &Result<Outcome, Error>) {
    match (a, b) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        (Err(Error::ErrandFailed(a)), Err(Error::ErrandFailed(b))) => assert_eq!(a, b),
        _ => panic!("outcomes differ: {a:?} vs {b:?}"),
    }
}

/// An errand that has read these bytes, cut at every place: one byte at a
/// time and all at once read the same.
fn read(cli: Cli, operation: Operation, written: &str) -> Errand {
    let mut whole = Errand::new(cli, operation);
    whole.read(written.as_bytes());
    let mut cut = Errand::new(cli, operation);
    for byte in written.as_bytes() {
        cut.read(&[*byte]);
    }
    assert_eq!(cut.link(), whole.link());
    outcome_eq(&cut.outcome(true), &whole.outcome(true));
    outcome_eq(&cut.outcome(false), &whole.outcome(false));
    whole
}

/// The link of a sign-in.
fn link(url: &str, code: Option<&str>) -> Option<Link> {
    let url = url.to_owned();
    let code = code.map(str::to_owned);
    Some(Link { url, code })
}

/// Each CLI says where to sign in its own way: inside the escape of a
/// terminal link, in colours with a code to type, or with its `&` written
/// as HTML writes it. The library gives the page and the code alike, and a
/// sign-in that failed says why, as the program said it last.
#[test]
fn each_cli_says_where_to_sign_in() {
    let claude = concat!(
        "Opening browser to sign in…\n",
        "If the browser didn't open, visit:\n",
        "\u{1b}]8;;https://claude.ai/oauth/authorize?z-gX\u{7}https://claude.ai/oauth/authorize?z-gX",
        "\u{1b}]8;;\u{7}\n",
        "Paste code here if prompted > ",
    );
    let mut errand = read(Cli::ClaudeCode, Operation::SignIn, claude);
    let expected = link("https://claude.ai/oauth/authorize?z-gX", None);
    assert_eq!(errand.link().cloned(), expected);
    // The prompt that waits for the code is not part of what comes after.
    assert_eq!(errand.code(" a1#b2\n"), b"a1#b2\n");
    errand.read(b"Couldn't log in: That code wasn't accepted.\n");
    assert_eq!(errand.outcome(true).unwrap(), Outcome::SignedIn);
    let reason = "Couldn't log in: That code wasn't accepted.";
    assert_eq!(failed(errand.outcome(false)), reason);

    let codex = concat!(
        "Follow these steps to sign in with ChatGPT using device code authorization:\n",
        "\n1. Open this link in your browser and sign in to your account\n",
        "   \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m\n",
        "\n2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n",
        "   \u{1b}[94m75HG-QYFPV\u{1b}[0m\n",
    );
    // The link comes once its code has come too.
    let (shown, code) = codex.split_at(codex.find("   \u{1b}[94m75HG").unwrap());
    let mut errand = Errand::new(Cli::Codex, Operation::SignIn);
    errand.read(shown.as_bytes());
    assert_eq!(errand.link(), None);
    errand.read(code.as_bytes());
    let expected = link("https://auth.openai.com/codex/device", Some("75HG-QYFPV"));
    assert_eq!(errand.link().cloned(), expected);
    assert_eq!(
        read(Cli::Codex, Operation::SignIn, codex).link().cloned(),
        expected
    );

    let antigravity = concat!(
        "Open this link in a browser to log in with Google:\n",
        "\n  https://accounts.google.com/o/oauth2/auth?access_type=offline&amp;client_id=1071\n",
        "\nThen paste the authorization code, or the full URL of the page you land on, and press Enter:\n",
    );
    let errand = read(Cli::Antigravity, Operation::SignIn, antigravity);
    let expected = "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071";
    assert_eq!(errand.link().cloned(), link(expected, None));
    // A sign-in keeps the input of its program open: it may wait for a
    // code.
    assert!(!errand.done_writing());
}

/// A limit of a plan.
fn limit(covers: Option<&str>, window_minutes: u64, used: f64, resets_at: Option<u64>) -> Limit {
    let covers = covers.map(str::to_owned);
    let window_minutes = Some(window_minutes);
    Limit {
        covers,
        window_minutes,
        used,
        resets_at,
    }
}

/// Claude Code reports the usage of the plan of a home that is signed in,
/// and nothing of it for one that is signed out. Without its servers, it
/// reports no limit, which is not the same.
#[test]
fn claude_code_reads_an_account_from_its_report() {
    let report = r#"{"type":"assistant","usage_report":{"rate_limits":{"limits":[{"kind":"session","percent":3,"resets_at":"2026-11-28T10:20:00.182642+00:00","scope":null},{"kind":"weekly_scoped","percent":73,"resets_at":"2026-12-02T06:00:00.182817+00:00","scope":{"model":{"display_name":"Fable"},"surface":null}}]}}}"#;
    let result = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":0}"#;
    let errand = read(
        Cli::ClaudeCode,
        Operation::Read,
        &format!("{report}\n{result}\n"),
    );
    let limits = vec![
        limit(None, 300, 0.03, Some(1_795_861_200)),
        limit(Some("Fable"), 10_080, 0.73, Some(1_796_191_200)),
    ];
    assert_eq!(errand.outcome(true).unwrap(), Outcome::Limits(limits));
    // It has nothing to write.
    assert!(errand.done_writing());

    let signed_out = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Estimated cost: $0.0000"}]}}"#;
    let errand = read(
        Cli::ClaudeCode,
        Operation::Read,
        &format!("{signed_out}\n{result}\n"),
    );
    assert_eq!(errand.outcome(true).unwrap(), Outcome::SignedOut);

    let offline = r#"{"type":"assistant","usage_report":{"rate_limits":{"limits":null}}}"#;
    let errand = read(
        Cli::ClaudeCode,
        Operation::Read,
        &format!("{offline}\n{result}\n"),
    );
    let failed_msg = "Claude Code could not read the limits of the plan";
    assert_eq!(failed(errand.outcome(true)), failed_msg);
}

/// Codex is asked for its account and for the limits of its plan, and its
/// input closes once both are answered.
#[test]
fn codex_reads_an_account_from_its_app_server() {
    let errand = Errand::new(Cli::Codex, Operation::Read);
    assert_eq!(errand.arguments(), ["app-server"]);
    let opening = String::from_utf8(errand.opening()).unwrap();
    assert!(opening.contains(r#""method":"account/read""#));
    assert!(opening.contains(r#""method":"account/rateLimits/read""#));
    assert!(!errand.done_writing());

    let account = r#"{"id":1,"result":{"account":{"type":"chatgpt","planType":"pro"},"requiresOpenaiAuth":true}}"#;
    let limits = r#"{"id":2,"result":{"rateLimits":{},"rateLimitsByLimitId":{"codex":{"limitId":"codex","limitName":null,"primary":{"usedPercent":25,"windowDurationMins":10080,"resetsAt":1796448862},"secondary":null},"spark":{"limitId":"spark","limitName":"Spark","primary":{"usedPercent":50,"windowDurationMins":300,"resetsAt":null},"secondary":null}}}}"#;
    let started = r#"{"id":0,"result":{"userAgent":"codex"}}"#;
    let errand = read(
        Cli::Codex,
        Operation::Read,
        &format!("{started}\n{limits}\n{account}\n"),
    );
    let expected = vec![
        limit(None, 10_080, 0.25, Some(1_796_448_862)),
        limit(Some("Spark"), 300, 0.5, None),
    ];
    assert_eq!(errand.outcome(true).unwrap(), Outcome::Limits(expected));
    assert!(errand.done_writing());

    let account = r#"{"id":1,"result":{"account":null,"requiresOpenaiAuth":true}}"#;
    let limits = r#"{"id":2,"error":{"code":-32600,"message":"codex account authentication required to read rate limits"}}"#;
    let errand = read(
        Cli::Codex,
        Operation::Read,
        &format!("{limits}\n{account}\n"),
    );
    assert_eq!(errand.outcome(true).unwrap(), Outcome::SignedOut);

    // API key authentication is recognized with a discouragement warning.
    let api_account = r#"{"id":1,"result":{"account":{"type":"apiKey"}}}"#;
    let errand = read(
        Cli::Codex,
        Operation::Read,
        &format!("{api_account}\n{limits}\n"),
    );
    assert_eq!(
        errand.outcome(true).unwrap(),
        Outcome::ApiKey {
            source: Some("OPENAI_API_KEY".into()),
            warning: agent::API_KEY_WARNING.into(),
        }
    );

    // A program that ended before it answered says why, even without a
    // trailing newline.
    let errand = read(Cli::Codex, Operation::Read, "error: no such server\n");
    assert_eq!(failed(errand.outcome(false)), "error: no such server");
    let errand = read(Cli::Codex, Operation::Read, "error: no newline");
    assert_eq!(failed(errand.outcome(false)), "error: no newline");
}

/// Antigravity reports one line for each limit, with the share that
/// remains, and 1970 for a window that has not started. For a home that is
/// signed out, it says that it needs a sign-in: at once when its input is
/// closed, and after asking for one when it is not.
#[test]
fn antigravity_reads_an_account_from_its_lines() {
    let report = concat!(
        "Gemini Models\tWeekly Limit Remaining\t78%\t2026-12-03T07:14:07Z\n",
        "Claude and GPT models\tFive Hour Limit Remaining\t100%\t1970-01-01T00:00:00Z\n",
        "\n",
    );
    let errand = read(Cli::Antigravity, Operation::Read, report);
    let limits = vec![
        limit(Some("Gemini Models"), 10_080, 0.22, Some(1_796_282_047)),
        limit(Some("Claude and GPT models"), 300, 0.0, None),
    ];
    assert_eq!(errand.outcome(true).unwrap(), Outcome::Limits(limits));

    // Antigravity also parses structured JSON quota reports when emitted.
    let json_report = r#"{"limits":[{"covers":"Gemini","windowMinutes":10080,"remainingPercent":75.0,"resetsAt":"2026-12-03T07:14:07Z"}]}"#;
    let errand = read(
        Cli::Antigravity,
        Operation::Read,
        &format!("{json_report}\n"),
    );
    assert_eq!(
        errand.outcome(true).unwrap(),
        Outcome::Limits(vec![limit(
            Some("Gemini"),
            10_080,
            0.25,
            Some(1_796_282_047)
        )])
    );

    // Antigravity reads account usage through `agy usage --json`.
    let errand = Errand::new(Cli::Antigravity, Operation::Read);
    assert_eq!(errand.arguments(), ["usage", "--json"]);
    assert!(errand.done_writing());

    let asked = concat!(
        "Authentication required. Please visit the URL to log in:\n",
        "  https://accounts.google.com/o/oauth2/auth?access_type=offline\n",
        "Error: authentication timed out.\n",
        "error: authentication failed or timed out\n",
    );
    let errand = read(Cli::Antigravity, Operation::Read, asked);
    assert_eq!(errand.outcome(false).unwrap(), Outcome::SignedOut);
    let closed = concat!(
        "Error: authentication required. Run 'agy' to log in, then retry.\n",
        "error: authentication failed or timed out\n",
    );
    let errand = read(Cli::Antigravity, Operation::Read, closed);
    assert_eq!(errand.outcome(false).unwrap(), Outcome::SignedOut);
    let please = "\r⠋ Fetching usage...\rError: Please sign in to view account usage. Launch the CLI without arguments to sign in.\n";
    let errand = read(Cli::Antigravity, Operation::Read, please);
    assert_eq!(errand.outcome(false).unwrap(), Outcome::SignedOut);

    // A signed-in account with no published quota summary returns empty limits.
    let no_quota = "Error: no quota summary is available for this account\n";
    let errand = read(Cli::Antigravity, Operation::Read, no_quota);
    assert_eq!(errand.outcome(false).unwrap(), Outcome::Limits(Vec::new()));

    // It signs out with the request of `agy acp`.
    let errand = Errand::new(Cli::Antigravity, Operation::SignOut);
    assert_eq!(errand.arguments(), ["acp"]);
    assert!(
        String::from_utf8(errand.opening())
            .unwrap()
            .contains(r#""method":"logout""#)
    );
    let started = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}"#;
    let answered = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
    let errand = read(
        Cli::Antigravity,
        Operation::SignOut,
        &format!("{started}\n{answered}\n"),
    );
    assert_eq!(errand.outcome(true).unwrap(), Outcome::SignedOut);
    assert!(errand.done_writing());
}

/// Model discovery parses each CLI's catalog uniformly, regardless of byte
/// chunking, and reports errors cleanly.
#[test]
fn each_cli_lists_available_models_and_efforts() {
    let feed = |cli: Cli, bytes: &str, ok: bool| {
        let mut whole = Models::new(cli);
        whole.read(bytes.as_bytes());
        let mut single = Models::new(cli);
        for b in bytes.as_bytes() {
            single.read(&[*b]);
        }
        assert_eq!(whole.done_writing(), single.done_writing());
        let a = whole.outcome(ok);
        let b = single.outcome(ok);
        match (&a, &b) {
            (Ok(x), Ok(y)) => assert_eq!(x, y),
            (Err(Error::ErrandFailed(x)), Err(Error::ErrandFailed(y))) => assert_eq!(x, y),
            _ => panic!("chunking mismatch: {a:?} vs {b:?}"),
        }
        (whole.done_writing(), a)
    };

    // Claude Code: initialize control_response.
    let claude = concat!(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"models","response":{"models":["#,
        r#"{"value":"default","displayName":"Default","description":"Best","supportedEffortLevels":["low","high"]},"#,
        r#"{"value":"claude-haiku-4-5","displayName":"Haiku","description":"Fast"}"#,
        r#"]}}}"#,
        "\n",
    );
    let (done, listed) = feed(Cli::ClaudeCode, claude, true);
    assert!(done);
    assert_eq!(
        listed.unwrap(),
        [
            ModelInfo {
                id: "default".into(),
                name: Some("Default".into()),
                description: Some("Best".into()),
                efforts: vec!["low".into(), "high".into()],
                default_effort: None,
                is_default: true,
            },
            ModelInfo {
                id: "claude-haiku-4-5".into(),
                name: Some("Haiku".into()),
                description: Some("Fast".into()),
                efforts: Vec::new(),
                default_effort: None,
                is_default: false,
            },
        ]
    );

    // Codex: model/list skips hidden entries and extracts effort levels + default.
    let codex = concat!(
        r#"{"id":0,"result":{}}"#,
        "\n",
        r#"{"id":1,"result":{"data":["#,
        r#"{"id":"gpt-6.2-sol","model":"gpt-6.2-sol","displayName":"GPT-6.2-Sol","description":"Go-to","hidden":false,"isDefault":true,"defaultReasoningEffort":"medium","supportedReasoningEfforts":[{"reasoningEffort":"low","description":"Fast"},{"reasoningEffort":"medium","description":"Balanced"}]},"#,
        r#"{"id":"hidden-1","model":"hidden-1","displayName":"Hidden","description":"","hidden":true,"isDefault":false,"defaultReasoningEffort":"low","supportedReasoningEfforts":[]}"#,
        r#"]}}"#,
        "\n",
    );
    let (done, listed) = feed(Cli::Codex, codex, true);
    assert!(done);
    assert_eq!(
        listed.unwrap(),
        [ModelInfo {
            id: "gpt-6.2-sol".into(),
            name: Some("GPT-6.2-Sol".into()),
            description: Some("Go-to".into()),
            efforts: vec!["low".into(), "medium".into()],
            default_effort: Some("medium".into()),
            is_default: true,
        }]
    );

    // Antigravity: `agy models` strips spinner carriage returns and ANSI escapes.
    let agy = concat!(
        "\r\x1b[36m⠋ Fetching available models...\x1b[0m\rgemini-4-neon-high      Gemini 4 Neon (High)\n",
        "gemini-3.8-flash-low    Gemini 3.8 Flash (Low)\n",
    );
    let (done, listed) = feed(Cli::Antigravity, agy, true);
    assert!(done);
    assert_eq!(
        listed.unwrap(),
        [
            ModelInfo {
                id: "gemini-4-neon-high".into(),
                name: Some("Gemini 4 Neon (High)".into()),
                description: None,
                efforts: Vec::new(),
                default_effort: None,
                is_default: false,
            },
            ModelInfo {
                id: "gemini-3.8-flash-low".into(),
                name: Some("Gemini 3.8 Flash (Low)".into()),
                description: None,
                efforts: Vec::new(),
                default_effort: None,
                is_default: false,
            },
        ]
    );
    let (_, failed_agy) = feed(Cli::Antigravity, "Error: not logged in\n", false);
    assert!(matches!(failed_agy, Err(Error::ErrandFailed(msg)) if msg == "Error: not logged in"));
}
