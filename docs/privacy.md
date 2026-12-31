# Privacy: what leaves your computer

## Sent over the network

| To | What | When |
| --- | --- | --- |
| The model provider you configured | system prompt (identity, workspace files, memory, recent daily notes, skill list), conversation history, your message, attached images, tool results (file contents, command output, pages) | every message |
| DuckDuckGo | the search text | the agent uses `web_search` |
| Any public web address | the request for the page | the agent uses `web_fetch` |
| Groq | your voice message | transcription is enabled |
| Telegram, Discord, Slack, WhatsApp, e-mail | your messages and the replies | the channel is enabled |
| MCP servers you configured | the arguments of the tools called | the agent uses them |

With a local model (Ollama, for example) the first row stays on your computer, unless the address
points to another one. Shell commands run by the agent can reach the network by themselves.

`aeebot doctor --ping` sends one short message to the model.

## Kept on your computer

| Where | What |
| --- | --- |
| `~/.aeebot/config.json` | settings, API keys and channel tokens, in plain text |
| `~/.aeebot/sessions/` | conversations |
| `~/.aeebot/history/` | what you typed in the terminal chat |
| `~/.aeebot/media/` | files received from channels |
| `~/.aeebot/cron/jobs.json` | scheduled tasks |
| `~/.aeebot/whatsapp-auth/` | WhatsApp session credentials |
| the workspace (`~/.aeebot/workspace` by default) | memory, daily notes, skills and files the agent wrote |

Nothing is encrypted and nothing is deleted automatically. Logs go to the terminal and can include
commands and parts of messages; review them before sharing.
