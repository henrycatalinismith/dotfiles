use std::collections::BTreeMap;
use std::path::PathBuf;
use zellij_tile::prelude::*;

const RESET: &str = "\u{1b}[0m";
/// Most recent visits that the dashboard lists.
const MAX_RECENT: usize = 20;
/// Prints the current time, then the visit log the sidebar's navigator writes.
const RECENT_SCRIPT: &str = r#"date +%s; cat "$HOME/.local/state/zellij/recent-sessions" 2>/dev/null"#;
/// Gives the client time to switch away before the dashboard's own session goes.
const KILL_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; sleep 0.5; zellij delete-session --force "$1""#;
// Baked in at build time; rerun build.sh after editing layouts/rex.kdl.
const NEW_SESSION_LAYOUT: &str = include_str!("../../../dot_config/zellij/layouts/rex.kdl");

struct Recent {
    name: String,
    cwd: String,
    visited: u64,
}

#[derive(Default)]
struct Dashboard {
    permitted: bool,
    loaded: bool,
    now: u64,
    recent: Vec<Recent>,
    live: Vec<SessionInfo>,
    tabs: Vec<TabInfo>,
    selected: usize,
    /// Zellij's focused-pane frame colour, so the box matches its panes and the sidebar.
    border: String,
}

register_plugin!(Dashboard);

impl ZellijPlugin for Dashboard {
    fn load(&mut self, _configuration: BTreeMap<String, String>) {
        request_permission(&[
            PermissionType::ReadApplicationState,
            PermissionType::ChangeApplicationState,
            PermissionType::RunCommands,
        ]);
        subscribe(&[
            EventType::SessionUpdate,
            EventType::TabUpdate,
            EventType::ModeUpdate,
            EventType::Key,
            EventType::PermissionRequestResult,
            EventType::RunCommandResult,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                self.permitted = true;
                rename_plugin_pane(get_plugin_ids().plugin_id, "Dashboard");
                if let Ok(snapshot) = get_session_list() {
                    self.live = snapshot.live_sessions;
                }
                let mut ctx = BTreeMap::new();
                ctx.insert("recent".to_string(), String::new());
                run_command(&["sh", "-c", RECENT_SCRIPT], ctx);
                true
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("recent") => {
                self.parse_recent(&String::from_utf8_lossy(&stdout));
                self.loaded = true;
                true
            }
            Event::SessionUpdate(sessions, _) => {
                let current = sessions.iter().find(|s| s.is_current_session).map(|s| s.name.clone());
                for s in sessions {
                    match self.live.iter_mut().find(|e| e.name == s.name) {
                        Some(existing) => *existing = s,
                        None => self.live.push(s),
                    }
                }
                if let Some(current) = current {
                    for s in self.live.iter_mut() {
                        s.is_current_session = s.name == current;
                    }
                }
                true
            }
            Event::TabUpdate(tabs) => {
                self.tabs = tabs;
                false
            }
            Event::ModeUpdate(mode) => {
                let border = fg_escape(mode.style.colors.frame_selected.base);
                let changed = border != self.border;
                self.border = border;
                changed
            }
            Event::Key(key) => self.handle_key(key),
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        if !self.permitted {
            return;
        }
        let width = cols.min(72);
        let left = " ".repeat(cols.saturating_sub(width) / 2);
        let items = self.items();
        let list_rows = rows.saturating_sub(8).max(1);
        let top = rows.saturating_sub(items.len().min(list_rows) + 6) / 3;
        let border = &self.border;
        let inner = width.saturating_sub(2);

        let mut out = vec![String::new(); top];
        let title = "Recent sessions";
        out.push(format!(
            "{left}{border}╭ \u{1b}[1;38;5;250m{title}{RESET}{border} {}╮{RESET}",
            "─".repeat(width.saturating_sub(4 + title.chars().count()))
        ));
        if items.is_empty() {
            let msg = if self.loaded { "No recent sessions" } else { "" };
            let pad = inner.saturating_sub(2 + msg.chars().count());
            out.push(format!(
                "{left}{border}│{RESET}  \u{1b}[38;5;243m{msg}{RESET}{}{border}│{RESET}",
                " ".repeat(pad)
            ));
        }
        let start = if self.selected >= list_rows { self.selected + 1 - list_rows } else { 0 };
        for (i, r) in items.iter().enumerate().skip(start).take(list_rows) {
            let row = self.render_row(r, i == self.selected, inner);
            out.push(format!("{left}{border}│{RESET}{row}{border}│{RESET}"));
        }
        out.push(format!("{left}{border}╰{}╯{RESET}", "─".repeat(inner)));
        out.push(format!(
            "{left}  \u{1b}[38;5;243m↑↓ choose · Enter open · Esc new tab{RESET}"
        ));
        print!("{}", out.join("\n"));
    }
}

impl Dashboard {
    fn parse_recent(&mut self, out: &str) {
        let mut lines = out.lines();
        self.now = lines.next().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
        let mut recent: Vec<Recent> = Vec::new();
        for line in lines {
            let mut fields = line.splitn(3, '\t');
            let (Some(t), Some(name), Some(cwd)) = (fields.next(), fields.next(), fields.next()) else {
                continue;
            };
            let Ok(visited) = t.parse() else { continue };
            recent.retain(|r| r.name != name);
            recent.push(Recent { name: name.into(), cwd: cwd.into(), visited });
        }
        recent.sort_by(|a, b| b.visited.cmp(&a.visited));
        self.recent = recent;
    }

    fn current(&self) -> Option<&str> {
        self.live.iter().find(|s| s.is_current_session).map(|s| s.name.as_str())
    }

    /// Recent sessions, newest first, leaving out the one the dashboard is in.
    fn items(&self) -> Vec<&Recent> {
        let current = self.current();
        self.recent
            .iter()
            .filter(|r| Some(r.name.as_str()) != current)
            .take(MAX_RECENT)
            .collect()
    }

    fn render_row(&self, r: &Recent, selected: bool, width: usize) -> String {
        let (bg, fg, dim) = if selected {
            // Matches the sidebar and lazygit's darkstar selectedLineBgColor.
            ("\u{1b}[48;2;0;43;54m", "\u{1b}[1;38;5;255m", "\u{1b}[22;38;5;247m")
        } else {
            ("", "\u{1b}[38;5;250m", "\u{1b}[38;5;243m")
        };
        let live = self.live.iter().any(|s| s.name == r.name);
        let marker = if live { "\u{1b}[38;5;114m●" } else { " " };
        let right = ago(self.now.saturating_sub(r.visited));
        let avail = width.saturating_sub(right.chars().count() + 6);
        let name = truncate(&r.name, avail);
        let cwd_room = avail.saturating_sub(name.chars().count() + 2);
        let cwd = if cwd_room < 4 { String::new() } else { format!("  {}", truncate(&tildify(&r.cwd), cwd_room)) };
        let pad = width.saturating_sub(4 + name.chars().count() + cwd.chars().count() + right.chars().count() + 2);
        format!(
            "{bg} {marker}{bg}  {fg}{name}{dim}{cwd}{}{right}  {RESET}",
            " ".repeat(pad)
        )
    }

    fn handle_key(&mut self, key: KeyWithModifier) -> bool {
        let len = self.items().len();
        let ctrl = key.has_modifiers(&[KeyModifier::Ctrl]);
        match key.bare_key {
            BareKey::Down | BareKey::Char('j') if len > 0 => self.selected = (self.selected + 1) % len,
            BareKey::Char('n') if ctrl && len > 0 => self.selected = (self.selected + 1) % len,
            BareKey::Up | BareKey::Char('k') if len > 0 => self.selected = (self.selected + len - 1) % len,
            BareKey::Char('p') if ctrl && len > 0 => self.selected = (self.selected + len - 1) % len,
            BareKey::Enter => self.open_selected(),
            BareKey::Esc => self.dismiss(),
            _ => return false,
        }
        true
    }

    /// The dashboard is the only tab, so leaving should take its session with it.
    fn alone(&self) -> bool {
        self.tabs.len() <= 1
    }

    fn open_selected(&mut self) {
        let Some(r) = self.items().get(self.selected).map(|r| (r.name.clone(), r.cwd.clone())) else {
            return;
        };
        let (name, cwd) = r;
        if self.live.iter().any(|s| s.name == name) {
            switch_session(Some(&name));
        } else {
            let layout = NEW_SESSION_LAYOUT.replacen("layout {", &format!("layout {{\n    cwd {}", kdl_string(&cwd)), 1);
            switch_session_with_layout(Some(&name), LayoutInfo::Stringified(layout), Some(PathBuf::from(&cwd)));
        }
        match (self.alone(), self.current().map(str::to_string)) {
            (true, Some(current)) => {
                // Timers stop once no client is watching this session, so delete it from the host.
                run_command(&["sh", "-c", KILL_SCRIPT, "sh", &current], BTreeMap::new());
            }
            _ => close_self(),
        }
    }

    /// Esc swaps the dashboard for a fresh tab, or just closes it if there are others.
    fn dismiss(&self) {
        if self.alone() {
            new_tab::<&str>(None, None);
        }
        close_self();
    }
}

fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    }
}

fn fg_escape(colour: PaletteColor) -> String {
    match colour {
        PaletteColor::Rgb((r, g, b)) => format!("\u{1b}[38;2;{r};{g};{b}m"),
        PaletteColor::EightBit(n) => format!("\u{1b}[38;5;{n}m"),
    }
}

fn kdl_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

fn tildify(path: &str) -> String {
    match path.split_once("/Users/") {
        Some(("", rest)) => match rest.split_once('/') {
            Some((_, tail)) => format!("~/{tail}"),
            None => "~".into(),
        },
        _ => path.to_string(),
    }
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
