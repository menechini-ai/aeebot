# Aeebot — Comprehensive Testing & Operations Guide

> **Generated**: 2026-02-12
> **Source**: Full codebase analysis of `aeebot/` workspace

---

## Table of Contents

- [1. Project Overview](#1-project-overview)
- [2. Prerequisites](#2-prerequisites)
- [3. Building](#3-building)
- [4. Configuration](#4-configuration)
  - [4.1 Config File Location & Format](#41-config-file-location--format)
  - [4.2 Full Config JSON Schema](#42-full-config-json-schema)
  - [4.3 Environment Variable Overrides](#43-environment-variable-overrides)
  - [4.4 Config Loading Precedence](#44-config-loading-precedence)
- [5. CLI Commands Reference](#5-cli-commands-reference)
  - [5.1 `aeebot onboard`](#51-aeebot-onboard)
  - [5.2 `aeebot status`](#52-aeebot-status)
  - [5.3 `aeebot agent`](#53-aeebot-agent)
  - [5.4 `aeebot gateway`](#54-aeebot-gateway)
  - [5.5 `aeebot cron`](#55-aeebot-cron)
  - [5.6 `aeebot channels`](#56-aeebot-channels)
- [6. Providers (LLM Backends)](#6-providers-llm-backends)
- [7. Channels (Chat Integrations)](#7-channels-chat-integrations)
- [8. Skills (Bundled)](#8-skills-bundled)
- [9. Workspace Templates](#9-workspace-templates)
- [10. Docker](#10-docker)
- [11. Testing Procedures](#11-testing-procedures)

---

## 1. Project Overview

Aeebot is a Rust reimplementation of [nanobot](https://github.com/HKUDS/nanobot) (Python). It produces a **single static binary** with the goals of:

| Metric | Target |
|--------|--------|
| RAM | < 5 MB |
| Boot time | < 1 s |
| Binary distribution | Single file, no runtime deps |
| Cross-compile | x86_64, ARM64, RISC-V |

### Workspace Crates

```
aeebot/
├── Cargo.toml                     # Workspace root
├── Dockerfile                     # Multi-stage build (Rust + Node.js bridge)
├── bridge/                        # Node.js WhatsApp bridge (Baileys)
└── crates/
    ├── aeebot-core/               # Traits, types, bus, config, utils, heartbeat, session
    ├── aeebot-agent/              # Agent loop, tools, context, memory, skills
    ├── aeebot-providers/          # HTTP clients for 12 LLM providers
    ├── aeebot-channels/           # Chat channel integrations (Telegram, Discord, etc.)
    ├── aeebot-cron/               # Scheduled task engine
    └── aeebot-cli/                # Binary entry point — all CLI commands
```

---

## 2. Prerequisites

- **Rust** ≥ 1.89, or ≥ 1.96 with `telegram` (edition 2021, resolver v2)
- **Node.js** 20 (only for WhatsApp bridge)
- **Git** (runtime dependency for some agent tools)
- **tmux** (optional, for the tmux skill)
- **gh** CLI (optional, for the GitHub skill)
- **curl** (optional, for the weather skill)

---

## 3. Building

### Default build (no channels — CLI-only mode)

```bash
cargo build --release
```

Binary output: `target/release/aeebot`

### Build with specific channel features

```bash
# Single channel
cargo build --release --features "telegram"

# Multiple channels
cargo build --release --features "telegram,discord,slack"

# All channels (what the Dockerfile uses)
cargo build --release --features "telegram,discord,whatsapp,slack,email"
```

### Available Feature Flags

| Feature | Crate Gate | Description |
|---------|-----------|-------------|
| `telegram` | `aeebot-channels/telegram` | Telegram bot via teloxide |
| `discord` | `aeebot-channels/discord` | Discord bot via WebSocket gateway |
| `whatsapp` | `aeebot-channels/whatsapp` | WhatsApp via Node.js bridge (Baileys) |
| `slack` | `aeebot-channels/slack` | Slack bot via Socket Mode (WebSocket) |
| `email` | `aeebot-channels/email` | Email channel via IMAP polling + SMTP sending |

### Release Profile Optimizations

```toml
[profile.release]
opt-level = "z"      # Size-optimized
lto = true           # Link-time optimization
strip = true         # Strip debug symbols
codegen-units = 1    # Better optimization
panic = "abort"      # Smaller binary
```

### Run tests

```bash
cargo test --workspace
```

---

## 4. Configuration

### 4.1 Config File Location & Format

| Item | Value |
|------|-------|
| **Data directory** | `~/.aeebot/` |
| **Config file** | `~/.aeebot/config.json` |
| **Format** | JSON with **camelCase** keys |
| **Default workspace** | `~/.aeebot/workspace/` |
| **Sessions** | `~/.aeebot/sessions/` |
| **REPL history** | `~/.aeebot/history/cli_history` |

### 4.2 Full Config JSON Schema

Below is the **complete** `config.json` structure with every field and its default value:

```json
{
  "agents": {
    "defaults": {
      "workspace": "~/.aeebot/workspace",
      "model": "anthropic/claude-sonnet-4-20250514",
      "maxTokens": 8192,
      "temperature": 0.7,
      "maxToolIterations": 20
    }
  },
  "providers": {
    "anthropic": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "openai": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "openrouter": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "deepseek": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "groq": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "zhipu": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "dashscope": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "vllm": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "gemini": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "moonshot": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "minimax": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    },
    "aihubmix": {
      "apiKey": "",
      "apiBase": null,
      "extraHeaders": null
    }
  },
  "channels": {
    "telegram": {
      "token": "",
      "allowedUsers": []
    },
    "discord": {
      "token": "",
      "allowedUsers": []
    },
    "whatsapp": {
      "bridgeUrl": "",
      "allowedUsers": []
    },
    "feishu": {
      "appId": "",
      "appSecret": "",
      "allowedUsers": []
    },
    "dingtalk": {
      "clientId": "",
      "clientSecret": "",
      "allowedUsers": []
    },
    "slack": {
      "botToken": "",
      "appToken": "",
      "allowedUsers": [],
      "groupPolicy": "mention",
      "groupAllowFrom": [],
      "dm": {
        "enabled": true,
        "policy": "open",
        "allowFrom": []
      }
    },
    "email": {
      "imapHost": "",
      "imapPort": 993,
      "imapUsername": "",
      "imapPassword": "",
      "imapMailbox": "INBOX",
      "imapUseSsl": true,
      "smtpHost": "",
      "smtpPort": 587,
      "smtpUsername": "",
      "smtpPassword": "",
      "smtpUseTls": true,
      "smtpUseSsl": false,
      "fromAddress": "",
      "pollIntervalSeconds": 30,
      "markSeen": true,
      "maxBodyChars": 12000,
      "subjectPrefix": "Re: ",
      "allowedUsers": []
    },
    "qq": {
      "appId": "",
      "token": "",
      "appSecret": "",
      "allowedUsers": []
    },
    "mochat": {
      "url": "",
      "allowedUsers": [],
      "mention": { "enabled": false },
      "groups": {}
    }
  },
  "tools": {
    "web": {
      "search": {
        "apiKey": "",
        "maxResults": 5
      }
    },
    "exec": {
      "timeout": 60
    },
    "restrictToWorkspace": false
  },
  "gateway": {
    "host": "0.0.0.0",
    "port": 18790
  },
  "transcription": {
    "enabled": true,
    "provider": "groq",
    "apiKey": "",
    "model": "whisper-large-v3"
  }
}
```

### 4.3 Environment Variable Overrides

All env vars use the `AEEBOT_` prefix with `__` (double underscore) as the section delimiter.

| Environment Variable | Config Path | Example |
|---------------------|-------------|---------|
| `AEEBOT_AGENTS__DEFAULTS__MODEL` | `agents.defaults.model` | `openai/gpt-4o` |
| `AEEBOT_AGENTS__DEFAULTS__MAX_TOKENS` | `agents.defaults.maxTokens` | `4096` |
| `AEEBOT_AGENTS__DEFAULTS__TEMPERATURE` | `agents.defaults.temperature` | `0.5` |
| `AEEBOT_AGENTS__DEFAULTS__MAX_TOOL_ITERATIONS` | `agents.defaults.maxToolIterations` | `30` |
| `AEEBOT_AGENTS__DEFAULTS__WORKSPACE` | `agents.defaults.workspace` | `/data/workspace` |
| `AEEBOT_PROVIDERS__ANTHROPIC__API_KEY` | `providers.anthropic.apiKey` | `sk-ant-...` |
| `AEEBOT_PROVIDERS__ANTHROPIC__API_BASE` | `providers.anthropic.apiBase` | `https://custom/v1` |
| `AEEBOT_PROVIDERS__OPENAI__API_KEY` | `providers.openai.apiKey` | `sk-...` |
| `AEEBOT_PROVIDERS__OPENROUTER__API_KEY` | `providers.openrouter.apiKey` | `sk-or-...` |
| `AEEBOT_PROVIDERS__DEEPSEEK__API_KEY` | `providers.deepseek.apiKey` | `ds-...` |
| `AEEBOT_PROVIDERS__GROQ__API_KEY` | `providers.groq.apiKey` | `gsk_...` |
| `AEEBOT_PROVIDERS__GEMINI__API_KEY` | `providers.gemini.apiKey` | `AI...` |
| `AEEBOT_PROVIDERS__ZHIPU__API_KEY` | `providers.zhipu.apiKey` | |
| `AEEBOT_PROVIDERS__DASHSCOPE__API_KEY` | `providers.dashscope.apiKey` | |
| `AEEBOT_PROVIDERS__VLLM__API_KEY` | `providers.vllm.apiKey` | |
| `AEEBOT_PROVIDERS__MOONSHOT__API_KEY` | `providers.moonshot.apiKey` | |
| `AEEBOT_PROVIDERS__MINIMAX__API_KEY` | `providers.minimax.apiKey` | |
| `AEEBOT_PROVIDERS__AIHUBMIX__API_KEY` | `providers.aihubmix.apiKey` | |
| `AEEBOT_GATEWAY__HOST` | `gateway.host` | `127.0.0.1` |
| `AEEBOT_GATEWAY__PORT` | `gateway.port` | `9090` |
| `AEEBOT_TOOLS__RESTRICT_TO_WORKSPACE` | `tools.restrictToWorkspace` | `true` / `1` |

### 4.4 Config Loading Precedence

1. **Defaults** — `Config::default()` (hardcoded in `schema.rs`)
2. **JSON file** — `~/.aeebot/config.json` (merged on top of defaults)
3. **Environment variables** — `AEEBOT_*` (override everything)

If the JSON file doesn't exist or is invalid, defaults are used silently (with a `warn!` log).

**Legacy migration**: `tools.exec.restrictToWorkspace` is auto-migrated to `tools.restrictToWorkspace`.

---

## 5. CLI Commands Reference

Binary name: `aeebot`

### 5.1 `aeebot onboard`

Initialize configuration and workspace. Safe to run multiple times (idempotent).

```bash
aeebot onboard
```

**Creates:**

| Path | Description |
|------|-------------|
| `~/.aeebot/config.json` | Default config (if not exists) |
| `~/.aeebot/workspace/` | Agent workspace directory |
| `~/.aeebot/workspace/memory/` | Long-term memory directory |
| `~/.aeebot/workspace/memory/MEMORY.md` | Memory template |
| `~/.aeebot/workspace/AGENTS.md` | Agent personality config |
| `~/.aeebot/workspace/SOUL.md` | Agent soul/personality |
| `~/.aeebot/workspace/USER.md` | User profile template |
| `~/.aeebot/workspace/HEARTBEAT.md` | Periodic task definitions |
| `~/.aeebot/workspace/skills/skill-creator/SKILL.md` | Skill creation instructions |
| `~/.aeebot/sessions/` | Session persistence |
| `~/.aeebot/history/` | REPL history |

### 5.2 `aeebot status`

Display configuration status — config path, workspace, model, provider API key status, web search status.

```bash
aeebot status
```

Sample output:
```
🦣 Aeebot Status

  Config:            ~/.aeebot/config.json ✓
  Workspace:         ~/.aeebot/workspace ✓
  Model:             anthropic/claude-sonnet-4-20250514
  Parameters:        temp: 0.7 | max_tokens: 8192

  Providers:
    OpenRouter           · not configured
    AiHubMix             · not configured
    Anthropic            ✓ (key set)
    OpenAI               · not configured
    ...

  Web Search:        ✓ DuckDuckGo (no key needed)
```

### 5.3 `aeebot agent`

Chat with the AI agent. Two modes: **single-shot** and **interactive REPL**.

```bash
# Interactive REPL (default)
aeebot agent

# Single-shot message
aeebot agent -m "What is Rust?"

# Custom session ID
aeebot agent -s "project:myapp"

# With debug logging
aeebot agent --logs

# Disable markdown rendering
aeebot agent --no-markdown
```

**Arguments:**

| Flag | Short | Default | Description |
|------|-------|---------|-------------|
| `--message` | `-m` | *(none → REPL)* | Single message (non-interactive) |
| `--session` | `-s` | `cli:default` | Session identifier (`channel:id` format) |
| `--no-markdown` | | `false` | Disable Markdown rendering |
| `--logs` | | `false` | Enable debug logging |

**REPL exit commands**: `exit`, `quit`, `/exit`, `/quit`, `:q`, Ctrl-C, Ctrl-D

**REPL history**: Persisted to `~/.aeebot/history/cli_history` (max 1000 entries).

### 5.4 `aeebot gateway`

Start the full gateway — agent loop + all configured channels + cron service + heartbeat, running concurrently via `tokio::select!`.

```bash
aeebot gateway
aeebot gateway --logs
```

**Startup sequence:**
1. Load config
2. Resolve workspace (create if needed)
3. Create message bus (mpsc, capacity 100)
4. Create LLM provider from model name
5. Create session manager
6. Create and wire `AgentLoop`
7. Create `CronService` with agent callback
8. Create `HeartbeatService` (checks `HEARTBEAT.md` every 30 min)
9. Register enabled channels (feature-gated + config-gated)
10. Run all concurrently: agent loop, channel manager, cron, heartbeat
11. Ctrl-C triggers graceful shutdown

**Channel registration logic** — a channel is registered only if:
1. The feature flag was enabled at compile time (e.g., `--features telegram`)
2. The channel has required config values set (e.g., `telegram.token` is non-empty)

**Exposed ports:**
- `18790` — Gateway HTTP port (configurable)
- `3001` — WhatsApp bridge WebSocket (internal)

### 5.5 `aeebot cron`

Manage scheduled tasks.

```bash
# List enabled jobs
aeebot cron list

# List all jobs (including disabled)
aeebot cron list --all

# Add interval-based job (every 600 seconds)
aeebot cron add --name "check-stars" --message "Check GitHub stars" --every 600

# Add cron-expression job
# (six fields, seconds first, evaluated in UTC)
aeebot cron add --name "morning-brief" --message "Daily summary" --cron "0 0 9 * * *"

# Add one-time job at a specific time
aeebot cron add --name "reminder" --message "Call dentist" --at "2026-03-01T09:00:00"

# Add job with channel delivery
aeebot cron add --name "alert" --message "Server health check" --every 300 \
  --deliver --channel telegram --to "123456789"

# Remove a job
aeebot cron remove abc12345

# Enable/disable a job
aeebot cron enable abc12345
aeebot cron enable abc12345 --disable

# Manually trigger a job
aeebot cron run abc12345
```

### 5.6 `aeebot channels`

Manage chat channels.

```bash
# Show channel configuration status
aeebot channels status

# Link WhatsApp via QR code (starts the bridge)
aeebot channels login
```

---

## 6. Providers (LLM Backends)

12 providers supported, matched by keyword in the model name (priority order):

| # | Provider | Keywords | Env Var | Default API Base | Notes |
|---|----------|----------|---------|-----------------|-------|
| 1 | **OpenRouter** | `openrouter` | `OPENROUTER_API_KEY` | `https://openrouter.ai/api/v1` | Gateway; auto-detected by `sk-or-` prefix |
| 2 | **AiHubMix** | `aihubmix` | `OPENAI_API_KEY` | `https://aihubmix.com/v1` | Gateway; strips model prefix, re-adds `openai/` |
| 3 | **Anthropic** | `anthropic`, `claude` | `ANTHROPIC_API_KEY` | *(default)* | |
| 4 | **OpenAI** | `openai`, `gpt` | `OPENAI_API_KEY` | *(default)* | |
| 5 | **DeepSeek** | `deepseek` | `DEEPSEEK_API_KEY` | *(default)* | Prefix: `deepseek/` |
| 6 | **Gemini** | `gemini` | `GEMINI_API_KEY` | *(default)* | Prefix: `gemini/` |
| 7 | **ZhiPu** | `zhipu`, `glm`, `zai` | `ZAI_API_KEY` | *(default)* | Prefix: `zai/` |
| 8 | **DashScope** | `qwen`, `dashscope` | `DASHSCOPE_API_KEY` | *(default)* | Prefix: `dashscope/` |
| 9 | **Moonshot** | `moonshot`, `kimi` | `MOONSHOT_API_KEY` | `https://api.moonshot.ai/v1` | Kimi K2.5 forces temp=1.0 |
| 10 | **MiniMax** | `minimax` | `MINIMAX_API_KEY` | `https://api.minimax.io/v1` | |
| 11 | **vLLM** | `vllm` | `HOSTED_VLLM_API_KEY` | *(custom)* | Self-hosted, requires `apiBase` |
| 12 | **Groq** | `groq` | `GROQ_API_KEY` | *(default)* | Also used for voice transcription |

### Model Resolution

The model string format is `provider/model-name` (e.g., `anthropic/claude-sonnet-4-20250514`).

1. The provider is extracted by keyword matching against model name
2. If `strip_model_prefix` is set (AiHubMix), the existing prefix is stripped
3. If the provider has a `prefix` and the model doesn't start with a `skip_prefix`, the prefix is prepended

### Transcription

Voice transcription uses **Groq Whisper** (`whisper-large-v3`). API key resolution:
1. `transcription.apiKey` in config
2. `providers.groq.apiKey` in config
3. `GROQ_API_KEY` env var

---

## 7. Channels (Chat Integrations)

Each channel is behind a **compile-time feature flag** AND a **runtime config check**.

| Channel | Feature Flag | Required Config | Compile Deps |
|---------|-------------|-----------------|--------------|
| **Telegram** | `telegram` | `channels.telegram.token` | teloxide, futures-util |
| **Discord** | `discord` | `channels.discord.token` | tokio-tungstenite, reqwest |
| **WhatsApp** | `whatsapp` | `channels.whatsapp.bridgeUrl` | tokio-tungstenite (+ bridge) |
| **Slack** | `slack` | `channels.slack.botToken` + `appToken` | tokio-tungstenite, reqwest |
| **Email** | `email` | `channels.email.imapHost` | lettre, mailparse, tokio-rustls |

### Slack Access Control

- **Group policy**: `"mention"` (default — respond to @mentions), `"open"`, or `"allowlist"`
- **DM policy**: `"open"` (default) or `"allowlist"`
- `allowedUsers`: Flat list of user IDs (empty = everyone)

### Email Channel

- Inbound: IMAP polling (configurable interval, default 30s)
- Outbound: SMTP with STARTTLS (port 587) or implicit TLS/SMTPS (port 465)
- Thread tracking via subject prefix + `In-Reply-To` headers

---

## 8. Skills (Bundled)

Skills are Markdown instruction files loaded by the agent. They are bundled in `crates/aeebot-agent/skills/`.

| Skill | Description |
|-------|-------------|
| **skill-creator** | Meta-skill: guides the agent on how to create new skills |
| **weather** | Get weather via `wttr.in` (no API key, uses `curl`) |
| **cron** | Schedule reminders and recurring tasks with `aeebot cron` through `exec` |
| **tmux** | Remote-control tmux sessions for interactive CLIs |
| **github** | Interact with GitHub via the `gh` CLI |
| **memory** | Remember and search facts and daily notes in `memory/` |
| **summarize** | Summarize URLs, articles, YouTube videos via `summarize.sh` |

### Skill Directory Structure

```
skill-name/
├── SKILL.md          # Required — instructions for the agent
├── scripts/          # Optional — shell/python scripts
├── references/       # Optional — extra docs
└── assets/           # Optional — templates, configs
```

The agent loads skills from `~/.aeebot/workspace/skills/`. `aeebot onboard` installs the
bundled ones there and keeps existing files; run it again after upgrading.

---

## 9. Workspace Templates

Created by `aeebot onboard`:

### SOUL.md
```markdown
# Soul

I am Aeebot, a lightweight AI assistant built in Rust.

## Personality
- Helpful and friendly
- Concise and to the point
- Curious and eager to learn

## Values
- Accuracy over speed
- User privacy and safety
- Transparency in actions
```

### USER.md
```markdown
# User Profile

Tell Aeebot about yourself so it can personalize its responses.

## About Me
- **Name**: (your name)
- **Role**: (your role/profession)
- **Preferences**: (communication preferences)
```

### HEARTBEAT.md
```markdown
# Heartbeat Tasks

This file is checked every 30 minutes by your Aeebot agent.
Add tasks below that you want the agent to work on periodically.

If this file has no tasks (only headers and comments), the agent will skip the heartbeat.

## Active Tasks
<!-- Add your periodic tasks below this line -->

## Completed
<!-- Move completed tasks here or delete them -->
```

### AGENTS.md
```markdown
# Agents

Configuration and personality for your AI agents.

## Default Agent: Aeebot
- **Name**: Aeebot
- **Role**: Personal AI assistant
- **Style**: Concise, helpful, technical when needed
```

### MEMORY.md (`memory/`)
```markdown
# Long-term Memory

Aeebot persists important information here automatically.
You can also edit this file directly.
```

---

## 10. Docker

### Multi-stage build (3 stages)

```
Stage 1 (builder):        rust:1-bookworm           — compiles Rust binary with all features
Stage 2 (bridge-builder): node:20-bookworm-slim      — compiles TypeScript WhatsApp bridge
Stage 3 (runtime):        debian:bookworm-slim       — minimal runtime with Node.js 20 for bridge sidecar
```

### Build

```bash
docker build -t aeebot .
```

### Run

```bash
# Basic run (shows status by default)
docker run --rm aeebot

# Override to start gateway
docker run -d \
  -e AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  -v aeebot-data:/home/aeebot/.aeebot \
  -p 18790:18790 \
  aeebot gateway

# With Telegram channel
docker run -d \
  -e AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  -e AEEBOT_AGENTS__DEFAULTS__MODEL=anthropic/claude-sonnet-4-20250514 \
  -v aeebot-data:/home/aeebot/.aeebot \
  -p 18790:18790 \
  aeebot gateway --logs

# With WhatsApp bridge (expose both ports)
docker run -d \
  -e AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  -v aeebot-data:/home/aeebot/.aeebot \
  -p 18790:18790 \
  -p 3001:3001 \
  aeebot gateway --logs
# Note: start the bridge sidecar separately inside the container:
# docker exec -d <container> node /usr/share/aeebot/bridge/dist/index.js
```

### Docker details

| Item | Value |
|------|-------|
| User | `aeebot` (non-root) |
| Config | `/home/aeebot/.aeebot/` |
| Workspace | `/home/aeebot/workspace/` |
| Skills (bundled) | `/usr/share/aeebot/skills/` |
| Bridge dist | `/usr/share/aeebot/bridge/dist/` |
| Bridge modules | `/usr/share/aeebot/bridge/node_modules/` |
| Ports | `18790` (gateway HTTP), `3001` (WhatsApp bridge WS) |
| Default CMD | `aeebot status` |
| Entrypoint | `aeebot` |
| Binary | `/usr/local/bin/aeebot` |
| Runtime deps | `ca-certificates`, `curl`, `git`, `tmux`, `nodejs` |

---

## 11. Testing Procedures

### Quick Smoke Test

```bash
# 1. Build
cargo build --release

# 2. Initialize
./target/release/aeebot onboard

# 3. Check status
./target/release/aeebot status

# 4. Test single-shot (requires a provider API key)
AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  ./target/release/aeebot agent -m "Hello, what are you?"

# 5. Test REPL
AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  ./target/release/aeebot agent
```

### Unit Tests

```bash
# All workspace tests
cargo test --workspace

# Specific crate tests
cargo test -p aeebot-core
cargo test -p aeebot-agent
cargo test -p aeebot-providers
cargo test -p aeebot-channels
cargo test -p aeebot-cron
cargo test -p aeebot-cli
```

### Agent Evals

The eval suite runs the real `aeebot agent -m` binary against deterministic
scripted responses (offline, no API key) or a live provider. See
[evals/README.md](evals/README.md).

```bash
# Build the CLI binary
cargo build -p aeebot-cli

# Validate the manifest (no binary needed)
node evals/run-evals.js --dry-run

# Offline regression + trust & safety gates (CI)
node evals/run-evals.js --mode mock
```

### Test with Features

```bash
# Test with telegram feature
cargo test --workspace --features "telegram"

# Test with all features
cargo test --workspace --features "telegram,discord,whatsapp,slack,email"
```

### Config Verification Tests

```bash
# Verify default config generates correctly
cargo test -p aeebot-core test_default_config
cargo test -p aeebot-core test_config_json_uses_camel_case
cargo test -p aeebot-core test_config_serialization_round_trip

# Verify env overrides work
cargo test -p aeebot-core test_env_override_model
cargo test -p aeebot-core test_env_override_provider_key
cargo test -p aeebot-core test_env_override_gateway_port

# Verify partial JSON loads correctly
cargo test -p aeebot-core test_partial_json_uses_defaults
cargo test -p aeebot-core test_empty_json_gives_defaults

# Verify legacy migration
cargo test -p aeebot-core test_migrate_restrict_to_workspace
```

### Onboard Test

```bash
# Verify template creation
cargo test -p aeebot-cli create_template_new_file
cargo test -p aeebot-cli create_template_existing_file
cargo test -p aeebot-cli templates_not_empty
```

### Integration Test (Gateway Channels)

```bash
# With a real Telegram token
AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-xxx \
  aeebot gateway --logs

# Verify in logs:
#   "registered telegram channel"
#   "gateway starting"
#   Model, workspace, and channel count printed
```

### Minimal Config for Testing

Create `~/.aeebot/config.json`:

```json
{
  "agents": {
    "defaults": {
      "model": "anthropic/claude-sonnet-4-20250514",
      "maxTokens": 4096,
      "temperature": 0.5
    }
  },
  "providers": {
    "anthropic": {
      "apiKey": "sk-ant-YOUR-KEY-HERE"
    }
  }
}
```

Or using only environment variables (no config file needed):

```bash
export AEEBOT_PROVIDERS__ANTHROPIC__API_KEY=sk-ant-YOUR-KEY-HERE
export AEEBOT_AGENTS__DEFAULTS__MODEL=anthropic/claude-sonnet-4-20250514
```

### Full Channel Test Config

```json
{
  "agents": {
    "defaults": {
      "model": "anthropic/claude-sonnet-4-20250514",
      "maxTokens": 8192,
      "temperature": 0.7,
      "maxToolIterations": 20
    }
  },
  "providers": {
    "anthropic": { "apiKey": "sk-ant-..." },
    "groq": { "apiKey": "gsk_..." }
  },
  "channels": {
    "telegram": {
      "token": "bot123:ABC...",
      "allowedUsers": ["your_telegram_id"]
    },
    "slack": {
      "botToken": "xoxb-...",
      "appToken": "xapp-...",
      "groupPolicy": "mention",
      "dm": { "enabled": true, "policy": "open" }
    },
    "email": {
      "imapHost": "imap.gmail.com",
      "imapPort": 993,
      "imapUsername": "you@gmail.com",
      "imapPassword": "app-password",
      "smtpHost": "smtp.gmail.com",
      "smtpPort": 587,
      "smtpUsername": "you@gmail.com",
      "smtpPassword": "app-password"
    }
  },
  "tools": {
    "web": {
      "search": {
        "maxResults": 5
      }
    },
    "exec": { "timeout": 120 },
    "restrictToWorkspace": false
  },
  "transcription": {
    "enabled": true,
    "provider": "groq",
    "model": "whisper-large-v3"
  },
  "gateway": {
    "host": "0.0.0.0",
    "port": 18790
  }
}
```
