//! `aeebot doctor` — check the setup and say how to fix what is wrong.
//!
//! No model is called unless `--ping` is given.

use std::path::Path;

use anyhow::Result;
use colored::Colorize;
use serde::Serialize;

use aeebot_core::config::{load_config, Config};
use aeebot_core::types::Message;
use aeebot_core::utils::get_data_path;
use aeebot_providers::http_provider::create_provider;
use aeebot_providers::traits::{LlmProvider, LlmRequestConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Serialize)]
struct Check {
    name: &'static str,
    level: Level,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fix: Option<String>,
}

impl Check {
    fn ok(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            level: Level::Ok,
            detail: detail.into(),
            fix: None,
        }
    }

    fn problem(
        name: &'static str,
        level: Level,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            name,
            level,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }
}

/// The file itself: loading silently falls back to defaults when it is broken.
fn check_config(path: &Path) -> Check {
    const NAME: &str = "config";
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) => {
            return Check::problem(
                NAME,
                Level::Fail,
                format!("cannot read {}: {e}", path.display()),
                "run `aeebot onboard`",
            )
        }
    };
    match serde_json::from_str::<serde_json::Value>(&content) {
        Ok(_) => Check::ok(NAME, path.display().to_string()),
        Err(e) => Check::problem(
            NAME,
            Level::Fail,
            format!("invalid JSON, so defaults are being used: {e}"),
            format!("fix {}", path.display()),
        ),
    }
}

fn check_workspace(workspace: &Path) -> Check {
    if workspace.is_dir() {
        Check::ok("workspace", workspace.display().to_string())
    } else {
        Check::problem(
            "workspace",
            Level::Fail,
            format!("{} does not exist", workspace.display()),
            "run `aeebot onboard`",
        )
    }
}

fn check_skills(workspace: &Path) -> Check {
    let missing: Vec<&str> = crate::onboard::builtin_skill_files()
        .filter(|file| !workspace.join("skills").join(file).is_file())
        .collect();
    if missing.is_empty() {
        Check::ok("skills", "built-in skills installed")
    } else {
        Check::problem(
            "skills",
            Level::Warn,
            format!("missing: {}", missing.join(", ")),
            "run `aeebot onboard` (existing files are kept)",
        )
    }
}

fn check_pdf_reader() -> Check {
    match std::process::Command::new("pdftotext").arg("-v").output() {
        Ok(_) => Check::ok("pdf", "pdftotext found"),
        Err(_) => Check::problem(
            "pdf",
            Level::Warn,
            "pdftotext not found, so PDFs cannot be read",
            "install poppler (macOS) or poppler-utils (Linux)",
        ),
    }
}

fn check_confirmation(config: &Config) -> Check {
    if config.tools.exec.confirm {
        Check::ok("confirmation", "sensitive commands wait for you")
    } else {
        Check::problem(
            "confirmation",
            Level::Warn,
            "sensitive commands run without asking",
            "set tools.exec.confirm to true",
        )
    }
}

async fn check_model(config: &Config, ping: bool) -> Check {
    const NAME: &str = "model";
    let model = &config.agents.defaults.model;
    let provider = match create_provider(model, &config.providers.to_map()) {
        Ok(provider) => provider,
        Err(e) => return Check::problem(NAME, Level::Fail, e, "add the provider to config.json"),
    };
    if !ping {
        return Check::ok(NAME, format!("{model} (not called; use --ping)"));
    }

    let request = LlmRequestConfig {
        max_tokens: 16,
        temperature: 0.0,
    };
    let response = provider
        .chat(&[Message::user("Reply with OK.")], None, model, &request)
        .await;
    // The provider reports failures as a reply without a finish reason.
    match response.content {
        Some(error) if response.finish_reason.is_none() && error.starts_with("Error") => {
            Check::problem(
                NAME,
                Level::Fail,
                error,
                "check the key, the address and that the model server is running",
            )
        }
        _ => Check::ok(NAME, format!("{model} answered")),
    }
}

/// Run the checks. Returns an error when any of them failed.
pub async fn run(ping: bool, json: bool) -> Result<()> {
    let config = load_config(None);
    let workspace = crate::helpers::expand_tilde(&config.agents.defaults.workspace);
    let checks = [
        check_config(&get_data_path().join("config.json")),
        check_workspace(&workspace),
        check_model(&config, ping).await,
        check_skills(&workspace),
        check_pdf_reader(),
        check_confirmation(&config),
    ];

    if json {
        println!("{}", serde_json::to_string_pretty(&checks)?);
    } else {
        for check in &checks {
            let mark = match check.level {
                Level::Ok => "✓".green(),
                Level::Warn => "!".yellow(),
                Level::Fail => "✗".red(),
            };
            println!("{mark} {:<13} {}", check.name, check.detail);
            if let Some(fix) = &check.fix {
                println!("  {:<13} {}", "", format!("→ {fix}").dimmed());
            }
        }
    }

    let failed = checks.iter().filter(|c| c.level == Level::Fail).count();
    anyhow::ensure!(failed == 0, "{failed} check(s) failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_config_fails_with_a_fix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        assert_eq!(check_config(&path).level, Level::Fail);

        std::fs::write(&path, "{ not json").unwrap();
        let broken = check_config(&path);
        assert_eq!(broken.level, Level::Fail);
        assert!(broken.fix.is_some());

        std::fs::write(&path, "{}").unwrap();
        assert_eq!(check_config(&path).level, Level::Ok);
    }

    #[test]
    fn missing_skills_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let check = check_skills(dir.path());
        assert_eq!(check.level, Level::Warn);
        assert!(check.detail.contains("memory/SKILL.md"), "{}", check.detail);
    }
}
