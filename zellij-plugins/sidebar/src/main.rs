use std::collections::BTreeMap;
use zellij_tile::prelude::*;
use zellij_tile::prelude::actions::Action;

const RESET: &str = "\u{1b}[0m";

#[derive(Clone)]
struct Row {
    session: String,
    tab_position: usize,
    tab_id: usize,
    program: String,
    label: String,
    detail: String,
    is_current_session: bool,
    is_active_tab: bool,
    status: AttentionStatus,
    /// An opencode session that finished while you weren't looking at it.
    ready: bool,
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const TICK: f64 = 0.1;
/// Sessions and opencode status are polled every this many ticks.
const POLL_EVERY: u32 = 10;
/// A working opencode session keeps updating after its last idle time. Idle sessions can
/// get a few trailing writes just after going idle, hence the one-second allowance.
/// Prints `B|I <tab> title <tab> time_idle` per session, then `S <tab> title <tab> seen` from
/// the log of when each session's tab was last looked at.
const BUSY_QUERY: &str = r#"t=$(printf '\t'); sqlite3 -readonly -separator "$t" ~/.local/share/opencode/opencode.db \
    "select case when time_updated > coalesce(time_idle, 0) + 1000 then 'B' else 'I' end, title, \
    coalesce(time_idle, 0) from session_v2 where parent_id is null and time_archived is null"
f="$HOME/.local/state/zellij/opencode-seen"; [ -f "$f" ] && awk '{print "S\t" $0}' "$f"; true"#;
/// Records that an opencode session's tab has just been looked at, so it's no longer ready.
const SEEN_SCRIPT: &str = r#"d="$HOME/.local/state/zellij"; f="$d/opencode-seen"; mkdir -p "$d"; touch "$f"
now=$(( $(date +%s) * 1000 + 999 )); t=$(printf '\t')
# An empty title holds the baseline for sessions never looked at, such as renamed ones.
grep -q "^$t" "$f" || printf '\t%s\n' "$now" >> "$f"
awk -F'\t' -v t="$1" '$1 != t' "$f" > "$f.tmp"
printf '%s\t%s\n' "$1" "$now" >> "$f.tmp" && mv "$f.tmp" "$f""#;
const READY_FG: &str = "\u{1b}[38;5;75m";

enum Line {
    Header(String, bool, AttentionStatus, usize),
    Item(usize),
    Footer(bool),
}

#[derive(Default)]
struct Sidebar {
    sessions: Vec<SessionInfo>,
    current_tabs: Vec<TabInfo>,
    current_panes: PaneManifest,
    rows: Vec<Row>,
    lines: Vec<Line>,
    cursor: usize,
    scroll: usize,
    focused: bool,
    permitted: bool,
    plugin_id: u32,
    session_name: Option<String>,
    tab_had_terminals: bool,
    /// Headless instance (loaded via `load_plugins`) that handles Ctrl+Tab and ⌘W.
    navigator: bool,
    /// Titles of opencode sessions that are currently working.
    busy_titles: Vec<String>,
    /// When each opencode session last went idle, and when its tab was last looked at (ms).
    idle_at: BTreeMap<String, u64>,
    seen_at: BTreeMap<String, u64>,
    ticks: u32,
    /// Foreground escapes for the theme's selected and unselected pane frames.
    frame_selected: String,
    frame_unselected: String,
    /// Session whose visit the navigator has logged for the dashboard.
    recorded: Option<String>,
    /// Row under the mouse, which shows a close button.
    hovered: Option<usize>,
    cols: usize,
    /// Pane height, whose last line holds the command palette button.
    height: usize,
    palette_hovered: bool,
    floating_hovered: bool,
    lock_hovered: bool,
    locked: bool,
    /// While on, one box listing the tabs that need you replaces the sessions.
    inbox: bool,
    inbox_hovered: bool,
    /// Rows in the inbox, most urgent first, and how far the box's contents are scrolled.
    inbox_rows: Vec<usize>,
    inbox_scroll: usize,
    /// While in a mode other than Normal or Locked, its name and hotkeys replace the list.
    hotkeys: Option<(InputMode, Vec<(String, String)>)>,
}
/// Closes a tab in another session. Zellij.app's environment may not have Homebrew on PATH.
const CLOSE_TAB_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; zellij --session "$1" action close-tab-by-id "$2""#;
/// Gives the client time to switch away before the session goes, then tells the
/// sidebars in the session it switched to. Zellij.app's environment may not have
/// Homebrew on PATH.
const KILL_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; sleep 0.2; zellij delete-session --force "$1"
zellij -s "$2" pipe --name sessions-changed -- x </dev/null"#;
/// Same as the Super Shift p bind. Zellij.app's environment may not have Homebrew on PATH.
const OPEN_PALETTE_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; zellij --session "$1" action launch-or-focus-plugin --floating --move-to-focused-tab file:~/.config/zellij/plugins/palette.wasm"#;
/// Same as `zellij action new-pane --floating`. Zellij.app's environment may not have Homebrew on PATH.
const NEW_FLOATING_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; zellij --session "$1" action new-pane --floating"#;
/// Appends a visit to the log the dashboard reads, keeping it short.
const RECORD_SCRIPT: &str = r#"d="$HOME/.local/state/zellij"; f="$d/recent-sessions"; mkdir -p "$d"
printf '%s\t%s\t%s\n' "$(date +%s)" "$1" "$2" >> "$f"
tail -n 200 "$f" > "$f.tmp" && mv "$f.tmp" "$f""#;
const DASHBOARD_TAB: &str = r#"layout {
    tab name="Dashboard" {
        pane borderless=true {
            plugin location="file:~/.config/zellij/plugins/dashboard.wasm"
        }
    }
}"#;

register_plugin!(Sidebar);

impl ZellijPlugin for Sidebar {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        self.plugin_id = get_plugin_ids().plugin_id;
        self.navigator = configuration.get("mode").map(String::as_str) == Some("navigator");
        if self.navigator {
            // If MessagePlugin had to launch us as a pane, get out of the way.
            set_selectable(false);
            hide_self();
        }
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::SessionUpdate,
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::Key,
            EventType::Mouse,
            EventType::PermissionRequestResult,
            EventType::ModeUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                self.permitted = true;
                if self.navigator {
                    hide_self();
                } else {
                    set_selectable(true);
                }
                self.refresh_sessions();
                self.poll_busy();
                set_timeout(TICK);
                true
            }
            Event::Timer(_) => {
                set_timeout(TICK);
                self.ticks = self.ticks.wrapping_add(1);
                if self.ticks % POLL_EVERY == 0 {
                    self.refresh_sessions();
                    self.poll_busy();
                    return true;
                }
                self.rows.iter().any(|r| r.status == AttentionStatus::Working)
            }
            Event::RunCommandResult(Some(0), stdout, _, ctx) if ctx.contains_key("busy") => {
                let mut busy = Vec::new();
                let mut idle_at = BTreeMap::new();
                let mut seen_at = BTreeMap::new();
                for line in String::from_utf8_lossy(&stdout).lines() {
                    let mut f = line.splitn(3, '\t');
                    let (Some(kind), Some(title), Some(ms)) = (f.next(), f.next(), f.next()) else { continue };
                    let ms = ms.trim().parse().unwrap_or(0);
                    match kind {
                        "B" => busy.push(title.to_string()),
                        "I" => {
                            idle_at.insert(title.to_string(), ms);
                        }
                        "S" => {
                            seen_at.insert(title.to_string(), ms);
                        }
                        _ => {}
                    }
                }
                if busy != self.busy_titles || idle_at != self.idle_at || seen_at != self.seen_at {
                    self.busy_titles = busy;
                    self.idle_at = idle_at;
                    self.seen_at = seen_at;
                    self.rebuild();
                    return true;
                }
                false
            }
            Event::ModeUpdate(mode) => {
                let colours = &mode.style.colors;
                let selected = fg_escape(colours.frame_selected.base);
                let unselected = colours.frame_unselected.map(|f| fg_escape(f.base)).unwrap_or_default();
                let restyled = selected != self.frame_selected || unselected != self.frame_unselected;
                self.frame_selected = selected;
                self.frame_unselected = unselected;
                let hotkeys = mode_hotkeys(&mode);
                let rehinted = hotkeys != self.hotkeys;
                self.hotkeys = hotkeys;
                let locked = mode.mode == InputMode::Locked;
                let relocked = locked != self.locked;
                self.locked = locked;
                if mode.session_name != self.session_name {
                    self.session_name = mode.session_name;
                    self.rebuild();
                    return true;
                }
                restyled || rehinted || relocked
            }
            Event::SessionUpdate(sessions, _resurrectable) => {
                // Zellij 0.46 only pushes the current session here unprompted;
                // keep peers from the last explicit poll.
                self.merge_sessions(sessions);
                self.rebuild();
                self.record_visit();
                true
            }
            Event::TabUpdate(tabs) => {
                self.current_tabs = tabs;
                self.rebuild();
                true
            }
            Event::PaneUpdate(panes) => {
                let own_id = self.plugin_id;
                self.focused = panes
                    .panes
                    .values()
                    .flatten()
                    .any(|p| p.is_plugin && p.is_focused && p.id == own_id);
                self.close_tab_if_orphaned(&panes);
                self.current_panes = panes;
                self.rebuild();
                self.record_visit();
                true
            }
            Event::Key(key) => self.handle_key(key),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        // Zellij.app reloads every plugin on each session switch, and the (cached) permission
        // grant lands tens of ms after the first renders. Session data arrives sooner, so draw
        // as soon as there's something to show.
        // Sidebars in background tabs only get their ModeUpdate once their tab is first
        // focused. Until then the frame colours are unset and every session's box would be
        // drawn in the default foreground, which looks like the selected frame.
        if self.navigator || self.frame_selected.is_empty() || (!self.permitted && self.rows.is_empty()) {
            return;
        }
        self.height = rows;
        if let Some((mode, hotkeys)) = &self.hotkeys {
            print!("{}", render_hotkeys(*mode, hotkeys, &self.frame_selected, rows, cols));
            return;
        }
        let rows = rows.saturating_sub(1);
        self.cols = cols;
        let mut out = Vec::new();
        if self.inbox {
            self.ensure_inbox_cursor_visible(rows);
            out = self.render_inbox(rows, cols);
        } else {
            self.ensure_cursor_visible(rows);
            let frame = |current: bool| if current { &self.frame_selected } else { &self.frame_unselected };
            for line in self.lines.iter().skip(self.scroll).take(rows) {
                out.push(match line {
                    Line::Footer(current) => render_footer(frame(*current), cols),
                    Line::Header(name, current, status, ready) => {
                        render_header(name, *current, *status, *ready, frame(*current), cols, self.ticks)
                    }
                    Line::Item(i) => {
                        let row = &self.rows[*i];
                        let under_cursor = self.focused && self.cursor == *i;
                        let hovered = self.hovered == Some(*i);
                        render_item(row, under_cursor, hovered, frame(row.is_current_session), cols, self.ticks)
                    }
                });
            }
        }
        if self.height > 0 {
            out.resize(rows, String::new());
            let style = |hovered: bool| if hovered { "\u{1b}[1m" } else { "\u{1b}[2m" };
            let (palette, floating) = (style(self.palette_hovered), style(self.floating_hovered));
            let (lock_glyph, lock_colour) =
                if self.locked { ("\u{f023}", "\u{1b}[38;5;203m") } else { ("\u{f09c}", "") };
            let lock = format!("{}{lock_colour}", style(self.lock_hovered));
            let inbox_colour = if self.inbox { READY_FG } else { "" };
            let inbox = format!("{}{inbox_colour}", style(self.inbox_hovered));
            out.push(format!(
                " {palette}\u{f0633}{RESET} {floating}\u{f067}{RESET} {lock}{lock_glyph}{RESET} {inbox}\u{f0687}{RESET}"
            ));
        }
        print!("{}", out.join("\n"));
    }

    fn pipe(&mut self, msg: PipeMessage) -> bool {
        // Sent by KILL_SCRIPT once the closed session is gone, so it doesn't linger here
        // until the next poll.
        if msg.name == "sessions-changed" {
            if let PipeSource::Cli(id) = &msg.source {
                unblock_cli_pipe_input(id);
            }
            self.refresh_sessions();
            return !self.navigator;
        }
        // Only the single navigator instance acts. With one instance per tab, each would
        // react in turn as the previous one switched tabs, skipping ahead.
        if !self.navigator {
            return false;
        }
        let Ok((focused, _)) = get_focused_pane_info() else {
            return false;
        };
        // That's really a tab ID, which drifts from the position once tabs have been closed.
        let focused_tab = self
            .current_tabs
            .iter()
            .find(|t| t.active)
            .or_else(|| self.current_tabs.iter().find(|t| t.tab_id == focused))
            .map_or(focused, |t| t.position);
        match msg.name.as_str() {
            "next" => self.step(focused_tab, 1),
            "prev" => self.step(focused_tab, -1),
            "close-tab" => self.close_tab(focused_tab),
            "close-pane" => self.close_pane(focused_tab),
            _ => {}
        }
        false
    }
}

impl Sidebar {
    /// Without this, closing the last terminal leaves a tab holding only the sidebar.
    fn close_tab_if_orphaned(&mut self, panes: &PaneManifest) {
        // The tab's own sidebar handles this; the navigator doing it too opens two dashboards.
        if self.navigator {
            return;
        }
        let own_id = self.plugin_id;
        let Some((tab_position, tab_panes)) = panes
            .panes
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.is_plugin && p.id == own_id))
        else {
            return;
        };
        let has_terminals = tab_panes.iter().any(|p| !p.is_plugin);
        if has_terminals {
            self.tab_had_terminals = true;
        } else if self.tab_had_terminals {
            self.tab_had_terminals = false;
            let tab_position = *tab_position;
            self.close_tab(tab_position);
        }
    }

    /// Closes the focused pane, or the whole tab via `close_tab` if it's the last terminal.
    fn close_pane(&mut self, tab_position: usize) {
        let terminals = self
            .current_panes
            .panes
            .get(&tab_position)
            .map_or(0, |ps| ps.iter().filter(|p| !p.is_plugin && !p.exited).count());
        if terminals > 1 {
            close_focus();
        } else {
            self.close_tab(tab_position);
        }
    }

    /// Closes a tab without letting the last one take the whole window with it:
    /// the last tab of a session moves you to the next session and kills this one,
    /// and the last tab of the only session is swapped for a fresh tab.
    fn close_tab(&mut self, tab_position: usize) {
        let tab_id = self
            .current_tabs
            .iter()
            .find(|t| t.position == tab_position)
            .map(|t| t.tab_id as u64);
        let close = || match tab_id {
            Some(id) => close_tab_with_id(id),
            None => close_tab_with_index(tab_position),
        };
        if self.current_tabs.len() > 1 {
            return close();
        }
        // The headless navigator never gets a ModeUpdate, so fall back to the session list.
        let current = self
            .session_name
            .clone()
            .or_else(|| self.rows.iter().find(|r| r.is_current_session).map(|r| r.session.clone()));
        let Some(current) = current else { return close() };
        let mut names: Vec<&str> = Vec::new();
        for r in &self.rows {
            if names.last() != Some(&r.session.as_str()) {
                names.push(&r.session);
            }
        }
        let here = names.iter().position(|n| *n == current);
        let next = here.and_then(|i| {
            (1..names.len()).map(|d| names[(i + d) % names.len()]).find(|n| *n != current)
        });
        match next {
            Some(next) => {
                switch_session(Some(next));
                // Timers stop once no client is watching this session, so kill it from the host.
                // delete-session also clears it from the resurrectable list.
                run_command(&["sh", "-c", KILL_SCRIPT, "sh", &current, next], BTreeMap::new());
            }
            None => {
                new_tabs_with_layout(DASHBOARD_TAB);
                close();
            }
        }
    }

    /// Logs this session for the dashboard's recent list, once per load. Zellij.app reloads
    /// plugins on every session switch, so that's once per visit. Sessions holding only
    /// the dashboard have no terminals and aren't logged.
    fn record_visit(&mut self) {
        if !self.navigator || !self.permitted {
            return;
        }
        let Some(name) = self.sessions.iter().find(|s| s.is_current_session).map(|s| s.name.clone()) else {
            return;
        };
        if self.recorded.as_ref() == Some(&name) {
            return;
        }
        let mut terminals = self.current_panes.panes.values().flatten().filter(|p| !p.is_plugin && !p.is_floating);
        let Some(pane) = terminals.clone().find(|p| p.is_focused).or_else(|| terminals.next()) else {
            return;
        };
        let Ok(cwd) = get_pane_cwd(PaneId::Terminal(pane.id)) else { return };
        let cwd = cwd.display().to_string();
        run_command(&["sh", "-c", RECORD_SCRIPT, "sh", &name, &cwd], BTreeMap::new());
        self.recorded = Some(name);
    }

    fn poll_busy(&self) {
        if self.navigator {
            return;
        }
        let mut ctx = BTreeMap::new();
        ctx.insert("busy".to_string(), String::new());
        run_command(&["sh", "-c", BUSY_QUERY], ctx);
    }

    /// opencode cuts long pane titles short with "…", so match those by prefix.
    fn full_title(&self, pane_title: &str) -> String {
        let Some(prefix) = pane_title.strip_suffix('…') else { return pane_title.to_string() };
        self.idle_at
            .keys()
            .chain(&self.busy_titles)
            .find(|t| t.starts_with(prefix))
            .cloned()
            .unwrap_or_else(|| pane_title.to_string())
    }

    /// Sessions never looked at (e.g. renamed since) fall back to when tracking began.
    fn is_ready(&self, title: &str) -> bool {
        let title = &self.full_title(title);
        let seen = self.seen_at.get(title).or_else(|| self.seen_at.get(""));
        !self.busy_titles.iter().any(|b| b == title)
            && seen.is_some_and(|seen| self.idle_at.get(title).is_some_and(|idle| idle > seen))
    }

    /// The sidebar in the tab you're looking at records its opencode sessions as seen.
    fn mark_seen(&mut self) {
        if self.navigator || !self.permitted || self.session_name.is_none() {
            return;
        }
        let own_id = self.plugin_id;
        let Some((position, panes)) = self
            .current_panes
            .panes
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.is_plugin && p.id == own_id))
        else {
            return;
        };
        if !self.current_tabs.iter().any(|t| t.position == *position && t.active) {
            return;
        }
        let titles: Vec<String> = panes
            .iter()
            .filter_map(|p| p.title.strip_prefix("OC | ").map(|t| self.full_title(t)))
            .collect();
        for title in titles {
            let idle = self.idle_at.get(&title).copied().unwrap_or(0);
            if self.seen_at.get(&title).is_some_and(|seen| *seen >= idle) {
                continue;
            }
            self.seen_at.insert(title.clone(), idle);
            run_command(&["sh", "-c", SEEN_SCRIPT, "sh", &title], BTreeMap::new());
        }
    }

    fn refresh_sessions(&mut self) {
        if let Ok(snapshot) = get_session_list() {
            self.sessions = snapshot.live_sessions;
            self.rebuild();
        }
    }

    fn merge_sessions(&mut self, incoming: Vec<SessionInfo>) {
        for s in incoming {
            match self.sessions.iter_mut().find(|e| e.name == s.name) {
                Some(existing) => *existing = s,
                None => self.sessions.push(s),
            }
        }
    }

    fn rebuild(&mut self) {
        let mut sessions = self.sessions.clone();
        if let Some(current) = &self.session_name {
            for s in sessions.iter_mut() {
                s.is_current_session = &s.name == current;
            }
        }
        // creation_time is the session's age, so largest first puts the oldest at the top.
        sessions.sort_by_key(|s| std::cmp::Reverse(s.creation_time));

        // Prefer the fresher TabUpdate/PaneUpdate data for the session we are in.
        for s in sessions.iter_mut().filter(|s| s.is_current_session) {
            if !self.current_tabs.is_empty() {
                s.tabs = self.current_tabs.clone();
            }
            if !self.current_panes.panes.is_empty() {
                s.panes = self.current_panes.clone();
            }
        }

        let previous = self.rows.get(self.cursor).map(|r| (r.session.clone(), r.tab_position));
        self.rows.clear();
        self.lines.clear();
        for s in &sessions {
            let header = self.lines.len();
            self.lines.push(Line::Header(s.name.clone(), s.is_current_session, AttentionStatus::Idle, 0));
            let mut session_status = AttentionStatus::Idle;
            let mut ready_count = 0;
            let mut tabs = s.tabs.clone();
            tabs.sort_by_key(|t| t.position);
            for t in tabs {
                let tab_panes = s.panes.panes.get(&t.position);
                let (program, label, detail) = tab_label(&t, tab_panes, s.is_current_session);
                let opencode_busy = tab_panes.is_some_and(|ps| {
                    ps.iter().any(|p| {
                        p.title
                            .strip_prefix("OC | ")
                            .is_some_and(|title| self.busy_titles.contains(&self.full_title(title)))
                    })
                });
                let status = tab_status(&t, opencode_busy);
                session_status = session_status.max(status);
                let watching = s.is_current_session && t.active;
                let ready = !watching
                    && tab_panes.is_some_and(|ps| {
                        ps.iter().any(|p| p.title.strip_prefix("OC | ").is_some_and(|title| self.is_ready(title)))
                    });
                ready_count += ready as usize;
                self.lines.push(Line::Item(self.rows.len()));
                self.rows.push(Row {
                    session: s.name.clone(),
                    tab_position: t.position,
                    tab_id: t.tab_id,
                    program,
                    label,
                    detail,
                    is_current_session: s.is_current_session,
                    is_active_tab: t.active,
                    status,
                    ready,
                });
            }
            self.lines.push(Line::Footer(s.is_current_session));
            // The status badge only summarises sessions you can't see the tabs of at a glance.
            let status = if s.is_current_session { AttentionStatus::Idle } else { session_status };
            self.lines[header] = Line::Header(s.name.clone(), s.is_current_session, status, ready_count);
        }
        self.mark_seen();

        let rank = |r: &Row| match r.status {
            AttentionStatus::NeedsYou => 0,
            AttentionStatus::Failed => 1,
            _ => 2,
        };
        self.inbox_rows = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                r.ready
                    || matches!(r.status, AttentionStatus::NeedsYou | AttentionStatus::Failed | AttentionStatus::Done)
            })
            .collect();
        self.inbox_rows.sort_by_key(|&i| rank(&self.rows[i]));

        let keep = previous.and_then(|p| {
            self.rows.iter().position(|r| (r.session.clone(), r.tab_position) == p)
        });
        self.cursor = match keep {
            Some(i) if self.focused => i,
            _ => self
                .rows
                .iter()
                .position(|r| r.is_current_session && r.is_active_tab)
                .unwrap_or(0),
        };
    }

    /// The inbox box fills `rows`; its contents scroll between the fixed top and bottom edges.
    fn render_inbox(&self, rows: usize, cols: usize) -> Vec<String> {
        let border = &self.frame_selected;
        let body = rows.saturating_sub(2);
        let mut out = vec![render_header("inbox", true, AttentionStatus::Idle, 0, border, cols, self.ticks)];
        if self.inbox_rows.is_empty() && body > 0 {
            let text = truncate("Nothing needs you", cols.saturating_sub(4));
            let pad = cols.saturating_sub(3 + text.chars().count());
            out.push(format!("{border}│{RESET} \u{1b}[2m{text}{RESET}{}{border}│{RESET}", " ".repeat(pad)));
        }
        for &i in self.inbox_rows.iter().skip(self.inbox_scroll).take(body) {
            // Rows from every session share the box, so say which session each is from.
            let mut row = self.rows[i].clone();
            row.detail = row.session.clone();
            let under_cursor = self.focused && self.cursor == i;
            let hovered = self.hovered == Some(i);
            out.push(render_item(&row, under_cursor, hovered, border, cols, self.ticks));
        }
        let blank = format!("{border}│{RESET}{}{border}│{RESET}", " ".repeat(cols.saturating_sub(2)));
        out.resize(rows.saturating_sub(1).max(1), blank);
        if rows >= 2 {
            out.push(render_footer(border, cols));
        }
        out.truncate(rows);
        out
    }

    fn inbox_body(&self) -> usize {
        self.height.saturating_sub(3)
    }

    fn clamp_inbox_scroll(&mut self) {
        let max = self.inbox_rows.len().saturating_sub(self.inbox_body());
        self.inbox_scroll = self.inbox_scroll.min(max);
    }

    fn ensure_inbox_cursor_visible(&mut self, rows: usize) {
        let body = rows.saturating_sub(2);
        self.clamp_inbox_scroll();
        let Some(pos) = self.inbox_rows.iter().position(|&i| i == self.cursor) else { return };
        if !self.focused {
            return;
        }
        if pos < self.inbox_scroll {
            self.inbox_scroll = pos;
        } else if body > 0 && pos >= self.inbox_scroll + body {
            self.inbox_scroll = pos + 1 - body;
        }
    }

    fn ensure_cursor_visible(&mut self, rows: usize) {
        let Some(line_idx) = self
            .lines
            .iter()
            .position(|l| matches!(l, Line::Item(i) if *i == self.cursor))
        else {
            return;
        };
        if line_idx < self.scroll {
            self.scroll = line_idx.saturating_sub(1);
        } else if rows > 0 && line_idx >= self.scroll + rows {
            self.scroll = line_idx + 1 - rows;
        }
    }

    /// Walks the sidebar order, so the last tab of one session leads into the next session.
    fn step(&mut self, focused_tab: usize, delta: isize) {
        let Some(here) = self
            .rows
            .iter()
            .position(|r| r.is_current_session && r.tab_position == focused_tab)
        else {
            return;
        };
        let len = self.rows.len() as isize;
        let target = (here as isize + delta).rem_euclid(len) as usize;
        let target = if delta > 0 && self.rows[target].session != self.rows[here].session {
            // Entering another session: land on its first tab.
            self.rows.iter().position(|r| r.session == self.rows[target].session).unwrap_or(target)
        } else {
            target
        };
        self.activate(target);
    }

    fn activate(&self, i: usize) {
        let Some(row) = self.rows.get(i) else { return };
        if row.is_current_session {
            switch_tab_to(row.tab_position as u32 + 1);
        } else {
            switch_session_with_focus(&row.session, Some(row.tab_position), None);
        }
    }

    fn handle_key(&mut self, key: KeyWithModifier) -> bool {
        if !key.has_no_modifiers() {
            return false;
        }
        match key.bare_key {
            BareKey::Down | BareKey::Char('j') if self.inbox => {
                let pos = self.inbox_rows.iter().position(|&i| i == self.cursor);
                let next = pos.map_or(0, |p| (p + 1).min(self.inbox_rows.len().saturating_sub(1)));
                if let Some(&i) = self.inbox_rows.get(next) {
                    self.cursor = i;
                }
            }
            BareKey::Up | BareKey::Char('k') if self.inbox => {
                let pos = self.inbox_rows.iter().position(|&i| i == self.cursor);
                if let Some(&i) = self.inbox_rows.get(pos.map_or(0, |p| p.saturating_sub(1))) {
                    self.cursor = i;
                }
            }
            BareKey::Down | BareKey::Char('j') => {
                if self.cursor + 1 < self.rows.len() {
                    self.cursor += 1;
                }
            }
            BareKey::Up | BareKey::Char('k') => self.cursor = self.cursor.saturating_sub(1),
            BareKey::Enter => {
                self.activate(self.cursor);
                focus_previous_pane();
            }
            BareKey::Esc => focus_previous_pane(),
            BareKey::Char('x') => {
                if let Some(row) = self.rows.get(self.cursor) {
                    if row.is_current_session {
                        close_tab_with_index(row.tab_position);
                    } else {
                        let _ = kill_sessions(&[row.session.clone()]);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn is_lock_button(&self, line: isize, col: usize) -> bool {
        self.height > 0 && line == self.height as isize - 1 && (4..7).contains(&col)
    }

    fn is_palette_button(&self, line: isize, col: usize) -> bool {
        self.height > 0 && line == self.height as isize - 1 && col < 2
    }

    fn is_floating_button(&self, line: isize, col: usize) -> bool {
        self.height > 0 && line == self.height as isize - 1 && (2..4).contains(&col)
    }

    fn is_inbox_button(&self, line: isize, col: usize) -> bool {
        self.height > 0 && line == self.height as isize - 1 && (6..9).contains(&col)
    }

    fn item_at(&self, line: isize) -> Option<usize> {
        if self.height > 0 && line >= self.height as isize - 1 {
            return None;
        }
        if self.inbox {
            // Line 0 is the box's top edge, and the line above the buttons its bottom edge.
            if line < 1 || line as usize > self.inbox_body() {
                return None;
            }
            return self.inbox_rows.get(self.inbox_scroll + line as usize - 1).copied();
        }
        match self.lines.get(self.scroll + line.max(0) as usize) {
            Some(Line::Item(i)) => Some(*i),
            _ => None,
        }
    }

    fn close_row(&mut self, i: usize) {
        let Some(row) = self.rows.get(i).cloned() else { return };
        if row.is_current_session {
            self.close_tab(row.tab_position);
        } else {
            let id = row.tab_id.to_string();
            run_command(&["sh", "-c", CLOSE_TAB_SCRIPT, "sh", &row.session, &id], BTreeMap::new());
        }
    }

    fn handle_mouse(&mut self, mouse: Mouse) -> bool {
        if self.hotkeys.is_some() {
            return false;
        }
        match mouse {
            Mouse::Hover(line, col) => {
                let palette = self.is_palette_button(line, col);
                let floating = self.is_floating_button(line, col);
                let lock = self.is_lock_button(line, col);
                let inbox = self.is_inbox_button(line, col);
                let hovered = if palette || floating || lock || inbox { None } else { self.item_at(line) };
                let changed = hovered != self.hovered
                    || palette != self.palette_hovered
                    || floating != self.floating_hovered
                    || lock != self.lock_hovered
                    || inbox != self.inbox_hovered;
                self.hovered = hovered;
                self.palette_hovered = palette;
                self.floating_hovered = floating;
                self.lock_hovered = lock;
                self.inbox_hovered = inbox;
                changed
            }
            Mouse::LeftClick(line, col) if self.is_inbox_button(line, col) => {
                self.inbox = !self.inbox;
                self.inbox_scroll = 0;
                self.hovered = None;
                true
            }
            Mouse::LeftClick(line, col) if self.is_lock_button(line, col) => {
                let mode = if self.locked { InputMode::Normal } else { InputMode::Locked };
                switch_to_input_mode(&mode);
                true
            }
            Mouse::LeftClick(line, col) if self.is_floating_button(line, col) => {
                let session = self.session_name.clone().unwrap_or_default();
                run_command(&["sh", "-c", NEW_FLOATING_SCRIPT, "sh", &session], BTreeMap::new());
                true
            }
            Mouse::LeftClick(line, col) if self.is_palette_button(line, col) => {
                let session = self.session_name.clone().unwrap_or_default();
                run_command(&["sh", "-c", OPEN_PALETTE_SCRIPT, "sh", &session], BTreeMap::new());
                true
            }
            Mouse::LeftClick(line, col) => {
                if let Some(i) = self.item_at(line) {
                    // The close button sits just inside the right border.
                    if col + 4 >= self.cols && col + 1 < self.cols {
                        self.close_row(i);
                        self.hovered = None;
                        return true;
                    }
                    // Hand focus back to this tab's terminal before switching away.
                    focus_previous_pane();
                    self.focused = false;
                    self.cursor = i;
                    self.activate(i);
                    return true;
                }
                false
            }
            Mouse::ScrollUp(_) if self.inbox => {
                self.inbox_scroll = self.inbox_scroll.saturating_sub(1);
                true
            }
            Mouse::ScrollDown(_) if self.inbox => {
                self.inbox_scroll += 1;
                self.clamp_inbox_scroll();
                true
            }
            Mouse::ScrollUp(_) => {
                self.scroll = self.scroll.saturating_sub(1);
                true
            }
            Mouse::ScrollDown(_) => {
                if self.scroll + 1 < self.lines.len() {
                    self.scroll += 1;
                }
                true
            }
            _ => false,
        }
    }
}

/// Rex labels a tab by what's running in it rather than by the tab name.
/// The pane's foreground process, for programs like lazygit that never set a pane title.
/// Shells are skipped so their more informative titles still win.
fn running_command(pane: &PaneInfo, current_session: bool) -> Option<String> {
    if !current_session {
        return None;
    }
    let args = get_pane_running_command(PaneId::Terminal(pane.id)).ok()?;
    let first = args.first()?;
    let program = first.rsplit('/').next().unwrap_or(first).trim_start_matches('-');
    if program.is_empty() || matches!(program, "zsh" | "fish" | "bash" | "sh" | "nu") {
        return None;
    }
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    Some(format!("{program} {}", rest.join(" ")))
}

/// Returns (program for the icon, label, detail).
fn tab_label(tab: &TabInfo, panes: Option<&Vec<PaneInfo>>, current_session: bool) -> (String, String, String) {
    let pane = panes.and_then(|panes| {
        let candidates: Vec<&PaneInfo> = panes
            .iter()
            .filter(|p| !p.is_plugin && p.is_selectable && !p.is_suppressed)
            .collect();
        candidates
            .iter()
            .find(|p| p.is_focused && !p.is_floating)
            .or_else(|| candidates.iter().find(|p| !p.is_floating))
            .copied()
    });

    let user_named_tab = !tab.name.starts_with("Tab #");
    // opencode started from a shell in a background session: only its title says what it is.
    if let Some(title) = pane.and_then(|p| p.title.trim().strip_prefix("OC | ")) {
        let detail = if user_named_tab && !tab.name.eq_ignore_ascii_case(title) { tab.name.clone() } else { String::new() };
        return ("opencode".to_string(), title.to_string(), detail);
    }
    let command = pane.and_then(|p| {
        running_command(p, current_session).or_else(|| p.terminal_command.clone().filter(|c| !c.is_empty()))
    });
    let source = match (pane, &command) {
        (_, Some(c)) => c.clone(),
        (Some(p), None) => p.title.clone(),
        (None, None) => tab.name.clone(),
    };
    let source = source.trim();
    let (first, rest) = source.split_once(char::is_whitespace).unwrap_or((source, ""));
    let first = first.strip_suffix(':').unwrap_or(first);
    let program = first.rsplit('/').next().unwrap_or(first).to_string();

    if program.is_empty() || program.starts_with("Pane #") {
        return (String::new(), tab.name.clone(), String::new());
    }
    // A title the program set itself (e.g. opencode's session name) replaces the program name.
    let title = pane
        .filter(|_| command.is_some())
        .map(|p| {
            let t = p.title.trim();
            t.strip_prefix("OC | ").unwrap_or(t)
        })
        .filter(|t| program_title(t, source, &program));
    let label = title.map(str::to_string).unwrap_or_else(|| program.clone());
    let detail = if user_named_tab && !tab.name.eq_ignore_ascii_case(&label) && !tab.name.eq_ignore_ascii_case(&program) {
        tab.name.clone()
    } else if title.is_some() {
        String::new()
    } else {
        rest.trim().to_string()
    };
    (program, label, detail)
}

fn program_title(title: &str, command: &str, program: &str) -> bool {
    !title.is_empty()
        && !title.starts_with("Pane #")
        && !title.starts_with('~')
        && !title.starts_with('/')
        && title != command
        && !title.eq_ignore_ascii_case(program)
        && !title.starts_with(&format!("{program} "))
}

/// (glyph, chip background, glyph foreground) using 256-colour indices.
fn icon_for(program: &str) -> (&'static str, u8, u8) {
    match program {
        "nvim" | "vim" | "vi" => ("\u{e6ae}", 32, 231),
        "hx" | "helix" => ("\u{f11c}", 97, 231),
        "lazygit" => ("\u{f02a2}", 71, 231),
        "git" | "tig" | "chezmoi" => ("\u{f440}", 71, 231),
        "opencode" => ("\u{f167a}", 166, 231),
        "claude" => ("\u{f0a1e}", 173, 231),
        "pnpm" | "npm" | "node" | "npx" | "yarn" | "bun" | "next" => ("\u{e71e}", 214, 16),
        "php" | "composer" | "artisan" => ("\u{e608}", 61, 231),
        "ruby" | "irb" | "rails" | "bundle" | "rake" => ("\u{e605}", 124, 231),
        "lua" | "luajit" => ("\u{e620}", 19, 231),
        "dotnet" => ("\u{e77f}", 55, 231),
        "python" | "python3" | "ipython" | "uv" | "pip" => ("\u{e606}", 25, 231),
        "go" => ("\u{e627}", 38, 16),
        "cargo" | "rustc" => ("\u{e68b}", 130, 231),
        "nu" => ("\u{f489}", 30, 231),
        "zsh" | "fish" | "bash" | "sh" => ("\u{f489}", 29, 231),
        "ssh" | "mosh" => ("\u{f0318}", 60, 231),
        "docker" | "lazydocker" => ("\u{f0868}", 33, 231),
        "kubectl" | "k9s" => ("\u{f10fe}", 26, 231),
        "htop" | "btop" | "top" => ("\u{f0128}", 160, 231),
        _ => ("\u{f489}", 0, 250),
    }
}

/// The opencode busy flag covers sessions started before zellij's attention tracking noticed them.
fn tab_status(tab: &TabInfo, opencode_busy: bool) -> AttentionStatus {
    let status = if tab.attention.muted { AttentionStatus::Idle } else { tab.attention.status };
    match status {
        s if opencode_busy && s < AttentionStatus::Working => AttentionStatus::Working,
        // The tab you're looking at doesn't need to tell you it has new output.
        AttentionStatus::NewOutput | AttentionStatus::Quiet if tab.active => AttentionStatus::Idle,
        s => s,
    }
}

/// Rex-style badge drawn at the right edge of a row: (text, colour).
fn badge(status: AttentionStatus, ticks: u32) -> Option<(&'static str, &'static str)> {
    match status {
        AttentionStatus::Working => Some((SPINNER[ticks as usize % SPINNER.len()], "\u{1b}[38;5;75m")),
        AttentionStatus::NeedsYou => Some(("\u{f128}", "\u{1b}[38;5;214m")),
        AttentionStatus::Failed => Some(("\u{f06c9}", "\u{1b}[38;5;203m")),
        AttentionStatus::Done => Some(("\u{f0e1e}", "\u{1b}[38;5;114m")),
        AttentionStatus::NewOutput => Some(("•", "\u{1b}[38;5;245m")),
        AttentionStatus::Quiet | AttentionStatus::Idle => None,
    }
}

fn fg_escape(colour: PaletteColor) -> String {
    match colour {
        PaletteColor::Rgb((r, g, b)) => format!("\u{1b}[38;2;{r};{g};{b}m"),
        PaletteColor::EightBit(n) => format!("\u{1b}[38;5;{n}m"),
    }
}

/// "╭ name ─────── ✓ ╮": the session name and badge sit in the top edge like a pane title.
/// The current mode's hotkeys as (keys, label), leaving out bindings shared with Normal
/// mode and plain mode switches.
fn mode_hotkeys(mode: &ModeInfo) -> Option<(InputMode, Vec<(String, String)>)> {
    if matches!(mode.mode, InputMode::Normal | InputMode::Locked) {
        return None;
    }
    let binds_for = |m: InputMode| mode.keybinds.iter().find(|(k, _)| *k == m).map(|(_, b)| b);
    let normal = binds_for(InputMode::Normal);
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (key, actions) in binds_for(mode.mode).into_iter().flatten() {
        if normal.is_some_and(|n| n.iter().any(|(k, a)| k == key && a == actions)) {
            continue;
        }
        let Some(label) = actions_label(actions) else { continue };
        let key = key.to_string();
        match grouped.iter_mut().find(|(l, _)| *l == label) {
            Some((_, keys)) => keys.push(key),
            None => grouped.push((label, vec![key])),
        }
    }
    grouped.sort_by(|a, b| a.0.cmp(&b.0));
    let hotkeys = grouped
        .into_iter()
        .map(|(label, mut keys)| {
            keys.sort_by_key(|k| (k.chars().count(), k.clone()));
            (keys.join("/"), label)
        })
        .collect();
    Some((mode.mode, hotkeys))
}

fn actions_label(actions: &[Action]) -> Option<String> {
    let dir = |d: &Direction| format!("{d:?}").to_lowercase();
    let opt_dir = |d: &Option<Direction>| d.as_ref().map(|d| format!(" {}", dir(d))).unwrap_or_default();
    let action = actions.iter().find(|a| !matches!(a, Action::SwitchToMode { .. }));
    let Some(action) = action else {
        return None;
    };
    Some(match action {
        Action::Resize { resize, direction } => {
            let verb = if matches!(resize, Resize::Increase) { "Grow" } else { "Shrink" };
            format!("{verb}{}", opt_dir(direction))
        }
        Action::MoveFocus { direction } | Action::MoveFocusOrTab { direction } => format!("Focus {}", dir(direction)),
        Action::MovePane { direction } => format!("Move pane{}", opt_dir(direction)),
        Action::MoveTab { direction } => format!("Move tab {}", dir(direction)),
        Action::NewPane { direction, .. } => format!("New pane{}", opt_dir(direction)),
        Action::GoToTab { index } => format!("Tab {index}"),
        Action::GoToNextTab => "Next tab".into(),
        Action::GoToPreviousTab => "Previous tab".into(),
        Action::TabNameInput { .. } => "Rename tab".into(),
        Action::PaneNameInput { .. } => "Rename pane".into(),
        Action::SessionNameInput { .. } => "Rename session".into(),
        Action::CloseFocus => "Close pane".into(),
        Action::ToggleFocusFullscreen => "Fullscreen".into(),
        Action::TogglePaneEmbedOrFloating => "Float/embed pane".into(),
        Action::ToggleFloatingPanes => "Toggle floating".into(),
        Action::ToggleActiveSyncTab => "Sync tab input".into(),
        Action::LaunchOrFocusPlugin { plugin, .. } => {
            let url = plugin.location_string();
            let name = url.rsplit(['/', ':']).next().unwrap_or(&url);
            name.trim_end_matches(".wasm").to_string()
        }
        other => {
            let debug = format!("{other:?}");
            let name: String = debug.chars().take_while(|c| c.is_alphanumeric()).collect();
            humanise(&name)
        }
    })
}

/// `GoToNextTab` → "Go to next tab".
fn humanise(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(c.to_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn render_hotkeys(mode: InputMode, hotkeys: &[(String, String)], border: &str, rows: usize, cols: usize) -> String {
    let width = hotkeys.iter().map(|(k, _)| k.chars().count()).max().unwrap_or(0);
    let title = humanise(&format!("{mode:?}"));
    let mut out = vec![render_header(&title, true, AttentionStatus::Idle, 0, border, cols, 0)];
    // Leave room for the footer.
    for (keys, label) in hotkeys.iter().take(rows.saturating_sub(2)) {
        // │ + space + keys + 2 spaces + label + padding + │
        let inner = cols.saturating_sub(2);
        let keys = truncate(&format!("{keys:<width$}"), inner.saturating_sub(1));
        let label = truncate(label, inner.saturating_sub(keys.chars().count() + 3));
        let pad = " ".repeat(inner.saturating_sub(keys.chars().count() + label.chars().count() + 3));
        out.push(format!(
            "{border}│{RESET} \u{1b}[1m{keys}{RESET}  \u{1b}[2m{label}{RESET}{pad}{border}│{RESET}"
        ));
    }
    out.push(render_footer(border, cols));
    out.resize(rows, String::new());
    out.truncate(rows);
    out.join("\n")
}

fn render_header(
    name: &str,
    current: bool,
    status: AttentionStatus,
    ready: usize,
    border: &str,
    cols: usize,
    ticks: u32,
) -> String {
    let style = if current { "\u{1b}[1;38;5;250m" } else { "\u{1b}[38;5;249m" };
    let badge = badge(status, ticks);
    let count = if ready > 0 { format!("[{ready}]") } else { String::new() };
    // ╭ + space + name + space ... [space + count] [space + badge] + space + ╮
    let count_len = if count.is_empty() { 0 } else { count.chars().count() + 1 };
    let fixed = 4 + count_len + if badge.is_some() { 3 } else if count_len > 0 { 1 } else { 0 };
    let name = truncate(name, cols.saturating_sub(fixed + 1));
    let dashes = cols.saturating_sub(fixed + name.chars().count());
    let badge = match badge {
        Some((mark, colour)) => format!(" {colour}{mark}{border} "),
        None => String::new(),
    };
    let count = if count.is_empty() { count } else { format!(" {READY_FG}{count}{border}") };
    // Without a badge the count needs its own trailing space before the corner.
    let badge = if badge.is_empty() && !count.is_empty() { " ".to_string() } else { badge };
    format!(
        "{border}╭ {style}{name}{RESET}{border} {}{count}{badge}╮{RESET}",
        "─".repeat(dashes)
    )
}

fn render_footer(border: &str, cols: usize) -> String {
    format!("{border}╰{}╯{RESET}", "─".repeat(cols.saturating_sub(2)))
}

fn render_item(row: &Row, under_cursor: bool, hovered: bool, border: &str, cols: usize, ticks: u32) -> String {
    let inner = render_item_inner(row, under_cursor, hovered, cols.saturating_sub(2), ticks);
    format!("{border}│{RESET}{inner}{border}│{RESET}")
}

fn render_item_inner(row: &Row, under_cursor: bool, hovered: bool, cols: usize, ticks: u32) -> String {
    let (glyph, chip_bg, chip_fg) = icon_for(&row.program);
    let highlighted = row.is_current_session && row.is_active_tab;
    // Matches lazygit's darkstar selectedLineBgColor.
    let row_bg = if highlighted {
        "\u{1b}[48;2;0;43;54m"
    } else if under_cursor {
        "\u{1b}[48;2;10;32;38m"
    } else {
        "\u{1b}[49m"
    };
    let glyph_fg = if chip_bg == 0 { chip_fg } else { chip_bg };
    // A working tab's spinner replaces its icon rather than sitting at the right edge.
    let working = row.status == AttentionStatus::Working;
    let glyph = if working { SPINNER[ticks as usize % SPINNER.len()] } else { glyph };
    let chip = format!("{row_bg}\u{1b}[38;5;{glyph_fg}m {glyph} ");
    let detail_fg = "\u{1b}[38;5;247m";
    let label_fg = if row.ready {
        READY_FG
    } else if under_cursor || highlighted {
        "\u{1b}[1;38;5;255m"
    } else {
        "\u{1b}[38;5;250m"
    };
    let badge = if working { None } else { badge(row.status, ticks) };

    // " G  label detail   ✓  " — chip is 3 cells wide so the glyph lines up with the
    // session name, then 1 gap, and the badge takes 3 cells on the right when present.
    let used = 3 + 1 + if badge.is_some() { 3 } else { 0 } + if hovered { 2 } else { 0 };
    let avail = cols.saturating_sub(used + 1);
    let label = truncate(&row.label, avail);
    let label_len = label.chars().count();
    let detail_room = avail.saturating_sub(label_len + 1);
    let detail = if row.detail.is_empty() || detail_room < 3 {
        String::new()
    } else {
        format!(" {}", truncate(&row.detail, detail_room))
    };
    let text_len = label_len + detail.chars().count();
    let pad = cols.saturating_sub(used + text_len);
    let badge = match badge {
        Some((mark, colour)) => format!("{colour}{mark}{row_bg}  "),
        None => String::new(),
    };
    let close = if hovered { format!("\u{1b}[38;5;203m×{row_bg} ") } else { String::new() };

    format!(
        "{chip}{RESET}{row_bg} {label_fg}{label}\u{1b}[22m{detail_fg}{detail}{}{badge}{close}{RESET}",
        " ".repeat(pad)
    )
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

