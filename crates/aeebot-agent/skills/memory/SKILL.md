---
name: memory
description: Remember, recall and search past notes. Use when the user asks you to remember something or about something said before.
---

# Memory

Memory is plain files in the `memory/` folder of the workspace.

| File | Holds | In your context |
|------|-------|-----------------|
| `memory/MEMORY.md` | Durable facts: preferences, project context, people, standing decisions | Always, up to 8 KB |
| `memory/YYYY-MM-DD.md` | Notes of one day | The last three days |

Older notes stay on disk and are not loaded automatically.

## Remembering

- Durable facts go in `MEMORY.md`; time-bound notes go in today's file.
- Use `edit_file` to add to an existing file. `write_file` replaces the whole file, so read it first.
- Keep `MEMORY.md` short: update the existing line instead of adding a duplicate.
- Save only what the user said or confirmed.
- **Never** store passwords, tokens, API keys or other secrets.

## Recalling

If the answer is not already in your context, search the files before saying you do not know:

```
exec(command="grep -rniE 'keyword|synonym' memory/")
```

If `exec` is not available, use `list_dir` on `memory/` and `read_file`.
