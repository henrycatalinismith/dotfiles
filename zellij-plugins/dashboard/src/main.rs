use std::collections::BTreeMap;
use std::path::PathBuf;
use zellij_tile::prelude::*;

const RESET: &str = "\u{1b}[0m";
/// Prints each rex session definition as an `S\tlabel\tcwd` line followed by a
/// `T\tcmd\targ…` line per tab.
const SESSIONS_SCRIPT: &str = r#"for f in "$HOME"/.config/rex/sessions/*.lua; do
  [ -f "$f" ] || continue
  awk -v home="$HOME" '
    /label *=/ { match($0, /"[^"]*"/); l = substr($0, RSTART + 1, RLENGTH - 2) }
    /cwd *=/ { match($0, /"[^"]*"/); c = substr($0, RSTART + 1, RLENGTH - 2); sub(/^~/, home, c) }
    /command *=/ {
      s = $0; sub(/.*command *= *\{/, "", s); sub(/\}.*/, "", s); t = ""
      while (match(s, /"[^"]*"/)) { t = t "\t" substr(s, RSTART + 1, RLENGTH - 2); s = substr(s, RSTART + RLENGTH) }
      tabs[n++] = t
    }
    END { if (l == "") { l = FILENAME; sub(/.*\//, "", l); sub(/\.lua$/, "", l) } if (c == "") c = home
          printf "S\t%s\t%s\n", l, c; for (i = 0; i < n; i++) printf "T%s\n", tabs[i] }' "$f"
done"#;
/// Gives the client time to switch away before the dashboard's own session goes.
const KILL_SCRIPT: &str = r#"PATH="/opt/homebrew/bin:$PATH"; sleep 0.5; zellij delete-session --force "$1""#;
// Baked in at build time; rerun build.sh after editing layouts/rex.kdl.
const NEW_SESSION_LAYOUT: &str = include_str!("../../../dot_config/zellij/layouts/rex.kdl");

struct Defined {
    name: String,
    cwd: String,
    /// Each tab's command and args; empty means a plain shell tab.
    tabs: Vec<Vec<String>>,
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
                self.parse_sessions(&String::from_utf8_lossy(&stdout));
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
            let msg = if self.loaded { "No sessions in ~/.config/rex/sessions" } else { "" };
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
    fn parse_sessions(&mut self, out: &str) {
        let mut sessions: Vec<Defined> = Vec::new();
        for line in out.lines() {
            let mut fields = line.split('\t');
            match fields.next() {
                Some("S") => {
                    let (Some(name), Some(cwd)) = (fields.next(), fields.next()) else { continue };
                    sessions.push(Defined { name: name.into(), cwd: cwd.into(), tabs: Vec::new() });
                }
                Some("T") => {
                    if let Some(s) = sessions.last_mut() {
                        s.tabs.push(fields.filter(|f| !f.is_empty()).map(String::from).collect());
                    }
                }
                _ => {}
            }
        }
        self.sessions = sessions;
    }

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
        let right = match r.tabs.len() {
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
        let Some(r) = self.items().get(self.selected).map(|r| (r.name.clone(), r.cwd.clone(), r.tabs.clone())) else {
            return;
        };
        let (name, cwd, tabs) = r;
        if self.live.iter().any(|s| s.name == name) {
            switch_session(Some(&name));
        } else {
            let layout = session_layout(&tabs);
            let layout = layout.replacen("layout {", &format!("layout {{\n    cwd {}", kdl_string(&cwd)), 1);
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

/// `rex.kdl` with its single shell tab swapped for one tab per defined command.
fn session_layout(tabs: &[Vec<String>]) -> String {
    let default_tab = "    tab {\n        pane\n    }\n";
    if tabs.is_empty() || !NEW_SESSION_LAYOUT.contains(default_tab) {
        return NEW_SESSION_LAYOUT.to_string();
    }
    let mut out = String::new();
    for (i, cmd) in tabs.iter().enumerate() {
        let focus = if i == 0 { " focus=true" } else { "" };
        match cmd.split_first() {
            Some((program, args)) => {
                let name = program.rsplit('/').next().unwrap_or(program);
                out += &format!("    tab name={}{focus} {{\n        pane command={}", kdl_string(name), kdl_string(program));
                if args.is_empty() {
                    out += "\n";
                } else {
                    let args: Vec<String> = args.iter().map(|a| kdl_string(a)).collect();
                    out += &format!(" {{\n            args {}\n        }}\n", args.join(" "));
                }
                out += "    }\n";
            }
            None => out += &format!("    tab{focus} {{\n        pane\n    }}\n"),
        }
    }
    NEW_SESSION_LAYOUT.replacen(default_tab, &out, 1)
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
