---
name: lmk-when
description: Use when the user says "lmk when …", "let me know when …", "ping me when …" or "tell me when …" about any future condition or time (a file appearing, a build or deploy finishing, a process exiting, a page changing, N minutes passing). The user may not be watching the screen, so they must get an audible alert.
---

# lmk when <condition>

The user wants an **audible** alert when something happens. A text reply is not
enough, because they may be away from the screen. Don't block the session with
`sleep` or `while` loops. Schedule the work with the automation tool (in Code
Mode, `tools.automation.create`) so the session stays free.

The helper is `~/.agents/skills/lmk-when/lmk`:

- `lmk alert "<msg>"` shows a macOS notification with `<msg>`, plays `alert.wav`, then speaks `<msg>` with `say -v Zarvox`.
- `lmk check <id> "<msg>" '<cmd>'` alerts once (per `<id>`) if `<cmd>` exits with 0.
- `lmk giveup <id> "<msg>"` alerts unless `<id>` already fired.

Keep spoken messages short and specific, for example "Build finished", not "Condition met".

## 1. Classify the condition

- **A tool can already wait for it (prefer this):** many CLIs block until
  something finishes, such as `gh run watch <id> --exit-status`, `gh pr checks <n> --watch`,
  `kubectl rollout status deploy/x`, `kubectl wait …`, `docker wait <c>`, or
  `while kill -0 <pid>; do sleep 2; done` for a process. Run it as a
  **background** shell command chained to the alert, and report success and failure differently:
  `gh run watch <id> --exit-status && lmk alert "Build passed" || lmk alert "Build failed"`.
  You don't need to choose an interval or a timeout, beyond any timeout flag the
  tool supports. Find the exact target first, for example the latest run id from
  `gh run list --branch <branch> -L 1`.
- **Time-only** ("in 10 min", "10 seconds from now"): create one `at` automation
  with the shell action `~/.agents/skills/lmk-when/lmk alert "<msg>"`. You're done.
- **Checkable, with no tool that waits for it:** write a shell command that exits 0 **only** when the condition is
  true, for example `test -e /path`, `! pgrep -f foo`, `gh run view <id> --json status -q '.status=="completed"' | grep -q true`,
  `curl -sf url | grep -q text`. Test it once now. If it's already true, alert
  immediately and stop.
- **Vague:** ask one short question to turn it into a checkable command.

## 2. Polling only: pick the interval and timeout from cost and expected duration

There are no fixed defaults. Estimate:

- **Cost of one check:** local file or process checks are cheap. CLI/API calls
  (`gh`, `kubectl`, `curl`) are moderate and rate-limited. Heavy scrapes and
  browser checks are expensive.
- **Expected duration:** use what you know, such as history (`gh run list`
  durations), the type of task, or the user's estimate. If you really can't
  estimate it, ask.

Then:

- Interval ≈ expected duration ÷ 10–20, with a floor that depends on cost: about
  5 s for cheap checks, 30–60 s for API calls, and several minutes for expensive checks.
- Timeout ≈ 2–3 × the expected duration.

## 3. Polling only: schedule it

The automation tool's minimum interval is **1 minute**. If the interval you chose is under
a minute, or the whole wait is short (under about 15 min), run a background shell loop
instead. It must have a timeout:

```sh
end=$(($(date +%s)+<timeout_s>)); until sh -c '<cmd>'; do [ $(date +%s) -ge $end ] && { lmk alert "Gave up waiting for <thing>"; exit 1; }; sleep <interval_s>; done; lmk alert "<msg>"
```

Otherwise, use a unique id, for example `lmk-<slug>-<epoch>`, and create two automations:

1. Checker: trigger `{ type: "every", every: "<interval>" }`, `expires` = the timeout,
   shell action `~/.agents/skills/lmk-when/lmk check <id> "<msg>" '<cmd>'`.
2. Give-up: trigger `{ type: "at", at: "in <timeout>" }`, shell action
   `~/.agents/skills/lmk-when/lmk giveup <id> "Gave up waiting for <thing>"`.

## 4. Tell the user

In one or two lines, say what you're checking (the command), the interval, the
timeout and your reasoning, so they can correct it.
