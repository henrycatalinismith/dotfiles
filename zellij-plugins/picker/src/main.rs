//! A floating project picker. Every layout in the layout dir is a project, run as a session
//! of the same name: Enter switches to it if it's running and starts it otherwise.

use std::collections::BTreeMap;

use zellij_tile::prelude::*;

const RESET: &str = "\u{1b}[0m";

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Current,
    Running,
    Stopped,
}

#[derive(Clone, Debug)]
struct Project {
    name: String,
    layout: LayoutInfo,
    state: State,
}

#[derive(Default)]
struct Picker {
    projects: Vec<Project>,
    query: String,
    selected: usize,
}

register_plugin!(Picker);

impl ZellijPlugin for Picker {
    fn load(&mut self, _configuration: BTreeMap<String, String>) {
        request_permission(&[PermissionType::ReadApplicationState, PermissionType::ChangeApplicationState]);
        subscribe(&[EventType::SessionUpdate, EventType::Key, EventType::PermissionRequestResult]);
    }

    fn update(&mut self, event: Event) -> bool {
        match event {
            Event::SessionUpdate(sessions, _) => {
                self.projects = projects(&sessions);
                self.selected = self.selected.min(self.filtered().len().saturating_sub(1));
                true
            }
            Event::PermissionRequestResult(PermissionStatus::Granted) => {
                rename_plugin_pane(get_plugin_ids().plugin_id, "projects");
                false
            }
            Event::Key(key) => self.key(key),
            _ => false,
        }
    }

    fn render(&mut self, rows: usize, cols: usize) {
        let items = self.filtered();
        let query = if self.query.is_empty() {
            format!("\u{1b}[7m \u{1b}[27m\u{1b}[38;5;243m{}", truncate("Switch to project", cols.saturating_sub(5)))
        } else {
            let room = cols.saturating_sub(5);
            let len = self.query.chars().count();
            let shown: String = self.query.chars().skip(len.saturating_sub(room)).collect();
            format!("\u{1b}[38;5;255m{shown}\u{1b}[7m \u{1b}[27m")
        };
        println!(" \u{1b}[38;5;245m\u{f002}  {query}{RESET}");
        println!("\u{1b}[38;5;240m{}{RESET}", "─".repeat(cols));
        let list_rows = rows.saturating_sub(2);
        let start = (self.selected + 1).saturating_sub(list_rows);
        for (i, p) in items.iter().enumerate().skip(start).take(list_rows) {
            println!("{}", render_item(p, i == self.selected, cols));
        }
        if items.is_empty() {
            println!(" \u{1b}[38;5;243mNo matches{RESET}");
        }
    }
}

impl Picker {
    fn filtered(&self) -> Vec<&Project> {
        filter(&self.projects, &self.query)
    }

    fn key(&mut self, key: KeyWithModifier) -> bool {
        let ctrl = key.has_modifiers(&[KeyModifier::Ctrl]);
        let alt = key.has_modifiers(&[KeyModifier::Alt]);
        let len = self.filtered().len();
        match key.bare_key {
            BareKey::Esc => close_self(),
            BareKey::Char('c') if ctrl => close_self(),
            BareKey::Down => self.move_selection(1, len),
            BareKey::Up => self.move_selection(-1, len),
            BareKey::Char('n') if ctrl => self.move_selection(1, len),
            BareKey::Char('p') if ctrl => self.move_selection(-1, len),
            BareKey::Enter => {
                if let Some(p) = self.filtered().get(self.selected) {
                    open(p);
                }
            }
            BareKey::Char('u') if ctrl => self.set_query(String::new()),
            BareKey::Char('w') if ctrl => self.delete_word_backward(),
            BareKey::Backspace if ctrl || alt => self.delete_word_backward(),
            BareKey::Backspace => {
                let mut q = self.query.clone();
                q.pop();
                self.set_query(q);
            }
            BareKey::Char(c) if !ctrl && !alt && !key.has_modifiers(&[KeyModifier::Super]) => {
                let q = format!("{}{c}", self.query);
                self.set_query(q);
            }
            _ => return false,
        }
        true
    }

    fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected = 0;
    }

    fn move_selection(&mut self, delta: isize, len: usize) {
        if len > 0 {
            self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
        }
    }

    fn delete_word_backward(&mut self) {
        let boundary = |c: char| c.is_whitespace() || matches!(c, '-' | '_' | '/');
        let mut q = self.query.clone();
        while q.ends_with(boundary) {
            q.pop();
        }
        while q.chars().last().is_some_and(|c| !boundary(c)) {
            q.pop();
        }
        self.set_query(q);
    }
}

fn open(p: &Project) {
    match p.state {
        State::Current => {}
        State::Running => switch_session(Some(&p.name)),
        State::Stopped => switch_session_with_layout(Some(&p.name), p.layout.clone(), None),
    }
    close_self();
}

/// One project per layout file, alphabetical, marked with whether its session is running.
fn projects(sessions: &[SessionInfo]) -> Vec<Project> {
    let Some(layouts) = sessions.iter().find(|s| s.is_current_session).or(sessions.first()).map(|s| &s.available_layouts)
    else {
        return Vec::new();
    };
    let mut out: Vec<Project> = layouts
        .iter()
        .filter(|l| matches!(l, LayoutInfo::File(..)))
        .map(|l| {
            let name = l.name().to_string();
            let state = match sessions.iter().find(|s| s.name == name) {
                Some(s) if s.is_current_session => State::Current,
                Some(_) => State::Running,
                None => State::Stopped,
            };
            Project { name, layout: l.clone(), state }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

fn filter<'a>(projects: &'a [Project], query: &str) -> Vec<&'a Project> {
    if query.is_empty() {
        return projects.iter().collect();
    }
    let mut scored: Vec<(i64, &Project)> =
        projects.iter().filter_map(|p| fuzzy_score(query, &p.name).map(|s| (s, p))).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().map(|(_, p)| p).collect()
}

fn render_item(p: &Project, selected: bool, cols: usize) -> String {
    let (bg, fg, dim) = if selected {
        ("\u{1b}[48;2;0;43;54m", "\u{1b}[1;38;5;255m", "\u{1b}[22;38;5;247m")
    } else {
        ("", "\u{1b}[38;5;252m", "\u{1b}[38;5;243m")
    };
    let hint = match p.state {
        State::Current => "current",
        State::Running => "running",
        State::Stopped => "",
    };
    let hint_len = hint.chars().count();
    let title = truncate(&p.name, cols.saturating_sub(hint_len + 3));
    let pad = cols.saturating_sub(title.chars().count() + hint_len + 2);
    format!("{bg} {fg}{title}{}{dim}{hint} {RESET}", " ".repeat(pad))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, current: bool, layouts: &[&str]) -> SessionInfo {
        SessionInfo {
            name: name.into(),
            is_current_session: current,
            available_layouts: layouts
                .iter()
                .map(|l| LayoutInfo::File(l.to_string(), Default::default()))
                .chain([LayoutInfo::BuiltIn("default".into())])
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn lists_layouts_alphabetically_with_session_state() {
        let layouts = ["journal", "dotfiles", "home"];
        let sessions = [session("dotfiles", true, &layouts), session("home", false, &layouts), session("random", false, &layouts)];
        let got: Vec<(String, State)> = projects(&sessions).into_iter().map(|p| (p.name, p.state)).collect();
        assert_eq!(
            got,
            vec![
                ("dotfiles".into(), State::Current),
                ("home".into(), State::Running),
                ("journal".into(), State::Stopped),
            ]
        );
    }

    #[test]
    fn filters_fuzzily() {
        let sessions = [session("x", true, &["config", "dotfiles", "journal"])];
        let ps = projects(&sessions);
        let names: Vec<&str> = filter(&ps, "dtf").iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["dotfiles"]);
        assert_eq!(filter(&ps, "").len(), 3);
    }
}
