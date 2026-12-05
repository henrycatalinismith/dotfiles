use std::collections::BTreeMap;
use std::path::PathBuf;
use zellij_tile::prelude::*;

const RESET: &str = "\u{1b}[0m";
/// Prints $HOME, then each session layout's name and contents, preceded by an ASCII
/// record separator line. dashboard, opencode and sidebar are layouts but not sessions.
const SESSIONS_SCRIPT: &str = r#"printf '%s\n' "$HOME"; for f in "$HOME"/.config/zellij/layouts/*.kdl; do n=$(basename "$f" .kdl); case "$n" in dashboard|opencode|sidebar) continue;; esac; [ -f "$f" ] && printf '\036\n%s\n' "$n" && cat "$f"; done"#;
/// Gives the client time to switch away before the dashboard's own session goes.
const KILL_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; sleep 0.5; zellij delete-session --force "$1""#;

struct Defined {
    name: String,
    cwd: String,
    tabs: usize,
}

#[derive(Default)]
struct Dashboard {
    permitted: bool,
    loaded: bool,
    sessions: Vec<Defined>,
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
                ctx.insert("sessions".to_string(), String::new());
                run_command(&["sh", "-c", SESSIONS_SCRIPT], ctx);
                true
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("sessions") => {
                self.sessions = parse_sessions(&String::from_utf8_lossy(&stdout));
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
        let title = "Sessions";
        out.push(format!(
            "{left}{border}╭ \u{1b}[1;38;5;250m{title}{RESET}{border} {}╮{RESET}",
            "─".repeat(width.saturating_sub(4 + title.chars().count()))
        ));
        if items.is_empty() {
            let msg = if self.loaded { "No layouts in ~/.config/zellij/layouts" } else { "" };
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
    fn current(&self) -> Option<&str> {
        self.live.iter().find(|s| s.is_current_session).map(|s| s.name.as_str())
    }

    /// Defined sessions, leaving out the one the dashboard is in.
    fn items(&self) -> Vec<&Defined> {
        let current = self.current();
        self.sessions.iter().filter(|r| Some(r.name.as_str()) != current).collect()
    }

    fn render_row(&self, r: &Defined, selected: bool, width: usize) -> String {
        let (bg, fg, dim) = if selected {
            // Matches the sidebar and lazygit's darkstar selectedLineBgColor.
            ("\u{1b}[48;2;0;43;54m", "\u{1b}[1;38;5;255m", "\u{1b}[22;38;5;247m")
        } else {
            ("", "\u{1b}[38;5;250m", "\u{1b}[38;5;243m")
        };
        let live = self.live.iter().any(|s| s.name == r.name);
        let marker = if live { "\u{1b}[38;5;114m●" } else { " " };
        let right = match r.tabs {
            0 | 1 => String::new(),
            n => format!("{n} tabs"),
        };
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
        let Some((name, cwd)) = self.items().get(self.selected).map(|r| (r.name.clone(), r.cwd.clone())) else {
            return;
        };
        if self.live.iter().any(|s| s.name == name) {
            switch_session(Some(&name));
        } else {
            switch_session_with_layout(
                Some(&name),
                LayoutInfo::File(format!("{name}.kdl"), LayoutMetadata::default()),
                Some(PathBuf::from(&cwd)),
            );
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

/// Takes each layout's name, its first `cwd "…"` line (the layout-wide one) and its tab count.
fn parse_sessions(out: &str) -> Vec<Defined> {
    let mut chunks = out.split("\u{1e}\n");
    let home = chunks.next().unwrap_or("").trim().to_string();
    let expand = |p: String| match p.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => p,
    };
    chunks
        .filter_map(|chunk| {
            let mut lines = chunk.lines().map(str::trim);
            let name = lines.next()?.to_string();
            let lines: Vec<&str> = lines.collect();
            let cwd = lines
                .iter()
                .find(|l| l.starts_with("cwd "))
                .and_then(|l| quoted_strings(l).into_iter().next());
            let tabs = lines.iter().filter(|l| l.starts_with("tab ") || **l == "tab").count();
            Some(Defined { name, cwd: expand(cwd.unwrap_or_else(|| "~".into())), tabs })
        })
        .collect()
}

fn quoted_strings(s: &str) -> Vec<String> {
    s.split('"').skip(1).step_by(2).map(str::to_string).collect()
}

fn fg_escape(colour: PaletteColor) -> String {
    match colour {
        PaletteColor::Rgb((r, g, b)) => format!("\u{1b}[38;2;{r};{g};{b}m"),
        PaletteColor::EightBit(n) => format!("\u{1b}[38;5;{n}m"),
    }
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
