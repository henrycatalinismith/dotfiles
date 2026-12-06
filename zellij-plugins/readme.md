# zellij-plugins

Two Zellij plugins, `sidebar` and `dashboard`, that make Zellij feel like
[Rex](https://superlogical.com) (Superlogical's terminal multiplexer). Rex is
the reference: when in doubt about how something should behave, do what Rex
does.

`build.sh` builds them all to wasm and installs them to
`~/.config/zellij/plugins/{sidebar,dashboard}.wasm`. chezmoi runs it
whenever the source changes (`.chezmoiscripts/run_onchange_after_build-zellij-plugins.sh.tmpl`).
This directory is in `.chezmoiignore`, so the source itself isn't installed.

## Logical sessions

Everything runs in **one Zellij session**. The "sessions" in the sidebar,
palette and dashboard are logical: a tab named `{session}/{tab_id}` belongs to
`{session}`, so `zellij action list-tabs` shows exactly how tabs are grouped.
Tab names are never shown, and tabs can't be renamed. The session part is
also the session's display name, so Rename Session renames every tab in it.
Tabs without a `/` (the dashboard) are a session of their own.
Switching sessions is just switching tabs, so no plugins reload and every
tab's status is live. `shared/logical.rs` holds the naming and layout helpers,
and each plugin pulls it in with `#[path]`.

- **Tabs are created already in their session.** ⌘T, ⌘O, "Blank new session"
  and opening a session layout all go through `logical.rs`, which creates each
  tab as `{session}/` and adds the id Zellij returns. Session layouts are
  rewritten on the way in, so each `tab` line gets `name="{session}/"` (replacing
  any name it had) and the layout's `cwd`.
- **The navigator keeps names right.** On every tab update it fixes any
  `{session}/…` tab whose id part is wrong, and puts tabs Zellij named itself
  (`Tab #N`, e.g. from `zellij action new-tab`) into the last session you were
  in.
- **None of Zellij's own keys or modes.** `keybinds clear-defaults=true`, and
  everything that creates, closes or moves between tabs is a navigator message,
  because Zellij's tab actions work on global positions and would cross
  sessions.
- **Session order** is creation order, taken from each session's lowest
  `tab_id`. Tab positions within the one Zellij session aren't kept grouped.
  The sidebar groups them instead.

## UX rules

These are deliberate. Don't simplify them away.

- **Tabs are labelled by what's running in them** (`hx`, `opencode`,
  `lazygit`), with an icon chip, not by tab name. If the program sets its own
  pane title (opencode's `OC | session name`), that title replaces the label,
  but the icon still comes from the program.
- **Every session and tab is in the sidebar** at once. Sessions sorted by
  creation time, oldest at the top. Clicking, Enter, or Ctrl+Tab / Ctrl+Shift+Tab move through
  them in sidebar order, crossing into the next session after its last tab.
- **Status badges** at the right edge of each row come from Zellij's
  attention tracking: ✓ done, ✗ failed, ● needs you, • new output. A working
  tab shows a spinner in place of its icon instead (session headers still
  show it as a badge). The tab you're looking at never shows "new output". Other
  sessions' headers show their most urgent status; the current session's
  header doesn't, since its tabs are visible.
- **⌘W never closes the window.** Closing the tab you're on moves you to
  another tab in the same session, or to the next session after its last tab.
  Closing the very last tab swaps in the dashboard. The same applies when the
  last program in a tab exits.
- **⌘1–9 and ⌘{ / ⌘}** stay within the session you're in.
- **The sidebar never shows a placeholder.** It draws as soon as it has data.
- **The palette (⇧⌘P, or the sidebar's first button)** takes over the sidebar
  of the tab you're in, like the inbox does, rather than floating. It has
  Rex-style commands. "New Session" lists "Blank new session" plus the session
  layouts in `~/.config/zellij/layouts`. Renaming a session renames every tab's
  prefix. Esc, running a command or clicking elsewhere puts the list back.

## How it fits together

- **sidebar, one per tab**: from the layout templates in
  `dot_config/zellij/layouts/sidebar.kdl`. Draws the list and handles mouse and
  keys when focused. Also closes its tab once the last terminal in it exits.
  Holds the command palette (`sidebar/src/palette.rs`) as one of its views.
- **sidebar, `mode "navigator"`**: hidden, loaded from `load_plugins` in
  `config.kdl`. Receives `next`, `prev` (sidebar order), `tab-next`,
  `tab-prev`, `goto-1`…`goto-9` (within the session), `new-tab`,
  `new-opencode`, `new-session`, `close-tab`, `close-session` and `close-pane`
  (⌘W: closes the focused pane, or the tab if it's the last one) from
  keybinds. It also claims stray tabs. ⇧⌘P sends it `palette`, which it
  forwards as `open-palette` to the sidebar in the active tab by plugin id, so
  the dashboard tab (no sidebar) gets nothing instead of a stray sidebar pane. Only this one acts on messages:
  with one instance per tab reacting, each would act in turn as the previous
  one switched tabs.
- **dashboard**: a full-tab list of the session layouts in
  `~/.config/zellij/layouts` (↑↓ / j k, Enter to open, Esc for a fresh
  session). It's the only tab of `layouts/dashboard.kdl`, which is Zellij's
  `default_layout`, so it's what you see at startup. It also replaces the last
  tab when you close it. It closes its own tab once you pick something. Each
  layout's first `cwd "…"` line is the session's cwd, and `tab` lines must
  start their line so they can be rewritten.

The plugin address and `mode "navigator"` must match exactly in two places
or messages silently go nowhere: `load_plugins` and the keybinds in
`config.kdl`.

## Gotchas

- **⌘W only reaches Zellij** because `dot_local/bin/executable_setup-macos.sh`
  moves Zellij.app's Close Window menu item to ⇧⌘W. macOS menu shortcuts beat
  keybinds, so without it ⌘W closes the window and everything in it. Changes
  to menu shortcuts need a full restart of Zellij.app.
- **The permission grant** (cached) arrives 20–70ms after the first renders,
  but tab data arrives within ~2ms, so render on data, not on permission.
- **Plugin-to-plugin messages need `MessageAndLaunchOtherPlugins`.** Without
  that permission, Zellij drops them silently. Send them by plugin id: when
  they're sent by URL, Zellij adds `caller_cwd` to the config, so they don't
  match the per-tab sidebars. Adding a permission makes Zellij ask again, and
  the hidden navigator can't show that prompt. Grant it from a visible sidebar,
  or add it to `~/Library/Caches/org.Zellij-Contributors.Zellij/permissions.kdl`.
- **The navigator never gets a `ModeUpdate`.** Work out the current session
  from the active tab's prefix.
- **Blank tabs get their sidebar** from the `new_tab_template` of the layout
  the Zellij session started with (`dashboard.kdl`).

## Testing and debugging

- After `build.sh`, running sessions keep the old plugin. Quit Zellij.app,
  `zellij delete-all-sessions -y`, and reopen it.
- `eprintln!` from a plugin does **not** show up in `zellij.log`. Write to a
  file instead: `/cache/…` works before the permission grant and is shared by
  every session. On the host it's
  `~/Library/Caches/org.Zellij-Contributors.Zellij/file:<plugin path>/plugin_cache/`.
  `/tmp` maps to `$TMPDIR/zellij-501/`.
- Sessions with no window attached won't create tabs. To test without
  disturbing the user's windows, give one a pty in the background:
  `script -q /dev/null sh -c 'stty rows 50 cols 200; exec zellij -s test' &`.
  Send it navigator messages with
  `zellij -s test action pipe --plugin file:~/.config/zellij/plugins/sidebar.wasm --plugin-configuration mode=navigator --name new-tab </dev/null`,
  send keys to a focused plugin with `zellij -s test action write 13`, and
  check the result with `action list-tabs` / `current-tab-info`.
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
