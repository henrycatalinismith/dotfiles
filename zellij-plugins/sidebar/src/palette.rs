//! The command palette, drawn in place of the project list while it's open.

use zellij_tile::prelude::*;

use crate::{truncate, RESET};

/// Prints $HOME, then each project layout's name and contents, preceded by an ASCII
/// record separator line. dashboard and sidebar are layouts but not projects.
pub const SPECS_SCRIPT: &str = r#"printf '%s\n' "$HOME"; for f in "$HOME"/.config/zellij/layouts/*.kdl; do n=$(basename "$f" .kdl); case "$n" in dashboard|sidebar) continue;; esac; [ -f "$f" ] && printf '\036\n%s\n' "$n" && cat "$f"; done"#;

#[derive(Clone, PartialEq)]
pub enum Action {
    ChangeProject,
    RenameProject,
    NewProject,
    BlankProject,
    NewTab,
    CloseTab,
    NewFloatingPane,
    CloseProject,
    SwitchProject(String),
    NewSession,
    OpenSession,
    RenameSession,
    SwitchSession(String),
    SwitchTab(usize),
    StartProject(usize),
}

/// A project layout from ~/.config/zellij/layouts/*.kdl.
#[derive(Clone)]
pub struct ProjectSpec {
    pub label: String,
    pub cwd: String,
    pub layout: String,
}

#[derive(Clone)]
pub struct Item {
    pub title: String,
    pub detail: String,
    pub hint: String,
    pub submenu: bool,
    pub action: Action,
}

impl Item {
    pub fn new(title: &str, hint: &str, submenu: bool, action: Action) -> Self {
        Item { title: title.into(), detail: String::new(), hint: hint.into(), submenu, action }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Page {
    #[default]
    Root,
    Projects,
    NewProject,
    Sessions,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Prompt {
    RenameProject,
    RenameSession,
}

/// What a key press asks the sidebar to do; text editing is handled here.
pub enum Input {
    Back,
    Close,
    Move(isize),
    Submit,
    OpenSubmenu,
    Edited,
    Ignored,
}

#[derive(Default)]
pub struct Palette {
    pub page: Page,
    pub prompt: Option<Prompt>,
    pub query: String,
    pub selected: usize,
    /// Index of the first item drawn on the last render, for mapping clicks to items.
    pub list_start: usize,
    /// How many items fit in the box on the last render.
    list_rows: usize,
    /// Cmd+A selected the whole query; the next edit replaces it.
    all_selected: bool,
}

impl Palette {
    pub fn open_page(&mut self, page: Page) {
        self.page = page;
        self.query.clear();
        self.selected = 0;
    }

    pub fn open_prompt(&mut self, prompt: Prompt, value: String) {
        self.prompt = Some(prompt);
        self.query = value;
    }

    /// Fuzzy-filters and ranks items by the query.
    pub fn filter(&self, mut items: Vec<Item>) -> Vec<Item> {
        if self.query.is_empty() {
            return items;
        }
        let mut scored: Vec<(i64, Item)> = items
            .drain(..)
            .filter_map(|it| {
                let hay = format!("{} {}", it.title, it.detail);
                fuzzy_score(&self.query, &hay).map(|s| (s, it))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored.into_iter().map(|(_, it)| it).collect()
    }

    pub fn move_selection(&mut self, delta: isize, len: usize) {
        if len == 0 {
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(len as isize) as usize;
    }

    /// Maps a pane line to an item index. Above the list are the sidebar box's top edge, the
    /// input and the divider.
    pub fn item_at(&self, line: isize, len: usize) -> Option<usize> {
        if self.prompt.is_some() || line < 3 || line as usize >= 3 + self.list_rows {
            return None;
        }
        let index = self.list_start + (line - 3) as usize;
        (index < len).then_some(index)
    }

    pub fn key(&mut self, key: &KeyWithModifier) -> Input {
        let ctrl = key.has_modifiers(&[KeyModifier::Ctrl]);
        let alt = key.has_modifiers(&[KeyModifier::Alt]);
        if key.has_modifiers(&[KeyModifier::Super]) {
            if key.bare_key == BareKey::Char('a') && !self.query.is_empty() {
                self.all_selected = true;
                return Input::Edited;
            }
            return Input::Ignored;
        }
        if std::mem::take(&mut self.all_selected) {
            match key.bare_key {
                BareKey::Backspace | BareKey::Delete => {
                    self.query.clear();
                    self.selected = 0;
                    return Input::Edited;
                }
                BareKey::Char(_) if !ctrl && !alt => self.query.clear(),
                _ => {}
            }
        }
        match key.bare_key {
            BareKey::Esc => Input::Back,
            BareKey::Char('c') if ctrl => Input::Close,
            BareKey::Down => Input::Move(1),
            BareKey::Up => Input::Move(-1),
            BareKey::Char('n') if ctrl => Input::Move(1),
            BareKey::Char('p') if ctrl => Input::Move(-1),
            BareKey::Char('u') if ctrl => {
                self.query.clear();
                self.selected = 0;
                Input::Edited
            }
            BareKey::Right if self.prompt.is_none() => Input::OpenSubmenu,
            BareKey::Left if self.prompt.is_none() && self.query.is_empty() => Input::Back,
            BareKey::Enter => Input::Submit,
            BareKey::Backspace if ctrl || alt => {
                self.delete_word_backward();
                Input::Edited
            }
            BareKey::Char('w') if ctrl => {
                self.delete_word_backward();
                Input::Edited
            }
            BareKey::Backspace => {
                self.selected = 0;
                if self.query.pop().is_none() && self.prompt.is_none() {
                    Input::Back
                } else {
                    Input::Edited
                }
            }
            BareKey::Char(c) if !ctrl && !alt => {
                self.query.push(c);
                self.selected = 0;
                Input::Edited
            }
            _ => Input::Ignored,
        }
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

    pub fn title(&self) -> &'static str {
        match (self.prompt, self.page) {
            (Some(Prompt::RenameProject), _) => "rename project",
            (Some(Prompt::RenameSession), _) => "rename session",
            (_, Page::Projects) => "switch project",
            (_, Page::Sessions) => "switch session",
            (_, Page::NewProject) => "new project",
            _ => "command palette",
        }
    }

    /// Draws the palette's `rows` lines inside the sidebar's box, in the `border` colour.
    pub fn render(&mut self, items: &[Item], border: &str, rows: usize, cols: usize) -> Vec<String> {
        let inner = cols.saturating_sub(2);
        let placeholder = match (self.prompt, self.page) {
            (Some(Prompt::RenameProject), _) => "New project name",
            (Some(Prompt::RenameSession), _) => "New session name",
            (_, Page::Projects) => "Switch to project",
            (_, Page::Sessions) => "Switch to session",
            (_, Page::NewProject) => "Start project",
            _ => "Search",
        };
        let icon = if self.prompt.is_some() { "\u{f040}" } else { "\u{f002}" };
        // " X  " before the text and the cursor cell after it.
        let room = inner.saturating_sub(5);
        let (input, input_len) = if self.query.is_empty() {
            let text = truncate(placeholder, room);
            let len = 1 + text.chars().count();
            (format!("\u{1b}[7m \u{1b}[27m\u{1b}[38;5;243m{text}"), len)
        } else {
            // Keep the end of a long query in view, where you're typing.
            let len = self.query.chars().count();
            let shown: String = self.query.chars().skip(len.saturating_sub(room)).collect();
            let shown_len = shown.chars().count();
            if self.all_selected {
                (format!("\u{1b}[38;5;255;48;2;0;43;54m{shown}\u{1b}[49m"), shown_len)
            } else {
                (format!("\u{1b}[38;5;255m{shown}\u{1b}[7m \u{1b}[27m"), shown_len + 1)
            }
        };
        let side = |content: String, len: usize| {
            let pad = " ".repeat(inner.saturating_sub(len));
            format!("{border}│{RESET}{content}{RESET}{pad}{border}│{RESET}")
        };
        let mut out = vec![
            side(format!(" \u{1b}[38;5;245m{icon}  {input}"), 4 + input_len),
            format!("{border}├{}┤{RESET}", "─".repeat(inner)),
        ];

        // The input and divider above.
        self.list_rows = rows.saturating_sub(2);
        if self.prompt.is_some() {
            let hint = truncate("Enter to rename · Esc to go back", inner.saturating_sub(1));
            let len = 1 + hint.chars().count();
            out.push(side(format!(" \u{1b}[38;5;243m{hint}"), len));
        } else {
            let start = if self.selected >= self.list_rows { self.selected + 1 - self.list_rows } else { 0 };
            self.list_start = start;
            for (i, item) in items.iter().enumerate().skip(start).take(self.list_rows) {
                out.push(format!(
                    "{border}│{RESET}{}{border}│{RESET}",
                    render_item(item, i == self.selected, inner)
                ));
            }
            if items.is_empty() {
                out.push(side(" \u{1b}[38;5;243mNo matches".into(), 11));
            }
        }
        out.truncate(rows);
        out
    }
}

fn render_item(item: &Item, selected: bool, cols: usize) -> String {
    let (bg, fg, dim) = if selected {
        // Matches the sidebar's highlighted row and lazygit's darkstar selectedLineBgColor.
        ("\u{1b}[48;2;0;43;54m", "\u{1b}[1;38;5;255m", "\u{1b}[22;38;5;247m")
    } else {
        ("", "\u{1b}[38;5;252m", "\u{1b}[38;5;243m")
    };
    let right = match (item.hint.is_empty(), item.submenu) {
        (true, true) => "›".to_string(),
        (true, false) => String::new(),
        (false, true) => format!("{} ›", item.hint),
        (false, false) => item.hint.clone(),
    };
    let right_len = right.chars().count();
    let avail = cols.saturating_sub(right_len + 3);
    let title = truncate(&item.title, avail);
    let detail_room = avail.saturating_sub(title.chars().count() + 1);
    let detail = if item.detail.is_empty() || detail_room < 4 {
        String::new()
    } else {
        format!(" {}", truncate(&item.detail, detail_room))
    };
    let used = 1 + title.chars().count() + detail.chars().count() + right_len + 1;
    let pad = cols.saturating_sub(used);
    format!("{bg} {fg}{title}{dim}{detail}{}{dim}{right} {RESET}", " ".repeat(pad))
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

/// Takes $HOME, then each layout's name, contents and first `cwd "…"` line, which is the
/// layout-wide one.
pub fn parse_specs(out: &str) -> (String, Vec<ProjectSpec>) {
    let mut chunks = out.split("\u{1e}\n");
    let home = chunks.next().unwrap_or("").trim().to_string();
    let expand = |p: String| match p.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => p,
    };
    let specs = chunks
        .map(|chunk| {
            let (label, layout) = chunk.split_once('\n').unwrap_or((chunk, ""));
            let cwd = layout
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with("cwd "))
                .and_then(|l| l.split('"').nth(1).map(str::to_string));
            ProjectSpec {
                label: label.trim().to_string(),
                cwd: expand(cwd.unwrap_or_else(|| "~".into())),
                layout: layout.to_string(),
            }
        })
        .collect();
    (home, specs)
}
