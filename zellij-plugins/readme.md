# zellij-plugins

A Zellij plugin, `sidebar`, that turns one Zellij session into a workspace
for running many projects and agents side by side. It started out as a copy
of [Rex](https://superlogical.com) (Superlogical's terminal multiplexer) and
still borrows its look and keybindings, but it has gone further. What Rex
calls sessions are projects here: groups of tabs that all live in one Zellij
session, so every tab's status stays live and switching between them is
instant. It's built for heavier multitasking and agent orchestration than
Rex handles comfortably. Rex is still a good source of ideas for small UX
details, but the rules below come first, and so do multitasking and agent
workflows.

`build.sh` builds it to wasm and installs it to
`~/.config/zellij/plugins/sidebar.wasm`. chezmoi runs it
whenever the source changes (`.chezmoiscripts/run_onchange_after_build-zellij-plugins.sh.tmpl`).
This directory is in `.chezmoiignore`, so the source itself isn't installed.

## Projects

Everything runs in **one Zellij session**. The projects in the sidebar,
palette and dashboard are groups of its tabs: a tab named `{project}/{tab_id}` belongs to
`{project}`, so `zellij action list-tabs` shows exactly how tabs are grouped.
Tab names are never shown, and tabs can't be renamed. The project part is
also the project's display name, so Rename Project renames every tab in it.
Tabs without a `/` (the dashboard) are a project of their own.
Switching projects is just switching tabs, so no plugins reload and every
tab's status is live. `shared/logical.rs` holds the naming and layout helpers,
and each plugin pulls it in with `#[path]`.

- **Tabs are created already in their project.** ⌘T, ⌘O, "Blank new project"
  and opening a project all go through `logical.rs`, which creates each
  tab as `{project}/` and adds the id Zellij returns. A project's tabs get
  `name="{project}/"` (replacing any name they had) and the project's `cwd`.

## Project and session files

A project is a file in `~/.config/zellij/projects/*.kdl`, named after the
file. Its `tab` nodes are ordinary Zellij layout tabs, so splits, `command`,
`args` and so on all work. The sidebar templates are added by the plugin, so
they don't go in the file. A tab's own `cwd` is relative to the project's, and
its `focus=true` picks the tab you land on.

```kdl
project {
    cwd "~/journal"
    tab {
        pane command="glow"
    }
}
```

A session template is a list of projects to open together, in order, in
`~/.config/zellij/sessions/*.kdl`:

```kdl
session {
    project "dotfiles"
    project "nosedive"
}
```

Both are read with the `kdl` crate (KDL v1, like Zellij's own files). Nodes
the plugin doesn't know are skipped, so new settings can be added without
breaking anything. A file that doesn't parse is left out of the pickers, and
a session's projects that don't exist are skipped. `logical::session_layout`
joins the projects' tabs into one layout with the sidebar templates. The first
project's focused tab gets focus, and the navigator numbers the tabs as usual.
A session is named after its template, or `work 2`, `work 3`… if that's taken.

**Saving.** The palette's Save Project writes the current project to
`projects/{name}.kdl`, and Save Session writes the session's projects, in
sidebar order, to `sessions/{name}.kdl`. The name is asked for, prefilled, and
the hint says when Enter will overwrite a file. Save Session also saves any
project that has no file yet, and leaves existing ones alone. Tabs come from
`dump_session_layout_for_tab`, tidied by `logical::saved_tab`: the sidebar
goes, splits stay, commands keep only the program's name (no `args`), and pane
`cwd`s become relative to the project's, which is the one most of its tabs are
in. Zellij's dump leaves out the `cwd` of some command panes, so those open in
the project's folder. Files are written with `run_command`, since plugins
can't reach `~/.config` through the filesystem.
- **The navigator keeps names right.** On every tab update it fixes any
  `{project}/…` tab whose id part is wrong, and puts tabs Zellij named itself
  (`Tab #N`, e.g. from `zellij action new-tab`) into the last project you were
  in.
- **None of Zellij's own keys or modes.** `keybinds clear-defaults=true`, and
  everything that creates, closes or moves between tabs is a navigator message,
  because Zellij's tab actions work on global positions and would cross
  projects.
- **Project order** is creation order, taken from each project's lowest
  `tab_id`. Tab positions within the one Zellij session aren't kept grouped.
  The sidebar groups them instead.

## Sessions

- **From the palette** (New Session), the layout starts a new Zellij session,
  which you're switched to.
- **From the dashboard**, the session is still empty, so the tabs open in it
  and it takes the template's name. No empty session is left behind.
- **Custom session** lists every project. Space checks one, and the
  numbers show the order they'll open in (the order you checked them). Enter
  starts the session with a random name. Esc goes back.

## UX rules

These are deliberate. Don't simplify them away.

- **Tabs are labelled by what's running in them** (`hx`, `opencode`,
  `lazygit`), with an icon chip, not by tab name. If the program sets its own
  pane title (opencode's `OC | session name`), that title replaces the label,
  but the icon still comes from the program.
- **lazygit tabs show unstaged changes** at the right edge, before any badge:
  lines added in green, removed in red, with new files counted as added. A
  side that's zero is left out, and a clean repo shows nothing. Only the
  sidebar in the active tab runs git, every 3s.
- **Every project and tab is in the sidebar** at once. Projects sorted by
  creation time, oldest at the top. Clicking, Enter, or Ctrl+Tab / Ctrl+Shift+Tab move through
  them in sidebar order, crossing into the next project after its last tab.
- **Status badges** at the right edge of each row come from Zellij's
  attention tracking: ✓ done, ✗ failed, ● needs you, • new output. A working
  tab shows a spinner in place of its icon instead (project headers still
  show it as a badge). The tab you're looking at never shows "new output". Other
  projects' headers show their most urgent status; the current project's
  header shows only the spinner, and only when working is its most urgent
  status, since its tabs are visible.
- **⌘W never closes the window.** Closing the tab you're on moves you to
  another tab in the same project, or to the next project after its last tab.
  Closing the very last tab swaps in the dashboard. The same applies when the
  last program in a tab exits.
- **⌘1–9 and ⌘{ / ⌘}** stay within the project you're in.
- **The sidebar never shows a placeholder.** It draws as soon as it has data.
- **The palette (⇧⌘P, or the sidebar's first button)** takes over the sidebar
  of the tab you're in, like the inbox does, rather than floating. It has
  commands modelled on Rex's. "New Project" lists "Blank new project" plus the
  projects in `~/.config/zellij/projects`. "New Session" lists "Blank session",
  "Custom session" and the session templates. Renaming a project renames every tab's
  prefix. Esc, running a command or clicking elsewhere puts the list back.

## How it fits together

- **sidebar, one per tab**: from the layout templates in
  `dot_config/zellij/layouts/sidebar.kdl`. Draws the list and handles mouse and
  keys when focused. Also closes its tab once the last terminal in it exits.
  Holds the command palette (`sidebar/src/palette.rs`) as one of its views.
- **sidebar, `mode "navigator"`**: hidden, loaded from `load_plugins` in
  `config.kdl`. Receives `next`, `prev` (sidebar order), `tab-next`,
  `tab-prev`, `goto-1`…`goto-9` (within the project), `new-tab`,
  `new-opencode`, `close-tab` and `close-pane`
  (⌘W: closes the focused pane, or the tab if it's the last one) from
  keybinds. It also claims stray tabs. ⇧⌘P sends it `palette`, which it
  forwards as `open-palette` to the sidebar in the active tab by plugin id, so
  the dashboard tab (whose sidebar ignores it) gets nothing instead of a stray sidebar pane. Only this one acts on messages:
  with one instance per tab reacting, each would act in turn as the previous
  one switched tabs.
- **sidebar, `mode "dashboard"`**: the left of the dashboard tab, the only
  tab of `layouts/dashboard.kdl`, which is Zellij's `default_layout`, so it's
  what you see at startup. It also replaces the last tab when you close it
  (`DASHBOARD_TAB`, which must match the layout). It's the palette's New
  Session page, plus the projects (to start the session with just one),
  and nothing else: no buttons, no other views, and it ignores
  `open-palette`. Picking something opens it and closes the dashboard's tab.
  Esc does the same with a fresh blank project, or just closes it if other tabs
  exist. The right of the tab is
  `~/.local/bin/dashboard-splash` (a `cbonsai` growing live), which never exits.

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
- **The navigator never gets a `ModeUpdate`.** Work out the current project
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
- Unit tests run on the host, not wasm:
  `rustup run stable cargo test --target aarch64-apple-darwin`.

## Ideas not done yet

- **Activity sounds** like Rex's (done / failed / needs you). Plan: the
  navigator remembers each tab's last status and, on entering one of those
  states, runs `afplay -v <volume> /System/Library/Sounds/<name>.aiff`. Skip
  the tab in view and the initial load. Settings on the `load_plugins` block.
  Watch for double sounds with Zellij.app's own desktop notifications.
