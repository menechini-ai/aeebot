# Chat channels

Each channel needs its cargo feature and runs with `aeebot gateway`. Config goes in
`~/.aeebot/config.json`. Set `allowedUsers`: an empty list lets everyone talk to the agent.

## Telegram

**1. Create a bot** — Open Telegram → `@BotFather` → `/newbot` → copy the token

**2. Configure**

```json
{
  "channels": {
    "telegram": {
      "token": "YOUR_BOT_TOKEN",
      "allowedUsers": ["YOUR_USER_ID"]
    }
  }
}
```

**3. Build & Run**

```bash
cargo install --path crates/aeebot-cli --features telegram
aeebot gateway
```

## Discord

**1. Create a bot**
- [Discord Developer Portal](https://discord.com/developers/applications) → Create Application → Bot → Add Bot
- Enable **MESSAGE CONTENT INTENT**
- Copy the bot token

**2. Invite the bot**
- OAuth2 → URL Generator → Scopes: `bot` → Permissions: `Send Messages`, `Read Message History`
- Open the generated URL and add to your server

**3. Configure**

```json
{
  "channels": {
    "discord": {
      "token": "YOUR_BOT_TOKEN",
      "allowedUsers": ["YOUR_USER_ID"]
    }
  }
}
```

**4. Build & Run**

```bash
cargo install --path crates/aeebot-cli --features discord
aeebot gateway
```

## WhatsApp

Requires **Node.js ≥20** for the Baileys bridge.

**1. Build the bridge**

```bash
cd bridge && npm install && npm run build && cd ..
```

**2. Link device**

```bash
aeebot channels login
# Scan QR with WhatsApp → Settings → Linked Devices
```

**3. Configure**

```json
{
  "channels": {
    "whatsapp": {
      "bridgeUrl": "ws://localhost:3001",
      "allowedUsers": ["+1234567890"]
    }
  }
}
```

**4. Run** (two terminals)

```bash
# Terminal 1: Start the bridge
cd bridge && npm start

# Terminal 2: Start the bot
cargo install --path crates/aeebot-cli --features whatsapp
aeebot gateway
```

## Slack

Uses **Socket Mode** — no public URL required.

**1. Create a Slack app**
- [Slack API](https://api.slack.com/apps) → Create New App → "From scratch"
- **Socket Mode**: Toggle ON → Generate App-Level Token (`xapp-...`)
- **OAuth & Permissions**: Add scopes: `chat:write`, `reactions:write`, `app_mentions:read`
- **Event Subscriptions**: Toggle ON → Subscribe: `message.im`, `message.channels`, `app_mention`
- **App Home**: Enable Messages Tab → Allow messages
- **Install to Workspace** → Copy Bot Token (`xoxb-...`)

**2. Configure**

```json
{
  "channels": {
    "slack": {
      "botToken": "xoxb-...",
      "appToken": "xapp-...",
      "groupPolicy": "mention"
    }
  }
}
```

**3. Build & Run**

```bash
cargo install --path crates/aeebot-cli --features slack
aeebot gateway
```

> [!TIP]
> `groupPolicy`: `"mention"` (respond to @mentions), `"open"` (all messages), or `"allowlist"`.

## Email

Polls **IMAP** for incoming mail, replies via **SMTP**.

**1. Get credentials** (Gmail example: enable 2FA → create [App Password](https://myaccount.google.com/apppasswords))

**2. Configure**

```json
{
  "channels": {
    "email": {
      "imapHost": "imap.gmail.com",
      "imapPort": 993,
      "imapUsername": "my-aeebot@gmail.com",
      "imapPassword": "your-app-password",
      "smtpHost": "smtp.gmail.com",
      "smtpPort": 587,
      "smtpUsername": "my-aeebot@gmail.com",
      "smtpPassword": "your-app-password",
      "fromAddress": "my-aeebot@gmail.com",
      "allowedUsers": ["your-real-email@gmail.com"]
    }
  }
}
```

**3. Build & Run**

```bash
cargo install --path crates/aeebot-cli --features email
aeebot gateway
```
