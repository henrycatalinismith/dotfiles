# zellij-plugins

Three Zellij plugins, `sidebar`, `palette` and `dashboard`, that make Zellij feel like
[Rex](https://superlogical.com) (Superlogical's terminal multiplexer). Rex is
the reference: when in doubt about how something should behave, do what Rex
does.

`build.sh` builds them all to wasm and installs them to
`~/.config/zellij/plugins/{sidebar,palette,dashboard}.wasm`. chezmoi runs it
whenever the source changes (`.chezmoiscripts/run_onchange_after_build-zellij-plugins.sh.tmpl`).
This directory is in `.chezmoiignore`, so the source itself isn't installed.

## UX rules

These are deliberate. Don't simplify them away.

- **Tabs are labelled by what's running in them** (`hx`, `opencode`,
  `lazygit`), with an icon chip, not by tab name. If the program sets its own
  pane title (opencode's `OC | session name`), that title replaces the label,
  but the icon still comes from the program. Session specs don't name tabs.
  A tab name you set yourself shows as the detail text.
- **Every session and tab is in the sidebar** at once. Sessions sorted by
  creation time, oldest at the top. Clicking, Enter, or Ctrl+Tab / Ctrl+Shift+Tab move through
  them in sidebar order, crossing into the next session after its last tab.
- **Status badges** at the right edge of each row come from Zellij's
  attention tracking: ✓ done, ✗ failed, ● needs you, • new output. A working
  tab shows a spinner in place of its icon instead (session headers still
  show it as a badge). The tab you're looking at never shows "new output". Other
  sessions' headers show their most urgent status; the current session's
  header doesn't, since its tabs are visible.
- **⌘W never closes the window.** Closing a session's last tab moves you to
  the next session and deletes the old one. Closing the last tab of the only
  session swaps in a fresh tab. The same applies when the last program in a
  tab exits.
- **Dead sessions don't linger.** Sessions are deleted (`delete-session`),
  not just killed, so they don't stay in the list as EXITED.
- **No flashing when switching sessions.** The sidebar draws as soon as it has
  data and never shows a placeholder message.
- **Modes show their hotkeys.** In any mode other than Normal or Locked (e.g.
  after Ctrl+T), the sidebar swaps the list for that mode's hotkeys, read from
  the live keybinds. Bindings shared with Normal mode and bare mode switches
  are left out.
- **The palette (⇧⌘P)** has Rex-style commands. "New Session" lists "Blank new
  session" plus the sessions defined in the *same*
  `~/.config/rex/sessions/*.lua` files Rex uses, so both
  apps share one list.

## How it fits together

- **sidebar, one per tab**: from the layout templates in
  `dot_config/zellij/layouts/sidebar.kdl`. Draws the list and handles mouse and
  keys when focused. Also closes its tab once the last terminal in it exits.
- **sidebar, `mode "navigator"`, one per session**: hidden, loaded from
  `load_plugins` in `config.kdl`. Receives `next`, `prev`, `close-tab` and
  `close-pane` (⌘W: closes the focused pane, or the tab if it's the last one)
  messages from keybinds and the palette. Only this one acts on messages:
  with one instance per tab reacting, each would act in turn as the previous
  one switched tabs.
- **palette**: floating, launched by ⇧⌘P.
- **dashboard**: a full-tab list of the sessions defined in
  `~/.config/rex/sessions/*.lua` (↑↓ / j k, Enter to open,
  Esc for a fresh tab). It's the only tab of `layouts/dashboard.kdl`, which is
  Zellij's `default_layout`, so it's what you see at startup. It also replaces
  the last tab of the last session when you close it. Opening a session from a dashboard that's
  alone in its session deletes that throwaway session. Each definition's
  `label`, `cwd` and `tabs` (`command = { … }`) are scraped with awk, so keep
  them one per line. Sessions that aren't running are created with `sidebar.kdl`
  in that cwd, with one tab per defined command.

The plugin address and `mode "navigator"` must match exactly in three places
or messages silently go nowhere: `load_plugins` and the keybinds in
`config.kdl`, and Close Tab in `palette/src/main.rs`.

## Gotchas

- **⌘W only reaches Zellij** because `dot_local/bin/executable_setup-macos.sh`
  moves Zellij.app's Close Window menu item to ⇧⌘W. macOS menu shortcuts beat
  keybinds, so without it ⌘W closes the window and everything in it. Changes
  to menu shortcuts need a full restart of Zellij.app.
- **Zellij.app reloads every plugin** in the session you switch to, on every
  switch. The permission grant (cached) arrives 20–70ms after the first
  renders, but session data arrives within ~2ms, so render on data, not on
  permission.
- **The navigator never gets a `ModeUpdate`**, so it doesn't know the session
  name that way. Use `is_current_session` from the session list.
- **Plugin timers stop** in a session nobody is attached to. So killing the
  session you just left is done by a shell command (`KILL_SCRIPT`), not a
  timer. It puts `/opt/homebrew/bin` on PATH because Zellij.app's environment
  may not include it.
- **Other sessions only update every second** (`POLL_EVERY`). Zellij 0.46 only
  pushes the current session's changes.
- **The opencode fallback** for the working spinner reads opencode's SQLite
  database and matches panes titled `OC | <session title>`.
- **The palette's "Blank new session"** layout is baked in at build time from
  `sidebar.kdl`. Rebuild after editing it.

## Testing and debugging

- After `build.sh`, running sessions keep the old plugin. Quit Zellij.app,
  `zellij delete-all-sessions -y`, and reopen it.
- `eprintln!` from a plugin does **not** show up in `zellij.log`. Write to a
  file instead: `/cache/…` works before the permission grant and is shared by
  every session. On the host it's
  `~/Library/Caches/org.Zellij-Contributors.Zellij/file:<plugin path>/plugin_cache/`.
  `/tmp` maps to `$TMPDIR/zellij-501/`.
- Sessions with no window attached won't create tabs. To test without
  disturbing the user's windows, run `zellij -s test` in a background Rex pane
  (`rex split --focus=false -- zellij -s test`) and drive it with
  `rex send-key` (e.g. `cmd+w`) and `zellij -s test action …`.
- The command-line `zellij` client doesn't reproduce Zellij.app behaviour
  (plugin reloads on switch, menu shortcuts). Confirm those in the app.
- Check config and layouts with `zellij --config <file> setup --check` and
  `zellij --layout <file> setup --check`. Both really parse.

## Ideas not done yet

- **Activity sounds** like Rex's (done / failed / needs you). Plan: the
  navigator remembers each tab's last status and, on entering one of those
  states, runs `afplay -v <volume> /System/Library/Sounds/<name>.aiff`. Skip
  the tab in view and the initial load. Settings on the `load_plugins` block.
  Watch for double sounds with Zellij.app's own desktop notifications.
