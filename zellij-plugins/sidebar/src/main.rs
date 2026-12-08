use std::collections::BTreeMap;
use zellij_tile::prelude::*;

#[path = "../../shared/logical.rs"]
mod logical;
mod palette;

use palette::{Action, Input, Item, Page, Palette, Prompt, ProjectSpec, SessionSpec};

const RESET: &str = "\u{1b}[0m";

#[derive(Clone)]
struct Row {
    project: String,
    tab_position: usize,
    tab_id: usize,
    program: String,
    label: String,
    detail: String,
    is_current_project: bool,
    is_active_tab: bool,
    status: AttentionStatus,
    /// The lazygit pane, whose repo's unstaged changes are counted.
    lazygit_pane: Option<u32>,
    /// Unstaged lines (added, removed), new files included.
    diff: Option<(u32, u32)>,
}

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const TICK: f64 = 0.1;
/// Blue, like the working spinner.
const ACTIVE_FG: &str = "\u{1b}[38;5;75m";
/// The view buttons, in the order they sit in the bottom row.
const BUTTONS: [View; 3] = [View::List, View::Inbox, View::Palette];

/// A button in the bottom row: a view, or a step to the previous or next session.
#[derive(PartialEq, Clone, Copy)]
enum Button {
    View(View),
    PrevSession,
    NextSession,
}

/// Lists live sessions, one name per line. Zellij.app's environment may not have Homebrew on PATH.
/// Zellij's SessionUpdate event only ever includes the current session, so ask the CLI.
/// The first line is the session the command ran from, which the navigator can't otherwise tell.
const LIST_SESSIONS_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; printf '%s\n' "$ZELLIJ_SESSION_NAME"; zellij list-sessions --short --no-formatting"#;
/// Kills a session once its client has had a moment to switch away.
/// Prints "added removed" for the repo at $1's unstaged changes, counting untracked text files as added.
const DIFF_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:/usr/bin:/bin:$PATH"; cd "$1" 2>/dev/null || exit 0
{ git diff --numstat 2>/dev/null | awk '$1 != "-" { print $1, $2 }'
  git ls-files -z --others --exclude-standard 2>/dev/null | xargs -0 grep -cIh '' 2>/dev/null | awk '{ print $1, 0 }'
} | awk '{ a += $1; d += $2 } END { print a + 0, d + 0 }'"#;
/// Timer ticks between diff refreshes.
const DIFF_EVERY: u32 = 30;
const KILL_SESSION_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; (sleep 1; zellij kill-session "$1") >/dev/null 2>&1 &"#;

#[derive(Default, PartialEq, Clone, Copy)]
enum View {
    #[default]
    List,
    /// The tabs that need you, from every project, replace the projects.
    Inbox,
    Palette,
}

enum Line {
    Header(String, bool, AttentionStatus),
    Item(usize),
    /// The gap between one project's tabs and the next project's divider.
    Gap,
}

#[derive(Default)]
struct Sidebar {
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
    /// Fills the dashboard tab with just the New Session page, beside the bonsai.
    dashboard: bool,
    ticks: u32,
    /// Foreground escapes for the theme's selected and unselected pane frames.
    frame_selected: String,
    frame_unselected: String,
    /// The last project you were in, which unnamed new tabs join.
    last_project: Option<String>,
    /// Row under the mouse, which shows a close button.
    hovered: Option<usize>,
    /// Header line (index into `lines`) whose new-opencode button is under the mouse.
    hovered_header: Option<usize>,
    cols: usize,
    /// Pane height. The box's last lines hold a divider and the view buttons.
    height: usize,
    view: View,
    /// The button under the mouse.
    hovered_button: Option<Button>,
    /// Live sessions, in the order Zellij reports them.
    sessions: Vec<String>,
    /// Tab IDs waiting to close until we know whether there's another session to go to.
    closing: Vec<usize>,
    /// Rows in the inbox, most urgent first, and how far the box's contents are scrolled.
    inbox_rows: Vec<usize>,
    inbox_scroll: usize,
    palette: Palette,
    /// Projects for the palette's New Project page.
    specs: Vec<ProjectSpec>,
    home: String,
    /// Session templates for the New Session page.
    session_specs: Vec<SessionSpec>,
    /// A session waiting on the list of live sessions before it starts: the name to give
    /// it (none for a random one) and the projects to open, as indices into `specs`.
    pending_session: Option<(Option<String>, Vec<usize>)>,
    /// Unstaged line counts by tab id, for lazygit tabs.
    diff_stats: BTreeMap<usize, (u32, u32)>,
}
/// Same as `zellij action new-pane --floating`. Zellij.app's environment may not have Homebrew on PATH.
/// Frame colours from the last ModeUpdate, shared by every sidebar.
const FRAME_COLOURS: &str = "/cache/frame-colours";
const NEW_FLOATING_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; zellij --session "$1" action new-pane --floating"#;
const DASHBOARD_TAB: &str = r#"layout {
    tab name="Dashboard" {
        pane split_direction="vertical" {
            pane size=30 borderless=true focus=true {
                plugin location="file:~/.config/zellij/plugins/sidebar.wasm" {
                    mode "dashboard"
                }
            }
            pane borderless=true command="sh" {
                args "-c" "exec ~/.local/bin/dashboard-splash"
            }
        }
    }
}"#;

register_plugin!(Sidebar);

impl ZellijPlugin for Sidebar {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        self.plugin_id = get_plugin_ids().plugin_id;
        self.navigator = configuration.get("mode").map(String::as_str) == Some("navigator");
        self.dashboard = configuration.get("mode").map(String::as_str) == Some("dashboard");
        if self.navigator {
            // If MessagePlugin had to launch us as a pane, get out of the way.
            set_selectable(false);
            hide_self();
        }
        // Sidebars in tabs you haven't visited yet get no ModeUpdate, so start from the
        // colours the last one saw instead of drawing nothing.
        if let Ok(saved) = std::fs::read_to_string(FRAME_COLOURS) {
            let mut lines = saved.lines();
            self.frame_selected = lines.next().unwrap_or_default().to_string();
            self.frame_unselected = lines.next().unwrap_or_default().to_string();
        }
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
            // Without it, the navigator's messages to other sidebars are silently dropped.
            PermissionType::MessageAndLaunchOtherPlugins,
        ]);
        subscribe(&[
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
                if self.dashboard {
                    self.open_palette();
                    self.palette.open_page(Page::NewSession);
                }
                set_timeout(TICK);
                true
            }
            Event::Timer(_) => {
                set_timeout(TICK);
                self.ticks = self.ticks.wrapping_add(1);
                if self.ticks % DIFF_EVERY == 0 {
                    self.refresh_diffs();
                }
                self.rows.iter().any(|r| r.status == AttentionStatus::Working)
            }
            Event::ModeUpdate(mode) => {
                let colours = &mode.style.colors;
                let selected = fg_escape(colours.frame_selected.base);
                let unselected = colours.frame_unselected.map(|f| fg_escape(f.base)).unwrap_or_default();
                let restyled = selected != self.frame_selected || unselected != self.frame_unselected;
                self.frame_selected = selected;
                self.frame_unselected = unselected;
                if restyled {
                    let _ = std::fs::write(FRAME_COLOURS, format!("{}\n{}", self.frame_selected, self.frame_unselected));
                }
                self.session_name = mode.session_name;
                restyled
            }
            Event::TabUpdate(tabs) => {
                // Zellij sends no mouse-leave event, so a tab switch from the keyboard would
                // otherwise leave the last hovered row showing its close button.
                let active = |tabs: &[TabInfo]| tabs.iter().find(|t| t.active).map(|t| t.position);
                if active(&tabs) != active(&self.current_tabs) {
                    self.clear_hover();
                }
                self.current_tabs = tabs;
                self.claim_new_tabs();
                self.rebuild();
                true
            }
            Event::PaneUpdate(panes) => {
                let own_id = self.plugin_id;
                let was_focused = self.focused;
                // Zellij keeps focus per client, and a detached client's focus can linger on
                // the sidebar. A focused terminal in the same tab means someone is working there.
                self.focused = panes.panes.values().any(|tab| {
                    tab.iter().any(|p| p.is_plugin && p.is_focused && p.id == own_id)
                        && !tab.iter().any(|p| !p.is_plugin && p.is_focused)
                });
                // Like a floating palette, it goes away once you click elsewhere.
                if was_focused && !self.focused && self.view == View::Palette && !self.dashboard {
                    self.view = View::List;
                }
                self.close_tab_if_orphaned(&panes);
                self.current_panes = panes;
                self.rebuild();
                true
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("sessions") => {
                let stdout = String::from_utf8_lossy(&stdout);
                let mut lines = stdout.lines().map(str::trim);
                let own = lines.next().filter(|l| !l.is_empty());
                if self.session_name.is_none() {
                    self.session_name = own.map(str::to_string);
                }
                self.sessions = lines.filter(|l| !l.is_empty()).map(str::to_string).collect();
                match ctx.get("sessions").map(String::as_str) {
                    Some("next") => self.step_session(1),
                    Some("prev") => self.step_session(-1),
                    Some("leave") => self.leave_empty_session(),
                    Some("start") => self.start_pending_session(),
                    _ => {}
                }
                self.view == View::Palette
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("diff") => {
                let Some(tab_id) = ctx.get("diff").and_then(|t| t.parse().ok()) else { return false };
                let stdout = String::from_utf8_lossy(&stdout);
                let mut nums = stdout.split_whitespace().filter_map(|n| n.parse::<u32>().ok());
                let (a, d) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0));
                if self.diff_stats.insert(tab_id, (a, d)) == Some((a, d)) {
                    return false;
                }
                self.rebuild();
                true
            }
            Event::RunCommandResult(_, _, _, ctx) if ctx.contains_key("saved") => {
                load_specs();
                false
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("specs") => {
                (self.home, self.specs, self.session_specs) =
                    palette::parse_specs(&String::from_utf8_lossy(&stdout));
                self.view == View::Palette
            }
            Event::Key(key) if self.view == View::Palette => self.palette_key(key),
            Event::Key(key) => self.handle_key(key),
            Event::Mouse(mouse) => self.handle_mouse(mouse),
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        // The (cached) permission grant lands tens of ms after the first renders. Tab data
        // arrives sooner, so draw as soon as there's something to show.
        // Sidebars in background tabs only get their ModeUpdate once their tab is first
        // focused, so the colours come from FRAME_COLOURS until then. With neither, every
        // project's box would be drawn in the default foreground, which looks like the
        // selected frame.
        if self.navigator || self.frame_selected.is_empty() || (!self.permitted && self.rows.is_empty()) {
            return;
        }
        self.height = rows;
        self.cols = cols;
        let border = if self.focused { self.frame_selected.clone() } else { self.frame_unselected.clone() };
        let body = self.body_rows();
        let inner = cols.saturating_sub(2);
        let blank = format!("{border}│{RESET}{}{border}│{RESET}", " ".repeat(inner));
        let (title, mut out) = match self.view {
            View::Palette => {
                let items = self.palette_items();
                let name = logical::clean(&self.palette.query);
                self.palette.overwrite = match self.palette.prompt {
                    Some(Prompt::SaveProject) => self.specs.iter().any(|s| s.label == name),
                    Some(Prompt::SaveSession) => self.session_specs.iter().any(|s| s.label == name),
                    _ => false,
                };
                (Some(self.palette.title()), self.palette.render(&items, &border, body, cols))
            }
            View::Inbox => {
                self.ensure_inbox_cursor_visible(body);
                (Some("inbox"), self.render_inbox(&border, body, cols))
            }
            View::List => {
                self.ensure_cursor_visible(body);
                let out = self
                    .lines
                    .iter()
                    .skip(self.scroll)
                    .take(body)
                    .enumerate()
                    .map(|(n, line)| match line {
                        Line::Header(name, current, status) => {
                            let button = Some(self.hovered_header == Some(self.scroll + n));
                            render_header(name, *current, *status, button, &border, cols, self.ticks, '├', '┤')
                        }
                        Line::Item(i) => {
                            let under_cursor = self.focused && self.cursor == *i;
                            let hovered = self.hovered == Some(*i);
                            render_item(&self.rows[*i], under_cursor, hovered, &border, cols, self.ticks)
                        }
                        Line::Gap => blank.clone(),
                    })
                    .collect();
                (self.session_name.as_deref(), out)
            }
        };
        out.resize(body, blank);
        let top = match title {
            Some(title) => render_header(title, true, AttentionStatus::Idle, None, &border, cols, 0, '╭', '╮'),
            None => format!("{border}╭{}╮{RESET}", "─".repeat(inner)),
        };
        out.insert(0, top);
        if !self.dashboard {
            out.push(format!("{border}├{}┤{RESET}", "─".repeat(inner)));
            out.push(self.render_buttons(&border, cols));
        }
        out.push(format!("{border}╰{}╯{RESET}", "─".repeat(inner)));
        out.truncate(rows);
        print!("{}", out.join("\n"));
    }

    fn pipe(&mut self, msg: PipeMessage) -> bool {
        // The navigator picks which sidebar opens the palette: the one in the tab you're in.
        if !self.navigator {
            if !self.in_active_tab() {
                return false;
            }
            match msg.name.as_str() {
                "open-palette" if !self.dashboard => {
                    self.open_palette();
                    return true;
                }
                // Only this sidebar knows which session it's in.
                "session-next" => list_sessions("next"),
                "session-prev" => list_sessions("prev"),
                _ => {}
            }
            return false;
        }
        // Otherwise only the single navigator instance acts. With one instance per tab, each
        // would react in turn as the previous one switched tabs, skipping ahead.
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
            "tab-next" => self.step_within(focused_tab, 1),
            "tab-prev" => self.step_within(focused_tab, -1),
            "new-tab" => {
                let project = self.project_for_new_tab();
                logical::new_blank_tab(&project, self.focused_cwd().as_deref());
            }
            "new-opencode" => {
                let project = self.project_for_new_tab();
                logical::new_opencode_tab(&project, self.focused_cwd().as_deref());
            }
            "palette" => self.forward_to_sidebar("open-palette"),
            "session-next" | "session-prev" => self.forward_to_sidebar(&msg.name),
            name => {
                if let Some(n) = name.strip_prefix("goto-").and_then(|n| n.parse::<usize>().ok()) {
                    self.goto(n);
                }
            }
        }
        false
    }
}

impl Sidebar {
    /// Without this, closing the last terminal leaves a tab holding only the sidebar.
    fn close_tab_if_orphaned(&mut self, panes: &PaneManifest) {
        // The tab's own sidebar handles this; the navigator doing it too opens two dashboards.
        if self.navigator || self.dashboard {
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

    /// Closes a tab without letting the last one take the whole window with it. If you're
    /// looking at it, you move to another tab in its project, or to the next project after
    /// its last tab. The last tab of all is swapped for the dashboard.
    fn close_tab(&mut self, tab_position: usize) {
        let Some(i) = self.rows.iter().position(|r| r.tab_position == tab_position) else {
            return close_tab_with_index(tab_position);
        };
        let row = self.rows[i].clone();
        if row.is_active_tab || self.rows.len() == 1 {
            let sibling = self.rows[i + 1..]
                .iter()
                .chain(self.rows[..i].iter().rev())
                .find(|r| r.project == row.project);
            match sibling.or_else(|| self.next_project_first_row(&row.project)) {
                Some(next) => switch_tab_to(next.tab_position as u32 + 1),
                None => {
                    self.closing = vec![row.tab_id];
                    return list_sessions("leave");
                }
            }
        }
        close_tab_with_id(row.tab_id as u64);
    }

    /// Closes every tab in a project, moving you to the next project first if you're in it.
    fn close_project(&mut self, project: &str) {
        let tabs: Vec<&Row> = self.rows.iter().filter(|r| r.project == project).collect();
        if tabs.iter().any(|r| r.is_active_tab) {
            match self.next_project_first_row(project) {
                Some(next) => switch_tab_to(next.tab_position as u32 + 1),
                None => {
                    self.closing = tabs.iter().map(|r| r.tab_id).collect();
                    return list_sessions("leave");
                }
            }
        }
        for r in tabs {
            close_tab_with_id(r.tab_id as u64);
        }
    }

    /// The first tab of the project after this one in sidebar order, wrapping around.
    fn next_project_first_row(&self, project: &str) -> Option<&Row> {
        let start = self.rows.iter().rposition(|r| r.project == project)?;
        let len = self.rows.len();
        let next = (1..len).map(|d| &self.rows[(start + d) % len]).find(|r| r.project != project)?;
        self.rows.iter().find(|r| r.project == next.project)
    }

    /// Keeps every tab named `{project}/{tab_id}`. Tabs Zellij named itself (from
    /// `zellij action new-tab`, say) join the last project you were in, or a new one.
    fn claim_new_tabs(&mut self) {
        if !self.navigator || !self.permitted {
            return;
        }
        if let Some(t) = self.current_tabs.iter().find(|t| t.active && logical::is_prefixed(&t.name)) {
            self.last_project = Some(logical::project_of(&t.name).to_string());
        }
        let mut fresh = None;
        for t in &self.current_tabs {
            let project = if logical::is_default_name(&t.name) {
                match &self.last_project {
                    Some(s) => s.clone(),
                    None => fresh.get_or_insert_with(|| logical::fresh_name(&self.current_tabs)).clone(),
                }
            } else if logical::is_prefixed(&t.name) {
                logical::project_of(&t.name).to_string()
            } else {
                continue;
            };
            let name = logical::full_name(&project, Some(t.tab_id));
            if t.name != name {
                rename_tab_with_id(t.tab_id as u64, name);
            }
        }
    }

    /// The project ⌘T adds to: the one you're in, or a new one from the dashboard.
    fn project_for_new_tab(&self) -> String {
        match self.current_tabs.iter().find(|t| t.active) {
            Some(t) if logical::is_prefixed(&t.name) => logical::project_of(&t.name).to_string(),
            _ => logical::fresh_name(&self.current_tabs),
        }
    }

    /// The working directory of the focused terminal in the tab you're looking at.
    fn focused_cwd(&self) -> Option<String> {
        let position = self.current_tabs.iter().find(|t| t.active)?.position;
        let panes = self.current_panes.panes.get(&position)?;
        let mut terminals = panes.iter().filter(|p| !p.is_plugin);
        let pane = terminals.clone().find(|p| p.is_focused).or_else(|| terminals.next())?;
        get_pane_cwd(PaneId::Terminal(pane.id)).ok().map(|c| c.display().to_string())
    }

    fn rebuild(&mut self) {
        let previous = self.rows.get(self.cursor).map(|r| r.tab_id);
        self.rows.clear();
        self.lines.clear();
        let shown = self.tabs_as_seen_from_here();
        let current = logical::current(&shown).map(str::to_string);
        let mut new_lazygit = false;
        for (project, tabs) in logical::groups(&shown) {
            let is_current = current.as_deref() == Some(project.as_str());
            // Before the first project too, to set it apart from the session title.
            self.lines.push(Line::Gap);
            let header = self.lines.len();
            self.lines.push(Line::Header(project.clone(), is_current, AttentionStatus::Idle));
            let mut project_status = AttentionStatus::Idle;
            for t in tabs {
                let tab_panes = self.current_panes.panes.get(&t.position);
                let (program, label, detail) = tab_label(t, tab_panes);
                let status = match tab_status(t, tab_panes) {
                    // lazygit redraws in the background (auto-refresh, losing focus), which
                    // isn't output worth flagging.
                    AttentionStatus::NewOutput if program == "lazygit" => AttentionStatus::Idle,
                    s => s,
                };
                project_status = project_status.max(status);
                let lazygit_pane = if program == "lazygit" { lazygit_pane(tab_panes) } else { None };
                let diff = lazygit_pane.and(self.diff_stats.get(&t.tab_id).copied());
                if lazygit_pane.is_some() && diff.is_none() {
                    new_lazygit = true;
                }
                self.lines.push(Line::Item(self.rows.len()));
                self.rows.push(Row {
                    project: project.clone(),
                    tab_position: t.position,
                    tab_id: t.tab_id,
                    program,
                    label,
                    detail,
                    is_current_project: is_current,
                    is_active_tab: t.active,
                    status,
                    lazygit_pane,
                    diff,
                });
            }
            // In the current project only the working spinner shows; the other badges are
            // already visible on the tabs themselves.
            let status = match project_status {
                AttentionStatus::Working => AttentionStatus::Working,
                _ if is_current => AttentionStatus::Idle,
                s => s,
            };
            self.lines[header] = Line::Header(project, is_current, status);
        }

        let rank = |r: &Row| match r.status {
            AttentionStatus::NeedsYou => 0,
            AttentionStatus::Failed => 1,
            _ => 2,
        };
        self.inbox_rows = (0..self.rows.len())
            .filter(|&i| {
                let r = &self.rows[i];
                matches!(r.status, AttentionStatus::NeedsYou | AttentionStatus::Failed | AttentionStatus::Done)
            })
            .collect();
        self.inbox_rows.sort_by_key(|&i| rank(&self.rows[i]));
        if new_lazygit {
            self.refresh_diffs();
        }

        let keep = previous.and_then(|p| self.rows.iter().position(|r| r.tab_id == p));
        self.cursor = match keep {
            Some(i) if self.focused => i,
            _ => self
                .rows
                .iter()
                .position(|r| r.is_current_project && r.is_active_tab)
                .unwrap_or(0),
        };
    }

    /// Counts each lazygit tab's unstaged changes. Only the visible sidebar asks, so
    /// background tabs' sidebars don't each run git.
    fn refresh_diffs(&mut self) {
        if self.navigator || self.dashboard || !self.permitted || !self.in_active_tab() {
            return;
        }
        let live: Vec<usize> = self.rows.iter().map(|r| r.tab_id).collect();
        self.diff_stats.retain(|id, _| live.contains(id));
        for row in &self.rows {
            let Some(pane) = row.lazygit_pane else { continue };
            self.diff_stats.entry(row.tab_id).or_insert((0, 0));
            let Ok(cwd) = get_pane_cwd(PaneId::Terminal(pane)) else { continue };
            let cwd = cwd.display().to_string();
            let ctx = BTreeMap::from([("diff".to_string(), row.tab_id.to_string())]);
            run_command(&["sh", "-c", DIFF_SCRIPT, "sh", &cwd], ctx);
        }
    }

    /// The inbox's `body` visible rows, inside the sidebar's box.
    fn render_inbox(&self, border: &str, body: usize, cols: usize) -> Vec<String> {
        let mut out = Vec::new();
        if self.inbox_rows.is_empty() && body > 0 {
            let text = truncate("Nothing needs you", cols.saturating_sub(4));
            let pad = cols.saturating_sub(3 + text.chars().count());
            out.push(format!("{border}│{RESET} \u{1b}[2m{text}{RESET}{}{border}│{RESET}", " ".repeat(pad)));
        }
        for &i in self.inbox_rows.iter().skip(self.inbox_scroll).take(body) {
            // Rows from every project share the box, so say which project each is from.
            let mut row = self.rows[i].clone();
            row.detail = row.project.clone();
            let under_cursor = self.focused && self.cursor == i;
            let hovered = self.hovered == Some(i);
            out.push(render_item(&row, under_cursor, hovered, border, cols, self.ticks));
        }
        out
    }

    /// The bottom row's buttons and the pane columns their glyphs sit in: the session arrows
    /// at either end and the view buttons centred between them.
    fn button_columns(&self) -> Vec<(usize, Button)> {
        let inner = self.cols.saturating_sub(2);
        let views = BUTTONS.len() * 3 - 2;
        let start = 1 + inner.saturating_sub(views) / 2;
        let mut out = vec![(2, Button::PrevSession)];
        out.extend(BUTTONS.iter().enumerate().map(|(n, v)| (start + n * 3, Button::View(*v))));
        out.push((self.cols.saturating_sub(3), Button::NextSession));
        out
    }

    /// The view buttons, with the current view's lit, between the session arrows.
    fn render_buttons(&self, border: &str, cols: usize) -> String {
        let mut row = String::new();
        let mut at = 1;
        for (col, button) in self.button_columns() {
            if col < at || col + 1 >= cols {
                continue;
            }
            let glyph = match button {
                Button::PrevSession => "\u{f0052}",
                Button::NextSession => "\u{f0059}",
                Button::View(View::List) => "\u{f03a}",
                Button::View(View::Inbox) if self.inbox_rows.is_empty() => "\u{f0687}",
                Button::View(View::Inbox) => "\u{f1272}",
                Button::View(View::Palette) => "\u{f0633}",
            };
            let weight = if self.hovered_button == Some(button) { "\u{1b}[1m" } else { "\u{1b}[2m" };
            let colour = if button == Button::View(self.view) { ACTIVE_FG } else { "" };
            row.push_str(&format!("{}{weight}{colour}{glyph}{RESET}", " ".repeat(col - at)));
            at = col + 1;
        }
        let pad = cols.saturating_sub(at + 1);
        format!("{border}│{RESET}{row}{}{border}│{RESET}", " ".repeat(pad))
    }

    /// Switches to the next (or previous) live session, wrapping around.
    fn step_session(&self, delta: isize) {
        let len = self.sessions.len();
        let Some(here) = self.sessions.iter().position(|s| Some(s) == self.session_name.as_ref()) else { return };
        if len < 2 {
            return;
        }
        let next = (here as isize + delta).rem_euclid(len as isize) as usize;
        switch_session(Some(&self.sessions[next]));
    }

    /// The last tabs are going: go to the previous session and kill this one, or if it's the
    /// only session, open the dashboard so closing the tabs doesn't close the window.
    fn leave_empty_session(&mut self) {
        let closing = std::mem::take(&mut self.closing);
        let len = self.sessions.len();
        let here = self.sessions.iter().position(|s| Some(s) == self.session_name.as_ref());
        if let (Some(here), true) = (here, len > 1) {
            let own = self.sessions[here].clone();
            switch_session(Some(&self.sessions[(here + len - 1) % len]));
            run_command(&["sh", "-c", KILL_SESSION_SCRIPT, "sh", &own], BTreeMap::new());
            return;
        }
        new_tabs_with_layout(DASHBOARD_TAB);
        for id in closing {
            close_tab_with_id(id as u64);
        }
    }

    /// Lines between the box's top edge and the divider above the buttons.
    fn body_rows(&self) -> usize {
        self.height.saturating_sub(if self.dashboard { 2 } else { 4 })
    }

    fn clamp_inbox_scroll(&mut self) {
        let max = self.inbox_rows.len().saturating_sub(self.body_rows());
        self.inbox_scroll = self.inbox_scroll.min(max);
    }

    fn ensure_inbox_cursor_visible(&mut self, body: usize) {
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

    /// Walks the sidebar order, so the last tab of one project leads into the next project.
    fn step(&mut self, focused_tab: usize, delta: isize) {
        let Some(here) = self.rows.iter().position(|r| r.tab_position == focused_tab) else {
            return;
        };
        let len = self.rows.len() as isize;
        let target = (here as isize + delta).rem_euclid(len) as usize;
        let target = if delta > 0 && self.rows[target].project != self.rows[here].project {
            // Entering another project: land on its first tab.
            self.rows.iter().position(|r| r.project == self.rows[target].project).unwrap_or(target)
        } else {
            target
        };
        self.activate(target);
    }

    /// Moves through the tabs of the project you're in, wrapping around.
    fn step_within(&mut self, focused_tab: usize, delta: isize) {
        let Some(here) = self.rows.iter().find(|r| r.tab_position == focused_tab) else { return };
        let tabs: Vec<usize> = (0..self.rows.len()).filter(|&i| self.rows[i].project == here.project).collect();
        let Some(pos) = tabs.iter().position(|&i| self.rows[i].tab_position == focused_tab) else { return };
        let target = tabs[(pos as isize + delta).rem_euclid(tabs.len() as isize) as usize];
        self.activate(target);
    }

    /// Goes to the project's `n`th tab, counting from 1.
    fn goto(&mut self, n: usize) {
        let Some(project) = logical::current(&self.current_tabs).map(str::to_string) else { return };
        if let Some(i) = (0..self.rows.len()).filter(|&i| self.rows[i].project == project).nth(n.saturating_sub(1)) {
            self.activate(i);
        }
    }

    fn activate(&self, i: usize) {
        if let Some(row) = self.rows.get(i) {
            switch_tab_to(row.tab_position as u32 + 1);
        }
    }

    fn clear_hover(&mut self) {
        self.hovered = None;
        self.hovered_header = None;
        self.hovered_button = None;
    }

    /// The project header (its index in `lines`, and the project) at a pane line, in the list view.
    fn header_at(&self, line: isize) -> Option<(usize, String)> {
        if self.view != View::List || line < 1 || line as usize > self.body_rows() {
            return None;
        }
        let index = self.scroll + line as usize - 1;
        match self.lines.get(index) {
            Some(Line::Header(name, _, _)) => Some((index, name.clone())),
            _ => None,
        }
    }

    /// The new-opencode button sits 2 cells in from the right border.
    fn on_header_button(&self, col: usize) -> bool {
        col + 4 >= self.cols && col + 1 < self.cols
    }

    /// The directory most of the project's tabs are in, one vote per tab (its focused terminal,
    /// else its first). Ties go to the active tab's directory, then to sidebar order.
    fn project_cwd(&self, project: &str) -> Option<String> {
        let mut votes: Vec<(String, usize, bool)> = Vec::new();
        for row in self.rows.iter().filter(|r| r.project == project) {
            let Some(panes) = self.current_panes.panes.get(&row.tab_position) else { continue };
            let mut terminals = panes.iter().filter(|p| !p.is_plugin && !p.exited);
            let Some(pane) = terminals.clone().find(|p| p.is_focused).or_else(|| terminals.next()) else {
                continue;
            };
            let Ok(cwd) = get_pane_cwd(PaneId::Terminal(pane.id)) else { continue };
            let cwd = cwd.display().to_string();
            match votes.iter_mut().find(|(c, _, _)| *c == cwd) {
                Some(vote) => {
                    vote.1 += 1;
                    vote.2 |= row.is_active_tab;
                }
                None => votes.push((cwd, 1, row.is_active_tab)),
            }
        }
        // max_by_key keeps the last maximum, so walk backwards to let earlier tabs win ties.
        votes.into_iter().rev().max_by_key(|(_, n, active)| (*n, *active)).map(|(cwd, _, _)| cwd)
    }

    /// The position of the tab this sidebar lives in.
    fn own_position(&self) -> Option<usize> {
        let own_id = self.plugin_id;
        self.current_panes
            .panes
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.is_plugin && p.id == own_id))
            .map(|(position, _)| *position)
    }

    /// Whether this sidebar is in the tab you're looking at.
    fn in_active_tab(&self) -> bool {
        let mine = self.own_position();
        mine.is_some() && mine == self.current_tabs.iter().find(|t| t.active).map(|t| t.position)
    }

    /// The tabs, with this sidebar's own tab marked active. A sidebar is only seen while
    /// its tab is active, and Zellij shows its last render on a switch before the
    /// TabUpdate arrives, so drawing it that way already avoids a flash of the old tab.
    fn tabs_as_seen_from_here(&self) -> Vec<TabInfo> {
        let mut tabs = self.current_tabs.clone();
        if let Some(own) = self.own_position() {
            for t in &mut tabs {
                t.active = t.position == own;
            }
        }
        tabs
    }

    /// Passes a message on to the active tab's sidebar. Tabs without one get nothing,
    /// where a keybind's MessagePlugin would launch a stray sidebar.
    fn forward_to_sidebar(&self, name: &str) {
        let Some(position) = self.current_tabs.iter().find(|t| t.active).map(|t| t.position) else {
            return;
        };
        let own_id = self.plugin_id;
        let sidebar = self.current_panes.panes.get(&position).into_iter().flatten().find(|p| {
            p.is_plugin && p.id != own_id && p.plugin_url.as_deref().is_some_and(|u| u.contains("sidebar.wasm"))
        });
        // By id: by URL, Zellij adds `caller_cwd` to the config, which then matches no sidebar.
        if let Some(pane) = sidebar {
            pipe_message_to_plugin(MessageToPlugin::new(name).with_destination_plugin_id(pane.id));
        }
    }

    fn open_palette(&mut self) {
        self.view = View::Palette;
        self.palette = Palette::default();
        self.clear_hover();
        focus_plugin_pane(self.plugin_id, false, false);
        load_specs();
    }

    /// Back to the project list, handing focus back to the terminal before any tab switch.
    fn close_palette(&mut self) {
        if self.dashboard {
            return;
        }
        self.view = View::List;
        focus_previous_pane();
    }

    /// Closes the dashboard's tab, once whatever replaces it has been opened.
    fn close_dashboard(&self) {
        let own_id = self.plugin_id;
        let position = self
            .current_panes
            .panes
            .iter()
            .find(|(_, ps)| ps.iter().any(|p| p.is_plugin && p.id == own_id))
            .map(|(position, _)| *position);
        if let Some(t) = self.current_tabs.iter().find(|t| Some(t.position) == position) {
            close_tab_with_id(t.tab_id as u64);
        }
    }

    /// Esc on the dashboard swaps it for a fresh project, or just closes it if there are others.
    fn dismiss_dashboard(&self) {
        if self.current_tabs.len() <= 1 {
            logical::new_blank_tab(&logical::fresh_name(&self.current_tabs), None);
        }
        self.close_dashboard();
    }

    fn palette_items(&self) -> Vec<Item> {
        let items = match self.palette.page {
            Page::Root => {
                let mut items = vec![
                    Item::new("New Project", "", true, Action::NewProject),
                    Item::new("Switch Project", "", true, Action::ChangeProject),
                    Item::new("Rename Project", "", true, Action::RenameProject),
                    Item::new("New Tab", "⌘T", false, Action::NewTab),
                    Item::new("Close Tab", "⌘W", false, Action::CloseTab),
                    Item::new("New Floating Pane", "⌘P", false, Action::NewFloatingPane),
                    Item::new("Close Project", "", false, Action::CloseProject),
                    Item::new("New Session", "", true, Action::NewSession),
                    Item::new("Open Session", "", true, Action::OpenSession),
                    Item::new("Rename Session", "", true, Action::RenameSession),
                    Item::new("Save Project", "", true, Action::SaveProject),
                    Item::new("Save Session", "", true, Action::SaveSession),
                ];
                if !self.palette.query.is_empty() {
                    items.extend(self.project_items());
                    items.extend(self.rows.iter().map(|r| Item {
                        title: r.label.clone(),
                        detail: r.project.clone(),
                        hint: "tab".into(),
                        submenu: false,
                        action: Action::SwitchTab(r.tab_position),
                    }));
                }
                items
            }
            Page::Projects => self.project_items(),
            Page::Sessions => self
                .sessions
                .iter()
                .map(|s| {
                    let current = if Some(s) == self.session_name.as_ref() { "current" } else { "" };
                    Item::new(s, current, false, Action::SwitchSession(s.clone()))
                })
                .collect(),
            Page::NewProject => {
                let mut items = vec![Item::new("Blank new project", "", false, Action::BlankProject)];
                items.extend(
                    self.specs
                        .iter()
                        .enumerate()
                        .map(|(i, spec)| {
                            let running = if logical::exists(&self.current_tabs, &spec.label) { "●" } else { "" };
                            Item::new(&spec.label, running, false, Action::StartProject(i))
                        }),
                );
                items
            }
            Page::NewSession => {
                // On the dashboard, a blank session is this one with a blank project in it.
                let blank = if self.dashboard { Action::BlankProject } else { Action::BlankSession };
                let mut items = vec![
                    Item::new("Blank session", "", false, blank),
                    Item::new("Custom session", "", true, Action::CustomSession),
                ];
                items.extend(self.session_specs.iter().enumerate().map(|(i, spec)| Item {
                    title: spec.label.clone(),
                    detail: spec.projects.join(", "),
                    hint: String::new(),
                    submenu: false,
                    action: Action::StartSession(i),
                }));
                items
            }
            Page::CustomSession => self
                .specs
                .iter()
                .enumerate()
                .map(|(i, spec)| {
                    let order = self.palette.checked.iter().position(|&c| c == i);
                    let (box_, hint) = match order {
                        Some(n) => ("\u{f0132}", (n + 1).to_string()),
                        None => ("\u{f0131}", String::new()),
                    };
                    Item::new(&format!("{box_} {}", spec.label), &hint, false, Action::ToggleProject(i))
                })
                .collect(),
        };
        self.palette.filter(items)
    }

    fn project_items(&self) -> Vec<Item> {
        let current = logical::current(&self.current_tabs);
        logical::groups(&self.current_tabs)
            .into_iter()
            .map(|(name, tabs)| Item {
                detail: format!(
                    "{} tab{}{}",
                    tabs.len(),
                    if tabs.len() == 1 { "" } else { "s" },
                    if current == Some(name.as_str()) { " · current" } else { "" }
                ),
                title: name.clone(),
                hint: String::new(),
                submenu: false,
                action: Action::SwitchProject(name),
            })
            .collect()
    }

    fn run_palette(&mut self, action: Action) {
        match action {
            Action::ChangeProject => return self.palette.open_page(Page::Projects),
            Action::NewProject => return self.palette.open_page(Page::NewProject),
            Action::NewSession => {
                // For the names already taken, ready for picking a template.
                list_sessions("list");
                return self.palette.open_page(Page::NewSession);
            }
            Action::CustomSession => return self.palette.open_page(Page::CustomSession),
            Action::ToggleProject(i) => return self.palette.toggle(i),
            Action::StartSession(i) => {
                let Some(spec) = self.session_specs.get(i) else { return };
                let projects = spec
                    .projects
                    .iter()
                    .filter_map(|name| self.specs.iter().position(|s| &s.label == name))
                    .collect();
                return self.start_session(Some(spec.label.clone()), projects);
            }
            Action::RenameProject => {
                let current = logical::current(&self.current_tabs).unwrap_or_default().to_string();
                return self.palette.open_prompt(Prompt::RenameProject, current);
            }
            Action::OpenSession => {
                list_sessions("list");
                return self.palette.open_page(Page::Sessions);
            }
            Action::RenameSession => {
                let current = self.session_name.clone().unwrap_or_default();
                return self.palette.open_prompt(Prompt::RenameSession, current);
            }
            Action::SaveProject => {
                let current = logical::current(&self.current_tabs).unwrap_or_default().to_string();
                return self.palette.open_prompt(Prompt::SaveProject, current);
            }
            Action::SaveSession => {
                let name = template_name(self.session_name.as_deref().unwrap_or_default());
                return self.palette.open_prompt(Prompt::SaveSession, name);
            }
            _ => {}
        }
        self.close_palette();
        let active = self.current_tabs.iter().find(|t| t.active).map(|t| t.position);
        match action {
            Action::CloseProject => {
                if let Some(project) = logical::current(&self.current_tabs).map(str::to_string) {
                    self.close_project(&project);
                }
            }
            Action::BlankSession => switch_session(None),
            Action::SwitchSession(name) => {
                if self.session_name.as_deref() != Some(name.as_str()) {
                    switch_session(Some(&name));
                }
            }
            Action::BlankProject => {
                logical::new_blank_tab(&logical::fresh_name(&self.current_tabs), None);
            }
            Action::StartProject(i) => {
                if let Some(spec) = self.specs.get(i) {
                    logical::open_project(&self.current_tabs, &spec.label, &spec.tabs, &spec.cwd);
                }
            }
            _ if self.dashboard => {}
            Action::NewTab => {
                let project = self.project_for_new_tab();
                logical::new_blank_tab(&project, self.focused_cwd().as_deref());
            }
            // close_tab keeps the last tab from closing the window.
            Action::CloseTab => {
                if let Some(position) = active {
                    self.close_tab(position);
                }
            }
            Action::SwitchProject(name) => {
                if logical::current(&self.current_tabs) != Some(name.as_str()) {
                    logical::switch_to(&self.current_tabs, &name);
                }
            }
            Action::NewFloatingPane => {
                let session = self.session_name.clone().unwrap_or_default();
                run_command(&["sh", "-c", NEW_FLOATING_SCRIPT, "sh", &session], BTreeMap::new());
            }
            Action::SwitchTab(position) => switch_tab_to(position as u32 + 1),
            Action::ChangeProject
            | Action::NewProject
            | Action::NewSession
            | Action::CustomSession
            | Action::ToggleProject(_)
            | Action::StartSession(_)
            | Action::RenameProject
            | Action::OpenSession
            | Action::SaveProject
            | Action::SaveSession
            | Action::RenameSession => {}
        }
        if self.dashboard {
            self.close_dashboard();
        }
    }

    /// Asks for the live sessions, so the name can be made unique, then starts the session.
    fn start_session(&mut self, name: Option<String>, projects: Vec<usize>) {
        if projects.is_empty() {
            return;
        }
        self.pending_session = Some((name, projects));
        list_sessions("start");
        self.close_palette();
    }

    /// Opens the pending session's projects in one layout. The dashboard is an empty
    /// session already, so it fills itself and takes the name rather than leaving itself
    /// behind; anywhere else a new session is created and switched to.
    fn start_pending_session(&mut self) {
        let Some((name, projects)) = self.pending_session.take() else { return };
        let parts: Vec<(&[kdl::KdlNode], &str, &str)> = projects
            .iter()
            .filter_map(|&i| self.specs.get(i))
            .map(|s| (s.tabs.as_slice(), s.label.as_str(), s.cwd.as_str()))
            .collect();
        let layout = logical::session_layout(&parts);
        let name = name.map(|n| logical::unique_session_name(&n, &self.sessions));
        if self.dashboard {
            new_tabs_with_layout(&layout);
            if let Some(name) = name {
                rename_session(&name);
                self.session_name = Some(name);
            }
            self.close_dashboard();
        } else {
            switch_session_with_layout(name.as_deref(), LayoutInfo::Stringified(layout), None);
        }
    }

    /// Saves a running project's tabs, as they are now, to projects/{name}.kdl.
    fn save_project(&self, project: &str, name: &str) {
        let cwd = self.project_cwd(project).unwrap_or_else(|| self.home.clone());
        let known = self.specs.iter().find(|s| s.label == name).map(|s| logical::spec_commands(&s.tabs)).unwrap_or_default();
        let tabs: Vec<kdl::KdlNode> = self
            .rows
            .iter()
            .filter(|r| r.project == project)
            .filter_map(|r| {
                let (dump, _) = dump_session_layout_for_tab(r.tab_position).ok()?;
                logical::saved_tab(&dump, &cwd, r.is_active_tab, &known)
            })
            .collect();
        if tabs.is_empty() {
            return;
        }
        let shown = match cwd.strip_prefix(&self.home) {
            Some(rest) if !self.home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
            _ => cwd.clone(),
        };
        write_config(&format!("projects/{name}.kdl"), &logical::project_file(&shown, &tabs));
    }

    fn save_project_prompt(&mut self) {
        let name = logical::clean(&self.palette.query);
        let Some(project) = logical::current(&self.current_tabs).map(str::to_string) else { return };
        if name.is_empty() || !logical::exists(&self.current_tabs, &project) {
            return;
        }
        self.save_project(&project, &name);
        self.close_palette();
    }

    /// Saves the session's projects, in sidebar order, as a template. Projects without a
    /// file of their own are saved too, so the template opens them all; existing project
    /// files are left as they are.
    fn save_session_prompt(&mut self) {
        let name = logical::clean(&self.palette.query);
        if name.is_empty() {
            return;
        }
        let projects: Vec<String> = logical::groups(&self.current_tabs)
            .into_iter()
            .map(|(p, _)| p)
            .filter(|p| logical::exists(&self.current_tabs, p))
            .collect();
        if projects.is_empty() {
            return;
        }
        for p in projects.iter().filter(|p| !self.specs.iter().any(|s| &s.label == *p)) {
            self.save_project(p, p);
        }
        write_config(&format!("sessions/{name}.kdl"), &logical::session_file(&projects));
        self.close_palette();
    }

    fn rename_project(&mut self) {
        let value = logical::clean(self.palette.query.trim());
        let Some(current) = logical::current(&self.current_tabs).map(str::to_string) else { return };
        if value.is_empty() || (value != current && logical::exists(&self.current_tabs, &value)) {
            return;
        }
        for t in self.current_tabs.iter().filter(|t| logical::project_of(&t.name) == current) {
            rename_tab_with_id(t.tab_id as u64, logical::full_name(&value, Some(t.tab_id)));
        }
        self.close_palette();
    }

    fn rename_session(&mut self) {
        let value = self.palette.query.trim().to_string();
        let taken = self.session_name.as_ref() != Some(&value) && self.sessions.contains(&value);
        if value.is_empty() || taken {
            return;
        }
        if self.session_name.as_deref() != Some(value.as_str()) {
            rename_session(&value);
            self.session_name = Some(value);
        }
        self.close_palette();
    }

    fn palette_back(&mut self) {
        if self.palette.page == Page::CustomSession && self.palette.query.is_empty() {
            self.palette.open_page(Page::NewSession);
        } else if self.dashboard {
            if self.palette.query.is_empty() {
                self.dismiss_dashboard();
            } else {
                self.palette.query.clear();
                self.palette.selected = 0;
            }
        } else if self.palette.prompt.is_some() {
            self.palette.prompt = None;
            self.palette.query.clear();
        } else if self.palette.page != Page::Root {
            self.palette.open_page(Page::Root);
        } else {
            self.close_palette();
        }
    }

    fn palette_key(&mut self, key: KeyWithModifier) -> bool {
        match self.palette.key(&key) {
            Input::Ignored => return false,
            // Backspace and ← go back too, which on the dashboard would close it.
            Input::Back if self.dashboard && key.bare_key != BareKey::Esc => {}
            Input::Edited => {}
            Input::Back => self.palette_back(),
            Input::Close if self.dashboard => self.dismiss_dashboard(),
            Input::Close => self.close_palette(),
            Input::Move(delta) => {
                let len = self.palette_items().len();
                self.palette.move_selection(delta, len);
            }
            Input::OpenSubmenu => {
                if let Some(item) = self.palette_items().get(self.palette.selected).filter(|i| i.submenu) {
                    let action = item.action.clone();
                    self.run_palette(action);
                }
            }
            Input::Toggle => {
                if let Some(Action::ToggleProject(i)) = self.palette_items().get(self.palette.selected).map(|i| i.action.clone()) {
                    self.palette.toggle(i);
                }
            }
            Input::Submit => {
                if self.palette.page == Page::CustomSession && self.palette.prompt.is_none() {
                    // A random name, from Zellij (or the dashboard session's own).
                    let checked = self.palette.checked.clone();
                    self.start_session(None, checked);
                } else if self.palette.prompt == Some(Prompt::SaveProject) {
                    self.save_project_prompt();
                } else if self.palette.prompt == Some(Prompt::SaveSession) {
                    self.save_session_prompt();
                } else if self.palette.prompt == Some(Prompt::RenameSession) {
                    self.rename_session();
                } else if self.palette.prompt.is_some() {
                    self.rename_project();
                } else if let Some(item) = self.palette_items().get(self.palette.selected) {
                    let action = item.action.clone();
                    self.run_palette(action);
                }
            }
        }
        true
    }

    fn handle_key(&mut self, key: KeyWithModifier) -> bool {
        if !key.has_no_modifiers() {
            return false;
        }
        self.clear_hover();
        match key.bare_key {
            BareKey::Down | BareKey::Char('j') if self.view == View::Inbox => {
                let pos = self.inbox_rows.iter().position(|&i| i == self.cursor);
                let next = pos.map_or(0, |p| (p + 1).min(self.inbox_rows.len().saturating_sub(1)));
                if let Some(&i) = self.inbox_rows.get(next) {
                    self.cursor = i;
                }
            }
            BareKey::Up | BareKey::Char('k') if self.view == View::Inbox => {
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
                if let Some(position) = self.rows.get(self.cursor).map(|r| r.tab_position) {
                    self.close_tab(position);
                }
            }
            _ => return false,
        }
        true
    }

    /// The button at a pane position: its glyph or the cell either side.
    fn button_at(&self, line: isize, col: usize) -> Option<Button> {
        if self.dashboard || self.height < 4 || line != self.height as isize - 2 {
            return None;
        }
        self.button_columns().into_iter().find(|(c, _)| col + 1 >= *c && col <= c + 1).map(|(_, b)| b)
    }

    /// Line 0 is the box's top edge; the body runs from line 1.
    fn item_at(&self, line: isize) -> Option<usize> {
        if line < 1 || line as usize > self.body_rows() {
            return None;
        }
        let offset = line as usize - 1;
        if self.view == View::Inbox {
            return self.inbox_rows.get(self.inbox_scroll + offset).copied();
        }
        match self.lines.get(self.scroll + offset) {
            Some(Line::Item(i)) => Some(*i),
            _ => None,
        }
    }

    fn show_view(&mut self, view: View) {
        if view == View::Palette {
            self.open_palette();
            return;
        }
        if self.view == View::Palette {
            self.close_palette();
        }
        self.view = view;
        self.inbox_scroll = 0;
        self.hovered = None;
    }

    fn close_row(&mut self, i: usize) {
        if let Some(position) = self.rows.get(i).map(|r| r.tab_position) {
            self.close_tab(position);
        }
    }

    fn handle_mouse(&mut self, mouse: Mouse) -> bool {
        let in_body = mouse_line(&mouse).is_some_and(|l| l <= self.body_rows() as isize);
        if self.view == View::Palette && in_body {
            return self.palette_mouse(mouse);
        }
        match mouse {
            Mouse::Hover(line, col) => {
                let button = self.button_at(line, col);
                let hovered = if button.is_some() || self.view == View::Palette { None } else { self.item_at(line) };
                let header = self.header_at(line).filter(|_| self.on_header_button(col)).map(|(i, _)| i);
                let changed = hovered != self.hovered || button != self.hovered_button || header != self.hovered_header;
                self.hovered = hovered;
                self.hovered_button = button;
                self.hovered_header = header;
                changed
            }
            Mouse::LeftClick(line, col) if self.button_at(line, col).is_some() => match self.button_at(line, col) {
                Some(Button::PrevSession) => {
                    list_sessions("prev");
                    false
                }
                Some(Button::NextSession) => {
                    list_sessions("next");
                    false
                }
                Some(Button::View(view)) if view != self.view => {
                    self.show_view(view);
                    true
                }
                _ => false,
            },
            _ if self.view == View::Palette => false,
            Mouse::LeftClick(line, col) => {
                if let Some((_, project)) = self.header_at(line).filter(|_| self.on_header_button(col)) {
                    let cwd = self.project_cwd(&project);
                    logical::new_opencode_tab(&project, cwd.as_deref());
                    self.hovered_header = None;
                    return true;
                }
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
            Mouse::ScrollUp(_) if self.view == View::Inbox => {
                self.inbox_scroll = self.inbox_scroll.saturating_sub(1);
                true
            }
            Mouse::ScrollDown(_) if self.view == View::Inbox => {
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

    fn palette_mouse(&mut self, mouse: Mouse) -> bool {
        let len = self.palette_items().len();
        match mouse {
            Mouse::Hover(line, _) => {
                let changed = self.hovered_button.is_some();
                self.clear_hover();
                match self.palette.item_at(line, len) {
                    Some(index) if index != self.palette.selected => {
                        self.palette.selected = index;
                        true
                    }
                    _ => changed,
                }
            }
            Mouse::LeftClick(line, _) => {
                let Some(index) = self.palette.item_at(line, len) else { return false };
                self.palette.selected = index;
                let action = self.palette_items()[index].action.clone();
                self.run_palette(action);
                true
            }
            Mouse::ScrollUp(_) => {
                self.palette.move_selection(-1, len);
                true
            }
            Mouse::ScrollDown(_) => {
                self.palette.move_selection(1, len);
                true
            }
            _ => false,
        }
    }
}

/// Refreshes `sessions`, then steps to the next or previous one if `then` says to.
fn list_sessions(then: &str) {
    let ctx = BTreeMap::from([("sessions".to_string(), then.to_string())]);
    run_command(&["sh", "-c", LIST_SESSIONS_SCRIPT], ctx);
}

/// Rereads the project and session files.
fn load_specs() {
    let ctx = BTreeMap::from([("specs".to_string(), String::new())]);
    run_command(&["sh", "-c", palette::SPECS_SCRIPT], ctx);
}

/// Writes a file under ~/.config/zellij. Plugins can't reach it through the filesystem.
const SAVE_SCRIPT: &str = r#"f="$HOME/.config/zellij/$1"; mkdir -p "$(dirname "$f")" && printf '%s' "$2" > "$f""#;

fn write_config(path: &str, content: &str) {
    let ctx = BTreeMap::from([("saved".to_string(), path.to_string())]);
    run_command(&["sh", "-c", SAVE_SCRIPT, "sh", path, content], ctx);
}

/// A session's name without the ` 2`, ` 3`… added to make it unique.
fn template_name(session: &str) -> String {
    match session.rsplit_once(' ') {
        Some((base, n)) if !base.is_empty() && n.parse::<usize>().is_ok() => base.to_string(),
        _ => session.to_string(),
    }
}

/// The line a mouse event is on. Scrolling has none, so count it as over the list.
fn mouse_line(mouse: &Mouse) -> Option<isize> {
    match mouse {
        Mouse::Hover(line, _) | Mouse::LeftClick(line, _) | Mouse::RightClick(line, _) => Some(*line),
        Mouse::ScrollUp(_) | Mouse::ScrollDown(_) => Some(0),
        _ => None,
    }
}

/// Rex labels a tab by what's running in it rather than by the tab name.
/// The pane's foreground process, for programs like lazygit that never set a pane title.
/// Shells are skipped so their more informative titles still win.
fn running_command(pane: &PaneInfo) -> Option<String> {
    let args = get_pane_running_command(PaneId::Terminal(pane.id)).ok()?;
    let first = args.first()?;
    let program = first.rsplit('/').next().unwrap_or(first).trim_start_matches('-');
    if program.is_empty() || matches!(program, "zsh" | "fish" | "bash" | "sh" | "nu") {
        return None;
    }
    let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    Some(format!("{program} {}", rest.join(" ")))
}

/// The pane running lazygit in a tab.
fn lazygit_pane(panes: Option<&Vec<PaneInfo>>) -> Option<u32> {
    panes?
        .iter()
        .filter(|p| !p.is_plugin)
        .find(|p| {
            let command = running_command(p).or_else(|| p.terminal_command.clone()).unwrap_or_default();
            let first = command.split_whitespace().next().unwrap_or("");
            first.rsplit('/').next() == Some("lazygit")
        })
        .map(|p| p.id)
}

/// Returns (program for the icon, label, detail).
fn tab_label(tab: &TabInfo, panes: Option<&Vec<PaneInfo>>) -> (String, String, String) {
    // The project prefix is shown as the box around the tab, not in its name.
    // Prefixed tabs are named `{project}/{tab_id}`, which says nothing about what's in them.
    let name = if logical::is_prefixed(&tab.name) { String::new() } else { tab.name.clone() };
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

    let user_named_tab = !name.is_empty() && !name.starts_with("Tab #");
    // opencode started from a shell in a background project: only its title says what it is.
    if let Some(title) = pane.and_then(|p| p.title.trim().strip_prefix("OC | ")) {
        let detail = if user_named_tab && !name.eq_ignore_ascii_case(title) { name.clone() } else { String::new() };
        return ("opencode".to_string(), title.to_string(), detail);
    }
    let command = pane.and_then(|p| {
        running_command(p).or_else(|| p.terminal_command.clone().filter(|c| !c.is_empty()))
    });
    let source = match (pane, &command) {
        (_, Some(c)) => c.clone(),
        (Some(p), None) => p.title.clone(),
        (None, None) => name.clone(),
    };
    let source = source.trim();
    let (first, rest) = source.split_once(char::is_whitespace).unwrap_or((source, ""));
    let first = first.strip_suffix(':').unwrap_or(first);
    let program = first.rsplit('/').next().unwrap_or(first).to_string();

    if program.is_empty() || program.starts_with("Pane #") {
        return (String::new(), name.clone(), String::new());
    }
    // A title the program set itself (e.g. opencode's session name) replaces the program name.
    let title = pane
        .filter(|_| command.is_some())
        .map(|p| {
            let t = p.title.trim();
            t.strip_prefix("OC | ").unwrap_or(t)
        })
        .filter(|t| program_title(t, source, &program))
        // zellij titles a command pane after its command, and that title outlives the
        // command when something else runs there next (glow quit, then lazygit).
        .filter(|t| {
            let started = pane.and_then(|p| p.terminal_command.as_deref()).unwrap_or("");
            let started = started.split_whitespace().next().unwrap_or("");
            let started = started.rsplit('/').next().unwrap_or(started);
            started.is_empty() || started == program || !t.eq_ignore_ascii_case(started)
        });
    let label = title.map(str::to_string).unwrap_or_else(|| program.clone());
    let detail = if user_named_tab && !name.eq_ignore_ascii_case(&label) && !name.eq_ignore_ascii_case(&program) {
        name.clone()
    } else if title.is_some() {
        String::new()
    } else {
        rest.trim().to_string()
    };
    // A pane named after a known program (`pane command="sh" name="pgcli"`) gets that
    // program's icon rather than its wrapper's or interpreter's.
    let program = match title {
        Some(t) if has_icon(t) => t.to_string(),
        _ => program,
    };
    (program, label, detail)
}

fn has_icon(program: &str) -> bool {
    icon_for(program) != icon_for("")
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
        "nethack" => ("\u{f0787}", 94, 231),
        "postgres" | "postgresql" | "psql" => ("\u{e76e}", 67, 231),
        "pgcli" => ("\u{f0866}", 67, 231),
        "harlequin" => ("\u{f08cf}", 228, 16),
        _ => ("\u{f489}", 0, 250),
    }
}

/// The most urgent of the tab's panes. TabInfo's own attention stays Idle while
/// `tab_markers` is off, so it can't be relied on.
fn tab_status(tab: &TabInfo, panes: Option<&Vec<PaneInfo>>) -> AttentionStatus {
    let status = if tab.attention.muted {
        AttentionStatus::Idle
    } else {
        panes
            .into_iter()
            .flatten()
            .filter(|p| !p.is_plugin && !p.attention.is_muted())
            .map(|p| p.attention.status)
            .max()
            .unwrap_or(AttentionStatus::Idle)
            .max(tab.attention.status)
    };
    match status {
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

/// "├ name ─────── ✓ 󱙺 ┤": the name and badge sit in a horizontal edge like a pane title.
/// `button` adds the new-opencode button, lit when it's `Some(true)` (hovered).
#[allow(clippy::too_many_arguments)]
fn render_header(
    name: &str,
    current: bool,
    status: AttentionStatus,
    button: Option<bool>,
    border: &str,
    cols: usize,
    ticks: u32,
    left: char,
    right: char,
) -> String {
    let style = if current { "\u{1b}[1;38;5;250m" } else { "\u{1b}[38;5;249m" };
    let badge = badge(status, ticks);
    // ├ + space + name + space ... [space + badge + space] + ┤
    // The button adds its glyph and a trailing space.
    let button_width = if button.is_some() { 2 } else { 0 };
    let fixed = 4 + if badge.is_some() { 3 } else { 0 } + button_width;
    let name = truncate(name, cols.saturating_sub(fixed + 1));
    let dashes = cols.saturating_sub(fixed + name.chars().count());
    let badge = match badge {
        Some((mark, colour)) => format!(" {colour}{mark}{border} "),
        None => String::new(),
    };
    let button = match button {
        Some(true) => format!("\u{1b}[1m{ACTIVE_FG}\u{f167a}{RESET}{border} "),
        Some(false) => format!("\u{1b}[2m\u{f167a}{RESET}{border} "),
        None => String::new(),
    };
    format!(
        "{border}{left} {style}{name}{RESET}{border} {}{badge}{button}{right}{RESET}",
        "─".repeat(dashes)
    )
}

fn render_item(row: &Row, under_cursor: bool, hovered: bool, border: &str, cols: usize, ticks: u32) -> String {
    let inner = render_item_inner(row, under_cursor, hovered, cols.saturating_sub(2), ticks);
    format!("{border}│{RESET}{inner}{border}│{RESET}")
}

fn render_item_inner(row: &Row, under_cursor: bool, hovered: bool, cols: usize, ticks: u32) -> String {
    let (glyph, chip_bg, chip_fg) = icon_for(&row.program);
    let highlighted = row.is_current_project && row.is_active_tab;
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
    let label_fg = if under_cursor || highlighted {
        "\u{1b}[1;38;5;255m"
    } else {
        "\u{1b}[38;5;250m"
    };
    let badge = if working { None } else { badge(row.status, ticks) };

    // " G  label detail   ✓  " — chip is 3 cells wide so the glyph lines up with the
    // project name, then 1 gap, and the badge takes 3 cells on the right when present.
    // Unstaged changes, right-aligned before the badge: green added, red removed.
    let (diff, diff_len) = match row.diff {
        Some((a, d)) if a > 0 || d > 0 => {
            let mut parts = Vec::new();
            if a > 0 {
                parts.push((format!("+{a}"), "\u{1b}[38;5;114m"));
            }
            if d > 0 {
                parts.push((format!("-{d}"), "\u{1b}[38;5;203m"));
            }
            let text: String = parts.iter().map(|(t, c)| format!("{c}{t} ")).collect();
            let len = parts.iter().map(|(t, _)| t.len() + 1).sum::<usize>() + 1;
            (format!("{text} "), len)
        }
        _ => (String::new(), 0),
    };
    let used = 3 + 1 + if badge.is_some() { 3 } else { 0 } + if hovered { 2 } else { 0 } + diff_len;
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
        "{chip}{RESET}{row_bg} {label_fg}{label}\u{1b}[22m{detail_fg}{detail}{}{diff}{badge}{close}{RESET}",
        " ".repeat(pad)
    )
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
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

