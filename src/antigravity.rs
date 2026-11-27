//! Antigravity: the arguments of `agy acp`, where it speaks the Agent Client
//! Protocol, and what it has of its own there.

use serde_json::json;

use crate::acp::{self, Agent};
use crate::{Chat, Conversation, Needs, Permissions};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one each time it starts.
    destinations: &[
        ("daily-cloudcode-pa.googleapis.com", 443),
        ("oauth2.googleapis.com", 443),
    ],
    login: ".gemini/antigravity-cli/antigravity-oauth-token",
    conversations: ".gemini/antigravity-cli/conversations",
    no_update: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
};

/// The arguments of a run, and how to speak with its program.
///
/// A one-shot run goes over this protocol too. Antigravity has another form
/// for one prompt, `agy --print`, which takes no instructions for the agent.
pub(crate) fn session(conversation: &Conversation) -> (Vec<String>, Box<dyn Chat + Send>) {
    let mut arguments = vec!["acp".to_owned()];
    let mut settings = Vec::new();
    match conversation.permissions {
        // The mode in which Antigravity asks before edits and commands. A
        // user may have saved another one as the mode sessions start in.
        Permissions::Ask => settings.push(("mode", "default".to_owned())),
        // The mode in which it changes the files of the folder without
        // asking.
        Permissions::Edits => settings.push(("mode", "accept-edits".to_owned())),
        Permissions::Everything => arguments.push("--dangerously-skip-permissions".to_owned()),
    }
    if let Some(model) = &conversation.model {
        settings.push(("model", model.clone()));
    }
    if let Some(effort) = &conversation.effort {
        settings.push(("thought_level", effort.clone()));
    }
    // Antigravity takes the instructions in a field of its own.
    let instructions = conversation.instructions.as_ref();
    let meta = instructions
        .map(|instructions| json!({"antigravity": {"systemPrompt": {"append": instructions}}}));
    let agent = Agent {
        meta,
        settings,
        // Its instructions and what it may do are set above, as its own.
        preface: None,
        allows: Permissions::Ask,
    };
    (arguments, acp::chat(conversation, agent))
}
