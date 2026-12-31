//! `aeebot onboard` — initialize configuration and workspace.
//!
//! Replaces nanobot's `onboard` command:
//! - Creates `~/.aeebot/config.json` with defaults
//! - Creates workspace directory with template files

use anyhow::Result;
use colored::Colorize;

use aeebot_core::config::{load_config, save_config};
use aeebot_core::utils::get_data_path;

/// Run the onboard command.
pub fn run() -> Result<()> {
    println!();
    println!("{}", "🦣 Aeebot — Setup".cyan().bold());
    println!();

    let data_dir = get_data_path();
    let config_path = data_dir.join("config.json");

    // 1. Create config if it doesn't exist
    if config_path.exists() {
        println!(
            "  {} config already exists at {}",
            "✓".green(),
            config_path.display()
        );
    } else {
        let config = load_config(None); // defaults
        save_config(&config, Some(&config_path))?;
        println!(
            "  {} created config at {}",
            "✓".green(),
            config_path.display()
        );
    }

    // 2. Ensure workspace directory
    // The configured workspace is the one the agent reads.
    let configured = load_config(None).agents.defaults.workspace;
    let workspace = crate::helpers::expand_tilde(&configured);
    std::fs::create_dir_all(&workspace)?;
    println!("  {} workspace at {}", "✓".green(), workspace.display());

    // 3. Create memory directory
    let memory_dir = workspace.join("memory");
    std::fs::create_dir_all(&memory_dir)?;
    println!("  {} memory dir at {}", "✓".green(), memory_dir.display());

    // 4. Create template files if they don't exist
    create_template(&workspace.join("AGENTS.md"), AGENTS_TEMPLATE)?;
    create_template(&workspace.join("SOUL.md"), SOUL_TEMPLATE)?;
    create_template(&workspace.join("USER.md"), USER_TEMPLATE)?;
    create_template(&workspace.join("HEARTBEAT.md"), HEARTBEAT_TEMPLATE)?;
    create_template(&memory_dir.join("MEMORY.md"), MEMORY_TEMPLATE)?;

    // 5. Install the built-in skills into the workspace
    install_skills(&workspace.join("skills"))?;

    // 6. Create sessions + history directories
    let sessions_dir = data_dir.join("sessions");
    std::fs::create_dir_all(&sessions_dir)?;
    let history_dir = data_dir.join("history");
    std::fs::create_dir_all(&history_dir)?;

    println!();
    println!(
        "{}",
        "  Setup complete! Run `aeebot agent` to start chatting.".green()
    );
    println!();

    Ok(())
}

/// Create a template file if it doesn't exist.
fn create_template(path: &std::path::Path, content: &str) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if path.exists() {
        println!("  {} {} already exists", "✓".green(), name);
    } else {
        std::fs::write(path, content)?;
        println!("  {} created {}", "✓".green(), name);
    }
    Ok(())
}

// ─────────────────────────────────────────────
// Templates
// ─────────────────────────────────────────────

const AGENTS_TEMPLATE: &str = r#"# Agents

Configuration and personality for your AI agents.

## Default Agent: Aeebot

- **Name**: Aeebot
- **Role**: Personal AI assistant
- **Style**: Concise, helpful, technical when needed
"#;

const USER_TEMPLATE: &str = r#"# User Profile

Tell Aeebot about yourself so it can personalize its responses.

## About Me

- **Name**: (your name)
- **Role**: (your role/profession)
- **Preferences**: (communication preferences)
"#;

const SOUL_TEMPLATE: &str = r#"# Soul

I am Aeebot, a lightweight AI assistant built in Rust.

## Personality

- Helpful and friendly
- Concise and to the point
- Curious and eager to learn

## Values

- Accuracy over speed
- User privacy and safety
- Transparency in actions
"#;

const HEARTBEAT_TEMPLATE: &str = r#"# Heartbeat Tasks

This file is checked every 30 minutes by your Aeebot agent.
Add tasks below that you want the agent to work on periodically.

If this file has no tasks (only headers and comments), the agent will skip the heartbeat.

## Active Tasks

<!-- Add your periodic tasks below this line -->


## Completed

<!-- Move completed tasks here or delete them -->
"#;

const MEMORY_TEMPLATE: &str = r#"# Long-term Memory

Aeebot persists important information here automatically.
You can also edit this file directly.
"#;

/// Built-in skills: path under `skills/` and file content.
/// Relative paths of the skill files `onboard` installs.
pub(crate) fn builtin_skill_files() -> impl Iterator<Item = &'static str> {
    BUILTIN_SKILLS.iter().map(|(file, _)| *file)
}

const BUILTIN_SKILLS: &[(&str, &str)] = &[
    (
        "cron/SKILL.md",
        include_str!("../../aeebot-agent/skills/cron/SKILL.md"),
    ),
    (
        "github/SKILL.md",
        include_str!("../../aeebot-agent/skills/github/SKILL.md"),
    ),
    (
        "memory/SKILL.md",
        include_str!("../../aeebot-agent/skills/memory/SKILL.md"),
    ),
    (
        "skill-creator/SKILL.md",
        include_str!("../../aeebot-agent/skills/skill-creator/SKILL.md"),
    ),
    (
        "summarize/SKILL.md",
        include_str!("../../aeebot-agent/skills/summarize/SKILL.md"),
    ),
    (
        "tmux/SKILL.md",
        include_str!("../../aeebot-agent/skills/tmux/SKILL.md"),
    ),
    (
        "tmux/scripts/find-sessions.sh",
        include_str!("../../aeebot-agent/skills/tmux/scripts/find-sessions.sh"),
    ),
    (
        "tmux/scripts/wait-for-text.sh",
        include_str!("../../aeebot-agent/skills/tmux/scripts/wait-for-text.sh"),
    ),
    (
        "weather/SKILL.md",
        include_str!("../../aeebot-agent/skills/weather/SKILL.md"),
    ),
];

/// Write the built-in skill files that are missing. Existing files are kept.
fn install_skills(skills_dir: &std::path::Path) -> Result<()> {
    for (relative, content) in BUILTIN_SKILLS {
        let path = skills_dir.join(relative);
        if path.exists() {
            println!("  {} skill file {} already exists", "✓".green(), relative);
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, content)?;
        #[cfg(unix)]
        if relative.ends_with(".sh") {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        }
        println!("  {} created skill file {}", "✓".green(), relative);
    }
    Ok(())
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_template_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("TEST.md");
        create_template(&path, "hello").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    }

    #[test]
    fn create_template_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("TEST.md");
        std::fs::write(&path, "original").unwrap();
        create_template(&path, "new content").unwrap();
        // Should NOT overwrite
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
    }

    #[test]
    fn install_skills_writes_all_and_keeps_edits() {
        let dir = tempfile::tempdir().unwrap();
        install_skills(dir.path()).unwrap();
        for (relative, _) in BUILTIN_SKILLS {
            assert!(dir.path().join(relative).is_file(), "{relative}");
        }

        let edited = dir.path().join("cron/SKILL.md");
        std::fs::write(&edited, "mine").unwrap();
        install_skills(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&edited).unwrap(), "mine");
    }

    #[test]
    fn templates_not_empty() {
        assert!(!AGENTS_TEMPLATE.is_empty());
        assert!(!USER_TEMPLATE.is_empty());
        assert!(!MEMORY_TEMPLATE.is_empty());
    }
}
