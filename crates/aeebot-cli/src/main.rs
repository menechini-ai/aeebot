//! Aeebot CLI — entry point.
//!
//! Replaces nanobot's `cli/commands.py` (Typer app).
//!
//! # Commands
//!
//! - `aeebot agent [-m MESSAGE] [-s SESSION]` — main chat (single-shot or REPL)
//! - `aeebot onboard` — initialize config + workspace
//! - `aeebot status` — show configuration and provider status
//! - `aeebot doctor [--ping] [--json]` — check the setup

mod channels_cmd;
mod cron_cmd;
mod doctor;
mod exec_config;
mod gateway;
mod helpers;
mod onboard;
mod repl;
mod status;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use tracing::info;

use aeebot_agent::AgentLoop;
use aeebot_core::bus::queue::MessageBus;
use aeebot_core::config::{load_config, Config};
use aeebot_core::session::SessionManager;
use aeebot_providers::http_provider::create_provider;
use exec_config::exec_tool_config;

// ─────────────────────────────────────────────
// CLI definition
// ─────────────────────────────────────────────

/// 🦣 Aeebot — Ultra-lightweight AI assistant in Rust
#[derive(Parser)]
#[command(name = "aeebot", version, about, long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Chat with the AI agent (single-shot or interactive REPL)
    Agent {
        /// Single message (non-interactive). Omit for REPL mode.
        #[arg(short, long)]
        message: Option<String>,

        /// Session identifier (format: "channel:id")
        #[arg(short, long, default_value = "cli:default")]
        session: String,

        /// Disable Markdown rendering in output
        #[arg(long, default_value_t = false)]
        no_markdown: bool,

        /// Enable debug logging
        #[arg(long, default_value_t = false)]
        logs: bool,
    },

    /// Initialize configuration and workspace
    Onboard,

    /// Show configuration and provider status
    Status,

    /// Check the setup and say how to fix problems
    Doctor {
        /// Also send one short request to the model (may cost money)
        #[arg(long, default_value_t = false)]
        ping: bool,

        /// Print the report as JSON
        #[arg(long, default_value_t = false)]
        json: bool,
    },

    /// Start the gateway (all channels + agent loop)
    Gateway {
        /// Enable debug logging
        #[arg(long, default_value_t = false)]
        logs: bool,
    },

    /// Open the browser web UI (chat, topics, live tool activity)
    Webui {
        /// Address to listen on (keep loopback unless you know why not)
        #[arg(long, default_value = "127.0.0.1")]
        host: String,

        /// Port to listen on
        #[arg(short, long, default_value_t = 8765)]
        port: u16,

        /// Print the link without opening a browser
        #[arg(long, default_value_t = false)]
        no_open: bool,

        /// Enable debug logging
        #[arg(long, default_value_t = false)]
        logs: bool,
    },

    /// Manage scheduled tasks
    Cron {
        #[command(subcommand)]
        action: cron_cmd::CronCommands,
    },

    /// Manage chat channels
    Channels {
        #[command(subcommand)]
        action: channels_cmd::ChannelsCommands,
    },
}

// ─────────────────────────────────────────────
// Entrypoint
// ─────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<()> {
    // Some channel features pull in a second TLS backend; with two compiled
    // in, rustls cannot pick one by itself and panics on first use.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let cli = Cli::parse();

    match cli.command {
        Commands::Agent {
            message,
            session,
            no_markdown,
            logs,
        } => {
            init_logging(logs);
            run_agent(message, session, !no_markdown, logs).await
        }
        Commands::Onboard => onboard::run(),
        Commands::Status => status::run(),
        Commands::Doctor { ping, json } => doctor::run(ping, json).await,
        Commands::Gateway { logs } => {
            init_logging(logs);
            gateway::run().await
        }
        Commands::Webui {
            host,
            port,
            no_open,
            logs,
        } => {
            init_logging(logs);
            run_webui(host, port, no_open).await
        }
        Commands::Cron { action } => {
            init_logging(false);
            cron_cmd::dispatch(action).await
        }
        Commands::Channels { action } => channels_cmd::dispatch(action),
    }
}

// ─────────────────────────────────────────────
// Agent command
// ─────────────────────────────────────────────

async fn run_agent(
    message: Option<String>,
    session_id: String,
    render_markdown: bool,
    show_logs: bool,
) -> Result<()> {
    let config = load_config(None);
    let mut agent_loop = build_agent_loop(&config)?;
    agent_loop.connect_mcp(&config.tools.mcp_servers).await;

    match message {
        Some(msg) => {
            // Single-shot mode
            info!(session = %session_id, "processing single message");
            let response = agent_loop
                .process_direct_in_session(&session_id, &msg)
                .await
                .context("agent processing failed")?;
            helpers::print_response(&response, render_markdown);
        }
        None => {
            // Interactive REPL mode
            repl::run(agent_loop, &session_id, render_markdown, show_logs).await?;
        }
    }

    Ok(())
}

// ─────────────────────────────────────────────
// Web UI command
// ─────────────────────────────────────────────

async fn run_webui(host: String, port: u16, no_open: bool) -> Result<()> {
    let config = load_config(None);
    let mut agent_loop = build_agent_loop(&config)?;
    agent_loop.connect_mcp(&config.tools.mcp_servers).await;

    let token = aeebot_web::generate_token()?;
    // The token rides in the URL fragment: browsers never send it to the server.
    let shown_host = if host == "0.0.0.0" || host == "::" {
        "127.0.0.1"
    } else {
        host.as_str()
    };
    let url = format!("http://{shown_host}:{port}/#token={token}");

    if host != "127.0.0.1" && host != "localhost" && host != "::1" {
        eprintln!(
            "warning: listening on {host} exposes the web UI beyond this machine (plain HTTP)."
        );
    }
    println!("🦣 Aeebot web UI");
    println!("   model: {}", agent_loop.model());
    println!("   open:  {url}");
    println!("   Keep this link private; it signs a browser in. Ctrl+C to stop.");

    if !no_open {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let _ = std::process::Command::new(opener)
            .arg(&url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    aeebot_web::serve(Arc::new(agent_loop), &host, port, token).await
}

/// Build an `AgentLoop` from the loaded configuration.
pub fn build_agent_loop(config: &Config) -> Result<AgentLoop> {
    let defaults = &config.agents.defaults;

    // Resolve workspace path (expand ~)
    let workspace = helpers::expand_tilde(&defaults.workspace);
    std::fs::create_dir_all(&workspace)
        .with_context(|| format!("failed to create workspace: {}", workspace.display()))?;

    // Resolve model
    let model = &defaults.model;

    // Create provider
    let providers_map = config.providers.to_map();
    let provider = create_provider(model, &providers_map).map_err(|e| anyhow::anyhow!(e))?;

    // Build agent loop
    let bus = Arc::new(MessageBus::new(100));
    let session_manager = SessionManager::new(None).context("failed to create session manager")?;

    let agent_loop = AgentLoop::new(
        bus,
        Arc::new(provider),
        workspace,
        Some(model.to_string()),
        Some(defaults.max_tool_iterations as usize),
        None, // uses defaults for temperature/max_tokens
        Some(exec_tool_config(&config.tools.exec)),
        config.tools.restrict_to_workspace,
        Some(session_manager),
        None, // default agent name "Aeebot"
    );

    Ok(agent_loop)
}

/// Initialize tracing/logging.
fn init_logging(verbose: bool) {
    use tracing_subscriber::EnvFilter;

    let filter = if verbose {
        EnvFilter::new("aeebot=debug,info")
    } else {
        EnvFilter::new("warn")
    };

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .compact()
        .init();
}
