# 🤖 AeeBot

A lightweight personal AI assistant in Rust: one binary with a CLI, a web UI and chat
channels. A reimplementation of [nanobot](https://github.com/HKUDS/nanobot) for educational
and research purposes.

## 🚀 Quick start

Requires Rust ≥ 1.89 (≥ 1.96 with the `telegram` feature).

```bash
git clone https://github.com/menechini-ai/aeebot.git
cd aeebot
cargo install --path crates/aeebot-cli
```

```bash
aeebot onboard
```

Put your API key in `~/.aeebot/config.json` ([OpenRouter](https://openrouter.ai/keys) is the
easiest way to start):

```json
{
  "providers": { "openrouter": { "apiKey": "sk-or-v1-xxx" } },
  "agents": { "defaults": { "model": "anthropic/claude-sonnet-4-20250514" } }
}
```

```bash
aeebot agent -m "What is 2+2?"
```

## 🌐 Start the web UI

```bash
aeebot webui
```

It opens `http://127.0.0.1:8765` with a one-time sign-in link: chat, topics and live tool
activity, with no Node or build step. Use `--no-open` to only print the link and `--port` to
change the port. It listens on loopback only by default.

## 📖 Commands

| Command | Description |
|---------|-------------|
| `aeebot agent` | Interactive chat (`-m "..."` for one message) |
| `aeebot agent --session <channel:id>` | Separate conversation history (default `cli:default`) |
| `aeebot webui` | Web UI |
| `aeebot gateway` | Channels, scheduled jobs and heartbeat |
| `aeebot status` | Config and provider status |
| `aeebot channels status` / `login` | Channel status / link WhatsApp |
| `aeebot cron list` / `add` / `remove` / `enable` / `run` | Scheduled jobs |

```bash
# Six fields, seconds first, evaluated in UTC
aeebot cron add --name morning --message "Daily summary" --cron "0 0 9 * * *"
```

Jobs can also use `--every <seconds>` or `--at <local time>`, and run while
`aeebot gateway` is running.

## ⚙️ Configuration

File: `~/.aeebot/config.json`. Environment variables override it, with the `AEEBOT_` prefix
and `__` between sections (`AEEBOT_AGENTS__DEFAULTS__MODEL=...`).

Providers: `openrouter`, `anthropic`, `openai`, `deepseek`, `groq` (also voice
transcription), `gemini`, `minimax`, `aihubmix`, `dashscope`, `moonshot`, `zhipu` and
`vllm`. For a local or OpenAI-compatible server:

```json
{ "providers": { "vllm": { "apiKey": "dummy", "apiBase": "http://localhost:8000/v1" } } }
```

## 💬 Chat channels

Telegram, Discord, WhatsApp, Slack and Email, each behind a cargo feature:

```bash
cargo install --path crates/aeebot-cli --features "telegram,discord"
```

Setup for each one: [docs/channels.md](docs/channels.md).

## 🎯 Skills

A skill is a `SKILL.md` that teaches the agent a procedure with the existing tools.
`aeebot onboard` installs `cron`, `github`, `memory`, `skill-creator`, `summarize`, `tmux` and
`weather` in `~/.aeebot/workspace/skills/`, where you can add your own as
`<name>/SKILL.md`.

## 📄 PDFs

`read_file` returns the text of a PDF. It needs `pdftotext` (`brew install poppler` or
`apt install poppler-utils`; the Docker image has it). Scanned PDFs have no text and need OCR.

## 🧠 Memory

Plain files in the workspace: `memory/MEMORY.md` for durable facts (the first 8 KB go in the
prompt) and `memory/YYYY-MM-DD.md` for daily notes (the last three days go in the prompt).

## 🩺 Doctor

`aeebot doctor` checks the config, workspace, model, skills and PDF reader and says how to fix what
is wrong. Add `--ping` to send one short request to the model, `--json` for scripts.

## ✋ Confirmation

Commands that delete, push, kill processes, drop tables or change infrastructure are not run right
away: the agent shows the exact command, and it runs only if your next message is `confirm` (or
`confirma`). This works in the interactive chat, the web UI and the channels. With `agent -m`,
subagents and background results, such commands are not run at all. It covers `exec` only, not file
writes or MCP tools, and it is a filter, not a sandbox. Turn it off with `tools.exec.confirm: false`.

[Privacy](docs/privacy.md): what leaves your computer and what is kept.

## 🔒 Security

The agent can run commands and change files. By default it is **not** restricted to the
workspace.

| Option | Default | Description |
|--------|---------|-------------|
| `tools.restrictToWorkspace` | `false` | Restricts tools to the workspace directory |
| `tools.exec.envPassthrough` | `[]` | Extra env var names `exec` receives |
| `tools.exec.timeout` | `60` | Seconds, 1 to 3600 |
| `channels.*.allowedUsers` | `[]` (everyone) | User IDs allowed to talk to the agent |

These are not a sandbox. Read [SECURITY.md](SECURITY.md) before exposing the agent.

## 🐳 Docker

```bash
docker build -t aeebot .
docker run -v ~/.aeebot:/home/aeebot/.aeebot --rm aeebot onboard
docker run -d -v ~/.aeebot:/home/aeebot/.aeebot -p 18790:18790 aeebot gateway
```

## 🧪 Development

```bash
cargo test --workspace
cargo build -p aeebot-cli && node evals/run-evals.js --mode mock
```

[CONTRIBUTING.md](CONTRIBUTING.md) · [TESTING-GUIDE.md](TESTING-GUIDE.md) ·
[evals/README.md](evals/README.md)

## 📜 License

[MIT](LICENSE)
