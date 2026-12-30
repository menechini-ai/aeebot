---
name: cron
description: Schedule reminders and recurring tasks.
---

# Cron

There is no `cron` tool. Schedule jobs with the `aeebot cron` command through the `exec` tool.

Each job stores a prompt. When it is due, the running gateway (`aeebot gateway`) sends that
prompt to the agent. Jobs do not run while the gateway is stopped. A new job can take up to
30 seconds to be picked up.

## Commands

Every 20 minutes:
```
exec(command="aeebot cron add --name break --message 'Remind the user to take a break' --every 1200")
```

Every day at 08:00 UTC:
```
exec(command="aeebot cron add --name stars --message 'Report the repo star count' --cron '0 0 8 * * *'")
```

Once, at a local time:
```
exec(command="aeebot cron add --name call --message 'Remind the user about the call' --at 2027-03-01T09:00:00")
```

List and remove:
```
exec(command="aeebot cron list")
exec(command="aeebot cron remove <job-id>")
```

## Sending the result to the user

Add `--deliver --channel <channel> --to <chat-id>`, using the Channel and Chat ID from the
Current Session section of your context. Without these flags nothing is sent to the chat.

## Schedules

`--cron` takes six fields, **seconds first**, evaluated in **UTC**:
`sec min hour day-of-month month day-of-week`. Use weekday names (`MON-FRI`).
Convert the user's local time to UTC and tell them which time you used.

| User says | Flag |
|-----------|------|
| every hour | `--every 3600` |
| every day at 8am UTC | `--cron '0 0 8 * * *'` |
| weekdays at 5pm UTC | `--cron '0 0 17 * * MON-FRI'` |

`--at` is the exception: it takes the machine's local time.
