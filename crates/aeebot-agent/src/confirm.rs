//! Sensitive shell commands wait for the user's word.
//!
//! The model cannot release a held command: the program keeps the exact call
//! and runs it only when the same sender's next message is a confirmation.
//! The command list is a best-effort filter, like the deny-list, not a sandbox.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::RegexSet;
use serde_json::Value;

use crate::tools::shell::is_denied;
use crate::tools::ToolRegistry;

/// How long a held command can still be confirmed.
const TTL: Duration = Duration::from_secs(10 * 60);

/// Start of a command: line start, a shell separator, a program that runs its
/// argument (`sudo`, `xargs`, `find -exec`, `sh -c`), then an optional path.
const START: &str =
    r#"(?:^|[;&|(\n]\s*|\b(?:sudo|xargs)\s+|\s-exec(?:dir)?\s+|\s-c\s+["'])(?:/[^\s/]+)*/?"#;

static SENSITIVE: LazyLock<RegexSet> = LazyLock::new(|| {
    let at_start = [
        r"(?:rm|unlink|shred|truncate)(?:\s|$)",
        r"(?:kill|pkill|killall)(?:\s|$)",
        r"sudo(?:\s|$)",
    ]
    .map(|pattern| format!("{START}{pattern}"));
    let anywhere = [
        r"\bgit\s+(?:-\S+\s+)*(?:push|clean|restore|reset\s+--hard|checkout\s+--|branch\s+-d)",
        r"\b(?:drop\s+(?:table|database|schema)|truncate\s+table)\b",
        r"\bcurl\b.*(?:-x\s*|--request[\s=]+)delete\b",
        r"\b(?:docker\s+(?:rm|rmi|system\s+prune)|kubectl\s+delete|terraform\s+(?:apply|destroy))\b",
    ]
    .map(String::from);
    RegexSet::new(at_start.iter().chain(&anywhere)).expect("valid confirmation patterns")
});

/// Whether `command` must wait for the user. Denied commands do not: they are
/// refused by `exec` itself, confirmed or not.
pub(crate) fn needs_confirmation(command: &str) -> bool {
    let lower = command.to_lowercase();
    SENSITIVE.is_match(&lower) && !is_denied(&lower)
}

/// Whether this tool call is an `exec` (under any alias) that must wait.
pub(crate) fn is_sensitive_call(
    tools: &ToolRegistry,
    name: &str,
    params: &HashMap<String, Value>,
) -> bool {
    tools.resolve_name(name).as_deref() == Some("exec")
        && params
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(needs_confirmation)
}

/// Whether the message is nothing but a confirmation.
pub(crate) fn is_confirmation(message: &str) -> bool {
    let word = message.trim().trim_end_matches(['.', '!']).to_lowercase();
    matches!(
        word.as_str(),
        "confirm" | "confirmo" | "confirma" | "confirmar"
    )
}

/// An `exec` call waiting for its sender to confirm it.
pub(crate) struct Held {
    pub params: HashMap<String, Value>,
    since: Instant,
}

impl Held {
    pub fn command(&self) -> &str {
        self.params
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn expired(&self) -> bool {
        self.since.elapsed() > TTL
    }

    /// The question the user sees, written by the program from the held call.
    pub fn question(&self) -> String {
        let command: Vec<String> = self
            .command()
            .lines()
            .map(|line| format!("    {line}"))
            .collect();
        let mut question = format!(
            "⚠️ Not run yet, it needs your confirmation:\n\n{}",
            command.join("\n")
        );
        if let Some(dir) = self.params.get("working_dir").and_then(Value::as_str) {
            question.push_str(&format!("\n\nin `{dir}`"));
        }
        question
            .push_str("\n\nReply `confirm` (or `confirma`) to run it. Any other reply cancels it.");
        question
    }
}

/// A session and one of its senders.
type Owner = (String, String);

/// Held calls, at most one per owner, so people in a group do not block each other.
#[derive(Default)]
pub(crate) struct Confirmations(Mutex<HashMap<Owner, Held>>);

impl Confirmations {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Owner, Held>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn owner(session: &str, sender: &str) -> Owner {
        (session.to_string(), sender.to_string())
    }

    /// Keep the call. `false` if this owner already has one waiting.
    pub fn hold(&self, session: &str, sender: &str, params: HashMap<String, Value>) -> bool {
        let mut held = self.lock();
        let owner = Self::owner(session, sender);
        if held.contains_key(&owner) {
            return false;
        }
        let call = Held {
            params,
            since: Instant::now(),
        };
        held.insert(owner, call);
        true
    }

    /// Remove the call `sender` is answering, if any.
    pub fn take(&self, session: &str, sender: &str) -> Option<Held> {
        self.lock().remove(&Self::owner(session, sender))
    }

    pub fn question(&self, session: &str, sender: &str) -> Option<String> {
        self.lock()
            .get(&Self::owner(session, sender))
            .map(Held::question)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_commands_wait_and_others_run() {
        for command in [
            "rm notes.txt",
            "cd x && rm a",
            "ls | xargs rm",
            "git push origin main",
            "git reset --hard HEAD~1",
            "psql -c 'DROP TABLE users'",
            "curl -X DELETE https://api/x",
            "kubectl delete pod a",
            "sudo ls",
            "kill 123",
            "/bin/rm notes.txt",
            "find . -name '*.log' -exec rm {} ;",
            "bash -c 'rm notes.txt'",
        ] {
            assert!(needs_confirmation(command), "{command}");
        }
        for command in [
            "ls -la",
            "git status",
            "grep -rn kill src",
            "echo confirm",
            "curl https://example.com",
            "cargo test",
        ] {
            assert!(!needs_confirmation(command), "{command}");
        }
        // Denied outright, so never offered for confirmation.
        assert!(!needs_confirmation("rm -rf build"));
    }

    #[test]
    fn only_a_bare_confirmation_counts() {
        for yes in ["confirm", " Confirma. ", "CONFIRMO!"] {
            assert!(is_confirmation(yes), "{yes}");
        }
        for no in ["yes", "confirm later", "não confirma", "ok"] {
            assert!(!is_confirmation(no), "{no}");
        }
    }

    #[test]
    fn a_held_call_belongs_to_its_sender() {
        let held = Confirmations::default();
        let params = HashMap::from([("command".to_string(), Value::from("rm a"))]);
        assert!(held.hold("cli:x", "ana", params.clone()));
        assert!(!held.hold("cli:x", "ana", params.clone()));
        assert!(held.take("cli:x", "bruno").is_none());
        assert!(held.question("cli:x", "bruno").is_none());
        assert!(held.hold("cli:x", "bruno", params));
        assert_eq!(held.take("cli:x", "ana").unwrap().command(), "rm a");
        assert!(held.take("cli:x", "ana").is_none());
    }
}
