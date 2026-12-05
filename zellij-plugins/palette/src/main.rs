use std::collections::BTreeMap;
use std::path::PathBuf;
use zellij_tile::prelude::*;

const RESET: &str = "\u{1b}[0m";
const DEFAULT_DIRS: &str = "~/*/ ~/sverigesradio/*/ ~/sverigesradio/*/*/ ~/.config/*/";
/// Prints $HOME, then each session spec preceded by an ASCII record separator line.
const SPECS_SCRIPT: &str = r#"printf '%s\n' "$HOME"; for f in "$HOME"/.config/rex/sessions/*.lua; do [ -f "$f" ] && printf '\036\n' && cat "$f"; done"#;
const WORKTREE_SCRIPT: &str = r#"PATH="$HOME/.local/bin:/opt/homebrew/bin:$PATH"; exec worktree "$1" --repo "$2" 2>&1"#;
// Baked in at build time; rerun build.sh after editing layouts/rex.kdl.
const NEW_SESSION_LAYOUT: &str = include_str!("../../../dot_config/zellij/layouts/rex.kdl");

#[derive(Clone, PartialEq)]
enum Action {
    ChangeSession,
    RenameSession,
    RenameTab,
    NewSession,
    BlankSession,
    NewTab,
    GoToDirectory,
    CloseTab,
    CloseSession,
    ToggleFullscreen,
    ToggleFloating,
    Detach,
    SwitchSession(String),
    SwitchTab(String, usize, bool),
    OpenDirInTab(String),
    StartSession(usize),
    NewWorktree,
}

/// A Rex session spec from ~/.config/rex/sessions/*.lua, so both apps share one list.
#[derive(Clone)]
struct SessionSpec {
    label: String,
    cwd: String,
    tabs: Vec<(Vec<String>, bool)>,
}

#[derive(Clone)]
struct Item {
    title: String,
    detail: String,
    hint: String,
    submenu: bool,
    action: Action,
}

impl Item {
    fn new(title: &str, hint: &str, submenu: bool, action: Action) -> Self {
        Item { title: title.into(), detail: String::new(), hint: hint.into(), submenu, action }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Root,
    Sessions,
    NewSession,
    Directories,
}

#[derive(Clone, Copy, PartialEq)]
enum Prompt {
    RenameSession,
    RenameTab,
    NewWorktree,
}

#[derive(Default)]
struct Palette {
    page: Option<Page>,
    prompt: Option<Prompt>,
    query: String,
    selected: usize,
    sessions: Vec<SessionInfo>,
    tabs: Vec<TabInfo>,
    dirs: Vec<String>,
    dir_globs: String,
    permitted: bool,
    specs: Vec<SessionSpec>,
    panes: PaneManifest,
    /// Shown under the prompt while a background command runs or after it fails.
    status: Option<String>,
    /// Last (x, y, width, height) sent to Zellij, so layout updates don't loop.
    placed: Option<(usize, usize, usize, usize)>,
}

register_plugin!(Palette);

impl ZellijPlugin for Palette {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        self.page = Some(Page::Root);
        self.dir_globs = configuration
            .get("dirs")
            .cloned()
            .unwrap_or_else(|| DEFAULT_DIRS.to_string());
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
            EventType::PermissionRequestResult,
            EventType::RunCommandResult,
        ]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                self.permitted = true;
                let id = get_plugin_ids().plugin_id;
                self.place();
                rename_plugin_pane(id, "Command Palette");
                if let Ok(snapshot) = get_session_list() {
                    self.merge_sessions(snapshot.live_sessions);
                }
                let mut ctx = BTreeMap::new();
                ctx.insert("specs".to_string(), String::new());
                run_command(&["sh", "-c", SPECS_SCRIPT], ctx);
                true
            }
            Event::SessionUpdate(sessions, _) => {
                self.merge_sessions(sessions);
                true
            }
            Event::TabUpdate(tabs) => {
                self.tabs = tabs;
                self.place();
                true
            }
            Event::PaneUpdate(panes) => {
                self.panes = panes;
                self.place();
                false
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("specs") => {
                self.specs = parse_specs(&String::from_utf8_lossy(&stdout));
                true
            }
            Event::RunCommandResult(code, stdout, stderr, ctx) if ctx.contains_key("worktree") => {
                if code == Some(0) {
                    close_self();
                    return false;
                }
                let err = String::from_utf8_lossy(if stderr.is_empty() { &stdout } else { &stderr })
                    .trim()
                    .to_string();
                self.status = Some(format!("\u{1b}[38;5;203m{}", err.lines().last().unwrap_or("worktree failed")));
                true
            }
            Event::RunCommandResult(_, stdout, _, ctx) if ctx.contains_key("dirs") => {
                self.dirs = String::from_utf8_lossy(&stdout)
                    .lines()
                    .map(|l| l.trim_end_matches('/').to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
                self.dirs.dedup();
                true
            }
            Event::Key(key) => self.handle_key(key),
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        if !self.permitted {
            return;
        }
        let placeholder = match (self.prompt, self.page) {
            (Some(Prompt::RenameSession), _) => "New session name",
            (Some(Prompt::RenameTab), _) => "New tab name",
            (Some(Prompt::NewWorktree), _) => "Branch name for the new worktree",
            (_, Some(Page::Sessions)) => "Switch to session…",
            (_, Some(Page::NewSession)) => "Start session…",
            (_, Some(Page::Directories)) => "Open directory in new tab…",
            _ => "Search commands, sessions, and tabs…",
        };
        let icon = if self.prompt.is_some() { "\u{f040}" } else { "\u{f002}" };
        let input = if self.query.is_empty() {
            format!("\u{1b}[7m \u{1b}[27m\u{1b}[38;5;243m{placeholder}")
        } else {
            format!("\u{1b}[38;5;255m{}\u{1b}[7m \u{1b}[27m", self.query)
        };
        let mut out = vec![
            format!(" \u{1b}[38;5;245m{icon}  {input}{RESET}"),
            format!("\u{1b}[38;5;238m{}{RESET}", "─".repeat(cols)),
        ];

        if let Some(prompt) = self.prompt {
            let hint = match prompt {
                Prompt::NewWorktree => match self.focused_cwd() {
                    Some(cwd) => format!("Branches from {} · opens opencode + lazygit", tildify(&cwd)),
                    None => "Can't tell which folder the focused pane is in".to_string(),
                },
                _ => "Enter to rename · Esc to go back".to_string(),
            };
            out.push(format!(" \u{1b}[38;5;243m{hint}{RESET}"));
            if let Some(status) = &self.status {
                out.push(format!(" \u{1b}[38;5;243m{status}{RESET}"));
            }
            print!("{}", out.join("\n"));
            return;
        }

        let items = self.items();
        let list_rows = rows.saturating_sub(2);
        let start = if self.selected >= list_rows { self.selected + 1 - list_rows } else { 0 };
        for (i, item) in items.iter().enumerate().skip(start).take(list_rows) {
            out.push(render_item(item, i == self.selected, cols));
        }
        if items.is_empty() {
            out.push(" \u{1b}[38;5;243mNo matches\u{1b}[0m".into());
        }
        print!("{}", out.join("\n"));
    }
}

impl Palette {
    fn merge_sessions(&mut self, incoming: Vec<SessionInfo>) {
        let current = incoming.iter().find(|s| s.is_current_session).map(|s| s.name.clone());
        for s in incoming {
            match self.sessions.iter_mut().find(|e| e.name == s.name) {
                Some(existing) => *existing = s,
                None => self.sessions.push(s),
            }
        }
        if let Some(current) = current {
            for s in self.sessions.iter_mut() {
                s.is_current_session = s.name == current;
            }
        }
    }

    fn current_session(&self) -> Option<&SessionInfo> {
        self.sessions.iter().find(|s| s.is_current_session)
    }

    fn items(&self) -> Vec<Item> {
        let page = self.page.unwrap_or(Page::Root);
        let mut items = match page {
            Page::Root => {
                let mut items = vec![
                    Item::new("Switch Session…", "", true, Action::ChangeSession),
                    Item::new("Rename Session", "", true, Action::RenameSession),
                    Item::new("Rename Tab", "", true, Action::RenameTab),
                    Item::new("New Session", "", true, Action::NewSession),
                    Item::new("New Tab", "", false, Action::NewTab),
                    Item::new("Go to Directory…", "", true, Action::GoToDirectory),
                    Item::new("Close Tab", "", false, Action::CloseTab),
                    Item::new("Close Session", "", false, Action::CloseSession),
                    Item::new("Toggle Fullscreen", "", false, Action::ToggleFullscreen),
                    Item::new("Toggle Floating Panes", "", false, Action::ToggleFloating),
                    Item::new("Detach", "", false, Action::Detach),
                    Item::new("New Worktree…", "git", true, Action::NewWorktree),
                ];
                if !self.query.is_empty() {
                    items.extend(self.session_items());
                    items.extend(self.tab_items());
                }
                items
            }
            Page::Sessions => self.session_items(),
            Page::NewSession => {
                let mut items = vec![Item::new("Blank new session", "", false, Action::BlankSession)];
                items.extend(self.spec_items());
                items
            }
            Page::Directories => self
                .dirs
                .iter()
                .map(|d| Item {
                    title: d.rsplit('/').next().unwrap_or(d).to_string(),
                    detail: tildify(d),
                    hint: String::new(),
                    submenu: false,
                    action: Action::OpenDirInTab(d.clone()),
                })
                .collect(),
        };

        if !self.query.is_empty() {
            let mut scored: Vec<(i64, Item)> = items
                .drain(..)
                .filter_map(|it| {
                    let hay = format!("{} {}", it.title, it.detail);
                    fuzzy_score(&self.query, &hay).map(|s| (s, it))
                })
                .collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0));
            items = scored.into_iter().map(|(_, it)| it).collect();
        }
        items
    }

    fn session_items(&self) -> Vec<Item> {
        self.sessions
            .iter()
            .map(|s| Item {
                title: s.name.clone(),
                detail: format!(
                    "{} tab{}{}",
                    s.tabs.len(),
                    if s.tabs.len() == 1 { "" } else { "s" },
                    if s.is_current_session { " · current" } else { "" }
                ),
                hint: "session".into(),
                submenu: false,
                action: Action::SwitchSession(s.name.clone()),
            })
            .collect()
    }

    fn spec_items(&self) -> Vec<Item> {
        self.specs
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let running = self.sessions.iter().any(|s| s.name == spec.label);
                Item {
                    title: spec.label.clone(),
                    detail: if running { "running".into() } else { tildify(&spec.cwd) },
                    hint: "session".into(),
                    submenu: false,
                    action: Action::StartSession(i),
                }
            })
            .collect()
    }

    /// The terminal pane the palette was opened over.
    fn focused_terminal(&self) -> Option<u32> {
        let tab = self.tabs.iter().find(|t| t.active)?;
        let panes = self.panes.panes.get(&tab.position)?;
        let terminals = || panes.iter().filter(|p| !p.is_plugin && !p.is_floating);
        terminals().find(|p| p.is_focused).or_else(|| terminals().next()).map(|p| p.id)
    }

    /// Centres the palette horizontally over the whole window, in absolute cells.
    fn place(&mut self) {
        if !self.permitted {
            return;
        }
        let Some(tab) = self.tabs.iter().find(|t| t.active) else { return };
        let (cols, rows) = (tab.display_area_columns, tab.display_area_rows);
        if cols == 0 || rows == 0 {
            return;
        }
        let width = cols / 2;
        let height = rows / 2;
        let rect = ((cols - width) / 2, rows * 12 / 100, width, height);
        if self.placed == Some(rect) {
            return;
        }
        self.placed = Some(rect);
        let (x, y, w, h) = rect;
        if let Some(coords) = FloatingPaneCoordinates::new(
            Some(x.to_string()),
            Some(y.to_string()),
            Some(w.to_string()),
            Some(h.to_string()),
            None,
            None,
        ) {
            change_floating_panes_coordinates(vec![(PaneId::Plugin(get_plugin_ids().plugin_id), coords)]);
        }
    }

    fn focused_cwd(&self) -> Option<String> {
        let id = self.focused_terminal()?;
        get_pane_cwd(PaneId::Terminal(id)).ok().map(|p| p.display().to_string())
    }

    fn start_session(&self, spec: &SessionSpec) {
        if self.sessions.iter().any(|s| s.name == spec.label) {
            switch_session(Some(&spec.label));
            return;
        }
        // Reuse rex.kdl's tab templates, so every tab gets the sidebar.
        let base = NEW_SESSION_LAYOUT;
        let head = &base[..base.rfind("    tab {").unwrap_or(base.len())];
        let mut layout = head.replacen("layout {", &format!("layout {{\n    cwd {}", kdl_string(&spec.cwd)), 1);
        if spec.tabs.is_empty() {
            layout.push_str("    tab {\n        pane\n    }\n");
        }
        for (command, active) in &spec.tabs {
            let Some((program, args)) = command.split_first() else { continue };
            let focus = if *active { " focus=true" } else { "" };
            let args = if args.is_empty() {
                String::new()
            } else {
                let quoted: Vec<String> = args.iter().map(|a| kdl_string(a)).collect();
                format!(" {{ args {}; }}", quoted.join(" "))
            };
            layout.push_str(&format!(
                "    tab{focus} {{\n        pane command={} close_on_exit=true{args}\n    }}\n",
                kdl_string(program),
            ));
        }
        layout.push_str("}\n");
        switch_session_with_layout(
            Some(&spec.label),
            LayoutInfo::Stringified(layout),
            Some(PathBuf::from(&spec.cwd)),
        );
    }

    fn tab_items(&self) -> Vec<Item> {
        self.sessions
            .iter()
            .flat_map(|s| {
                s.tabs.iter().map(move |t| Item {
                    title: t.name.clone(),
                    detail: s.name.clone(),
                    hint: "tab".into(),
                    submenu: false,
                    action: Action::SwitchTab(s.name.clone(), t.position, s.is_current_session),
                })
            })
            .collect()
    }

    fn open_page(&mut self, page: Page) {
        self.page = Some(page);
        self.query.clear();
        self.selected = 0;
        if page == Page::Directories && self.dirs.is_empty() {
            let mut ctx = BTreeMap::new();
            ctx.insert("dirs".to_string(), String::new());
            let script = format!("ls -d {} 2>/dev/null", self.dir_globs);
            run_command(&["sh", "-c", &script], ctx);
        }
    }

    fn open_prompt(&mut self, prompt: Prompt) {
        self.query = match prompt {
            Prompt::RenameSession => self.current_session().map(|s| s.name.clone()).unwrap_or_default(),
            Prompt::RenameTab => self
                .tabs
                .iter()
                .find(|t| t.active)
                .map(|t| t.name.clone())
                .unwrap_or_default(),
            Prompt::NewWorktree => String::new(),
        };
        self.status = None;
        self.prompt = Some(prompt);
    }

    fn back(&mut self) {
        if self.prompt.is_some() {
            self.prompt = None;
            self.status = None;
            self.query.clear();
        } else if self.page != Some(Page::Root) {
            self.open_page(Page::Root);
        } else {
            close_self();
        }
    }

    fn submit_prompt(&mut self, prompt: Prompt) {
        let value = self.query.trim().to_string();
        if value.is_empty() {
            return;
        }
        match prompt {
            Prompt::RenameSession => rename_session(&value),
            Prompt::RenameTab => {
                if let Some(tab) = self.tabs.iter().find(|t| t.active) {
                    rename_tab_with_id(tab.tab_id as u64, &value);
                }
            }
            Prompt::NewWorktree => {
                let Some(cwd) = self.focused_cwd() else { return };
                let mut env = BTreeMap::new();
                if let Some(s) = self.current_session() {
                    env.insert("ZELLIJ_SESSION_NAME".to_string(), s.name.clone());
                }
                let mut ctx = BTreeMap::new();
                ctx.insert("worktree".to_string(), String::new());
                run_command_with_env_variables_and_cwd(
                    &["sh", "-c", WORKTREE_SCRIPT, "sh", &value, &cwd],
                    env,
                    PathBuf::from(&cwd),
                    ctx,
                );
                self.status = Some("Creating worktree…".into());
                // Stay open to report failures; success closes the palette.
                return;
            }
        }
        close_self();
    }

    fn run(&mut self, action: Action) {
        match action {
            Action::ChangeSession => return self.open_page(Page::Sessions),
            Action::CloseSession => {
                close_self();
                let other = self.sessions.iter().find(|s| !s.is_current_session);
                match (self.current_session(), other) {
                    (Some(current), Some(other)) => {
                        let current = current.name.clone();
                        switch_session(Some(&other.name));
                        let _ = kill_sessions(&[current]);
                    }
                    _ => quit_zellij(),
                }
                return;
            }
            Action::GoToDirectory => return self.open_page(Page::Directories),
            Action::RenameSession => return self.open_prompt(Prompt::RenameSession),
            Action::RenameTab => return self.open_prompt(Prompt::RenameTab),
            Action::NewSession => return self.open_page(Page::NewSession),
            Action::BlankSession => switch_session_with_layout(
                None,
                LayoutInfo::Stringified(NEW_SESSION_LAYOUT.to_string()),
                None,
            ),
            Action::NewWorktree => return self.open_prompt(Prompt::NewWorktree),
            Action::StartSession(i) => {
                if let Some(spec) = self.specs.get(i) {
                    self.start_session(spec);
                }
            }
            Action::NewTab => {
                new_tab::<&str>(None, None);
            }
            Action::CloseTab => {
                // The sidebar's navigator keeps the last tab from closing the window.
                let mut config = BTreeMap::new();
                config.insert("mode".to_string(), "navigator".to_string());
                pipe_message_to_plugin(
                    MessageToPlugin::new("close-tab")
                        .with_plugin_url("file:~/.config/zellij/plugins/rex-sidebar.wasm")
                        .with_plugin_config(config),
                );
            }
            Action::ToggleFullscreen => {
                close_self();
                toggle_focus_fullscreen();
                return;
            }
            Action::ToggleFloating => toggle_floating_panes(None),
            Action::Detach => detach(),
            Action::SwitchSession(name) => {
                if self.current_session().map(|s| s.name != name).unwrap_or(true) {
                    switch_session(Some(&name));
                }
            }
            Action::SwitchTab(session, position, is_current) => {
                if is_current {
                    switch_tab_to(position as u32 + 1);
                } else {
                    switch_session_with_focus(&session, Some(position), None);
                }
            }
            Action::OpenDirInTab(dir) => {
                let name = dir.rsplit('/').next().unwrap_or(&dir).to_string();
                new_tab(Some(name.as_str()), Some(dir.as_str()));
            }
        }
        close_self();
    }

    fn handle_key(&mut self, key: KeyWithModifier) -> bool {
        let ctrl = key.has_modifiers(&[KeyModifier::Ctrl]);
        match key.bare_key {
            BareKey::Esc => self.back(),
            BareKey::Char('c') if ctrl => close_self(),
            BareKey::Down => self.move_selection(1),
            BareKey::Up => self.move_selection(-1),
            BareKey::Char('n') if ctrl => self.move_selection(1),
            BareKey::Char('p') if ctrl => self.move_selection(-1),
            BareKey::Char('u') if ctrl => {
                self.query.clear();
                self.selected = 0;
            }
            BareKey::Right => {
                if self.prompt.is_none() {
                    if let Some(item) = self.items().get(self.selected).filter(|i| i.submenu) {
                        let action = item.action.clone();
                        self.run(action);
                    }
                }
            }
            BareKey::Left if self.prompt.is_none() && self.query.is_empty() => self.back(),
            BareKey::Enter => {
                if let Some(prompt) = self.prompt {
                    self.submit_prompt(prompt);
                } else if let Some(item) = self.items().get(self.selected) {
                    let action = item.action.clone();
                    self.run(action);
                }
            }
            BareKey::Backspace if ctrl || key.has_modifiers(&[KeyModifier::Alt]) => {
                self.delete_word_backward();
            }
            BareKey::Char('w') if ctrl => self.delete_word_backward(),
            BareKey::Backspace => {
                if self.query.pop().is_none() && self.prompt.is_none() {
                    self.back();
                }
                self.selected = 0;
            }
            BareKey::Char(c) if !ctrl && !key.has_modifiers(&[KeyModifier::Alt]) => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => return false,
        }
        true
    }

    fn delete_word_backward(&mut self) {
        let boundary = |c: char| c.is_whitespace() || matches!(c, '-' | '_' | '/');
        while self.query.ends_with(boundary) {
            self.query.pop();
        }
        while self.query.chars().last().is_some_and(|c| !boundary(c)) {
            self.query.pop();
        }
        self.selected = 0;
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.items().len();
        if len == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
    }
}

fn render_item(item: &Item, selected: bool, cols: usize) -> String {
    let (bg, fg, dim) = if selected {
        ("\u{1b}[48;5;26m", "\u{1b}[38;5;231m", "\u{1b}[38;5;153m")
    } else {
        ("", "\u{1b}[38;5;252m", "\u{1b}[38;5;243m")
    };
    let right = match (item.hint.is_empty(), item.submenu) {
        (true, true) => "›".to_string(),
        (true, false) => String::new(),
        (false, true) => format!("{}  ›", item.hint),
        (false, false) => item.hint.clone(),
    };
    let right_len = right.chars().count();
    let avail = cols.saturating_sub(right_len + 4);
    let title = truncate(&item.title, avail);
    let detail_room = avail.saturating_sub(title.chars().count() + 2);
    let detail = if item.detail.is_empty() || detail_room < 4 {
        String::new()
    } else {
        format!("  {}", truncate(&item.detail, detail_room))
    };
    let used = 2 + title.chars().count() + detail.chars().count() + right_len + 2;
    let pad = cols.saturating_sub(used);
    format!(
        "{bg}  {fg}{title}{dim}{detail}{}{dim}{right}  {RESET}",
        " ".repeat(pad)
    )
}

/// Subsequence match; rewards consecutive runs and word-start hits.
fn fuzzy_score(query: &str, haystack: &str) -> Option<i64> {
    let hay: Vec<char> = haystack.to_lowercase().chars().collect();
    let mut score = 0i64;
    let mut pos = 0usize;
    let mut last: Option<usize> = None;
    for qc in query.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let found = hay[pos..].iter().position(|&c| c == qc)? + pos;
        score += 10;
        if last.map(|l| l + 1 == found).unwrap_or(false) {
            score += 15;
        }
        if found == 0 || !hay[found - 1].is_alphanumeric() {
            score += 20;
        }
        score -= (found - pos) as i64;
        last = Some(found);
        pos = found + 1;
    }
    Some(score)
}

/// Reads just enough of the Lua session specs for the shapes in ~/.config/rex/sessions:
/// `label = "…"`, `cwd = "…"` and one `{ command = { "prog", "arg" }, active = true }` per line.
fn parse_specs(out: &str) -> Vec<SessionSpec> {
    let mut chunks = out.split("\u{1e}\n");
    let home = chunks.next().unwrap_or("").trim().to_string();
    let expand = |p: String| match p.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => p,
    };
    chunks
        .filter_map(|chunk| {
            let mut label = None;
            let mut cwd = None;
            let mut tabs = Vec::new();
            for line in chunk.lines() {
                let line = line.trim();
                if let Some(rest) = line.split_once("command").map(|(_, r)| r) {
                    let inner = rest.split_once('{').and_then(|(_, r)| r.split_once('}')).map(|(i, _)| i);
                    let words = inner.map(quoted_strings).unwrap_or_default();
                    if !words.is_empty() {
                        tabs.push((words, line.contains("active") && line.contains("true")));
                    }
                } else if line.starts_with("label") && label.is_none() {
                    label = quoted_strings(line).into_iter().next();
                } else if line.starts_with("cwd") && cwd.is_none() {
                    cwd = quoted_strings(line).into_iter().next();
                }
            }
            Some(SessionSpec {
                label: label?,
                cwd: expand(cwd.unwrap_or_else(|| "~".into())),
                tabs,
            })
        })
        .collect()
}

fn quoted_strings(s: &str) -> Vec<String> {
    s.split('"').skip(1).step_by(2).map(str::to_string).collect()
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
