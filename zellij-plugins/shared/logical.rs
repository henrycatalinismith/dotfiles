//! Logical sessions: everything runs in one Zellij session, and a tab named
//! `{session}/{tab_id}` belongs to the logical session `{session}`. Tabs are created as
//! `{session}/` and get their id once Zellij has assigned it. Tabs without the prefix
//! (the dashboard) count as a session of their own.
#![allow(dead_code)]

use zellij_tile::prelude::*;

pub const SEP: char = '/';

const SIDEBAR_PANE: &str = r#"pane size=30 borderless=true {
            plugin location="file:~/.config/zellij/plugins/sidebar.wasm"
        }"#;

/// The logical session a tab belongs to.
pub fn session_of(tab_name: &str) -> &str {
    tab_name.split_once(SEP).map_or(tab_name, |(s, _)| s)
}

pub fn is_prefixed(tab_name: &str) -> bool {
    tab_name.contains(SEP)
}

/// Zellij's name for a tab nobody named, before the navigator claims it for a session.
pub fn is_default_name(tab_name: &str) -> bool {
    !is_prefixed(tab_name) && tab_name.starts_with("Tab #")
}

/// What a tab should be called. Zellij only assigns the id once the tab exists.
pub fn full_name(session: &str, tab_id: Option<usize>) -> String {
    match tab_id {
        Some(id) => format!("{session}{SEP}{id}"),
        None => format!("{session}{SEP}"),
    }
}

/// Puts each new tab's id after its session prefix.
fn number(session: &str, tab_ids: impl IntoIterator<Item = usize>) {
    for id in tab_ids {
        rename_tab_with_id(id as u64, full_name(session, Some(id)));
    }
}

/// Session names can't hold the separator, and both names end up in KDL strings.
pub fn clean(name: &str) -> String {
    name.trim().replace([SEP, '"', '\\'], "-")
}

/// Logical sessions in creation order (by their oldest tab), each with its tabs by position.
pub fn groups(tabs: &[TabInfo]) -> Vec<(String, Vec<&TabInfo>)> {
    let mut groups: Vec<(String, Vec<&TabInfo>)> = Vec::new();
    for t in tabs {
        let name = session_of(&t.name);
        match groups.iter_mut().find(|(n, _)| n == name) {
            Some((_, ts)) => ts.push(t),
            None => groups.push((name.to_string(), vec![t])),
        }
    }
    for (_, ts) in groups.iter_mut() {
        ts.sort_by_key(|t| t.position);
    }
    groups.sort_by_key(|(_, ts)| ts.iter().map(|t| t.tab_id).min());
    groups
}

/// The session of the tab you're looking at.
pub fn current(tabs: &[TabInfo]) -> Option<&str> {
    tabs.iter().find(|t| t.active).map(|t| session_of(&t.name))
}

pub fn exists(tabs: &[TabInfo], session: &str) -> bool {
    tabs.iter().any(|t| is_prefixed(&t.name) && session_of(&t.name) == session)
}

/// `session-1`, `session-2`, … whichever is free first.
pub fn fresh_name(tabs: &[TabInfo]) -> String {
    (1..).map(|n| format!("session-{n}")).find(|n| !exists(tabs, n)).unwrap()
}

/// Focuses the first tab of a session.
pub fn switch_to(tabs: &[TabInfo], session: &str) -> bool {
    let first = groups(tabs).into_iter().find(|(n, _)| n == session).and_then(|(_, ts)| ts.first().map(|t| t.position));
    match first {
        Some(position) => {
            switch_tab_to(position as u32 + 1);
            true
        }
        None => false,
    }
}

/// A blank tab in a session, with the sidebar from the startup layout's `new_tab_template`.
pub fn new_blank_tab(session: &str, cwd: Option<&str>) {
    number(session, new_tab(Some(full_name(session, None).as_str()), cwd));
}

/// A tab in a session running opencode.
pub fn new_opencode_tab(session: &str, cwd: Option<&str>) {
    let cwd = cwd.map(|c| format!(r#" cwd="{c}""#)).unwrap_or_default();
    let name = full_name(session, None);
    let ids = new_tabs_with_layout(&format!(
        r#"layout {{
    tab name="{name}"{cwd} focus=true {{
        pane split_direction="vertical" {{
            {SIDEBAR_PANE}
            pane command="opencode" focus=true
        }}
    }}
}}"#
    ));
    number(session, ids);
}

/// Switches to a session if it's running, or opens a session layout's tabs as that session.
pub fn open_session(tabs: &[TabInfo], session: &str, layout: &str, cwd: &str, home: &str) {
    if !switch_to(tabs, session) {
        number(session, new_tabs_with_layout(&spec_layout(layout, session, cwd, home)));
    }
}

/// Rewrites a session layout so its tabs are named into `session` and open in `cwd`.
pub fn spec_layout(layout: &str, session: &str, cwd: &str, home: &str) -> String {
    let mut out = String::new();
    for line in layout.lines() {
        let indent = &line[..line.len() - line.trim_start().len()];
        let trimmed = line.trim_start();
        let is_tab = trimmed
            .strip_prefix("tab")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '{']));
        let line = if is_tab {
            let mut rest = trimmed["tab".len()..].to_string();
            // Any name the layout gives the tab is replaced by the session prefix.
            if let Some(i) = rest.find(r#"name=""#) {
                let end = rest[i + 6..].find('"').map_or(rest.len(), |e| i + 6 + e + 1);
                rest.replace_range(i..end, &format!(r#"name="{}""#, full_name(session, None)));
            } else {
                rest.insert_str(0, &format!(r#" name="{}""#, full_name(session, None)));
            }
            if !rest.contains("cwd=") {
                rest.insert_str(0, &format!(r#" cwd="{cwd}""#));
            }
            format!("{indent}tab{rest}")
        } else {
            line.replace(r#"cwd "~"#, &format!(r#"cwd "{home}"#))
        };
        out.push_str(&line);
        out.push('\n');
    }
    out
}
