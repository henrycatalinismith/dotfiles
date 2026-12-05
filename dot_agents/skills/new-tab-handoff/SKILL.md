---
name: new-tab-handoff
description: Use when the user says "let's work on that in a new tab", "do that in a separate tab", "hand this off to another tab" or similar. Starts a fresh OpenCode agent in a new zellij tab with a self-contained handoff prompt. Do not do the work yourself.
---

# Handing work off to a new zellij tab

The user wants a separate OpenCode agent to do the work in a new zellij tab
while this session carries on. Your job is only the handoff. Do not start the
task yourself, and do not use rex or any other terminal tool for this. Use
zellij.

## 1. Write the handoff prompt

The new agent sees none of this conversation. Write a prompt that lets it
start without asking what "that" means:

- **Goal:** what to do, stated concretely.
- **Where:** the absolute working directory or repo.
- **Context:** the relevant files, decisions already made, and approaches
  already ruled out.
- **Constraints:** anything the user asked for or asked to avoid.
- **Done when:** how the agent knows it has finished.
- End with: "If anything here is ambiguous, ask the user before proceeding."

Keep it brief. Include the facts it needs, not the transcript.

## 2. Launch it

Write the prompt to a unique temp file, then open the tab in one command.
Use `--no-focus` so the user stays in this tab:

```sh
f=$(mktemp "$TMPDIR/opencode/handoff.XXXXXX")
# write the prompt into "$f" (e.g. with the write tool, or a quoted heredoc)
zellij action new-tab --no-focus --cwd <abs-dir> \
  -- sh -c 'opencode --prompt "$(cat "$1")"' _ "$f"
```

- Don't check environment variables to decide whether you're in zellij,
  because they aren't always passed through. Run the command. If zellij
  reports an error, tell the user the exact error and stop.
- The OpenCode CLI has no flag for choosing the model or agent, so the new
  session starts with the defaults. If the work requires plan mode or a
  particular model, mention that to the user.

## 3. Report

Give the user a one-line summary of what you handed off. Don't mention the
tab's name, because it gets renamed automatically.
