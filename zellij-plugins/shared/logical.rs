//! Projects: everything runs in one Zellij session, and a tab named
//! `{project}/{tab_id}` belongs to the logical project `{project}`. Tabs are created as
//! `{project}/` and get their id once Zellij has assigned it. Tabs without the prefix
//! (the dashboard) count as a project of their own.
#![allow(dead_code)]

use kdl::KdlNode;
use zellij_tile::prelude::*;

pub const SEP: char = '/';

const SIDEBAR_PANE: &str = r#"pane size=30 borderless=true {
            plugin location="file:~/.config/zellij/plugins/sidebar.wasm"
        }"#;

/// The logical project a tab belongs to.
pub fn project_of(tab_name: &str) -> &str {
    tab_name.split_once(SEP).map_or(tab_name, |(s, _)| s)
}

pub fn is_prefixed(tab_name: &str) -> bool {
    tab_name.contains(SEP)
}

/// Zellij's name for a tab nobody named, before the navigator claims it for a project.
pub fn is_default_name(tab_name: &str) -> bool {
    !is_prefixed(tab_name) && tab_name.starts_with("Tab #")
}

/// What a tab should be called. Zellij only assigns the id once the tab exists.
pub fn full_name(project: &str, tab_id: Option<usize>) -> String {
    match tab_id {
        Some(id) => format!("{project}{SEP}{id}"),
        None => format!("{project}{SEP}"),
    }
}

/// Puts each new tab's id after its project prefix.
fn number(project: &str, tab_ids: impl IntoIterator<Item = usize>) {
    for id in tab_ids {
        rename_tab_with_id(id as u64, full_name(project, Some(id)));
    }
}

/// Project names can't hold the separator, and both names end up in KDL strings.
pub fn clean(name: &str) -> String {
    name.trim().replace([SEP, '"', '\\'], "-")
}

/// Logical projects in creation order (by their oldest tab), each with its tabs by position.
pub fn groups(tabs: &[TabInfo]) -> Vec<(String, Vec<&TabInfo>)> {
    let mut groups: Vec<(String, Vec<&TabInfo>)> = Vec::new();
    for t in tabs {
        let name = project_of(&t.name);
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

/// The project of the tab you're looking at.
pub fn current(tabs: &[TabInfo]) -> Option<&str> {
    tabs.iter().find(|t| t.active).map(|t| project_of(&t.name))
}

pub fn exists(tabs: &[TabInfo], project: &str) -> bool {
    tabs.iter().any(|t| is_prefixed(&t.name) && project_of(&t.name) == project)
}

/// `project-1`, `project-2`, … whichever is free first.
pub fn fresh_name(tabs: &[TabInfo]) -> String {
    (1..).map(|n| format!("project-{n}")).find(|n| !exists(tabs, n)).unwrap()
}

/// Focuses the first tab of a project.
pub fn switch_to(tabs: &[TabInfo], project: &str) -> bool {
    let first = groups(tabs).into_iter().find(|(n, _)| n == project).and_then(|(_, ts)| ts.first().map(|t| t.position));
    match first {
        Some(position) => {
            switch_tab_to(position as u32 + 1);
            true
        }
        None => false,
    }
}

/// A blank tab in a project, with the sidebar from the startup layout's `new_tab_template`.
pub fn new_blank_tab(project: &str, cwd: Option<&str>) {
    number(project, new_tab(Some(full_name(project, None).as_str()), cwd));
}

/// A tab in a project running opencode.
pub fn new_opencode_tab(project: &str, cwd: Option<&str>) {
    let cwd = cwd.map(|c| format!(r#" cwd="{c}""#)).unwrap_or_default();
    let name = full_name(project, None);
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
    number(project, ids);
}

/// Switches to a project if it's running, or opens its tabs as that project.
pub fn open_project(tabs: &[TabInfo], project: &str, project_tabs: &[KdlNode], cwd: &str) {
    if !switch_to(tabs, project) {
        number(project, new_tabs_with_layout(&session_layout(&[(project_tabs, project, cwd)])));
    }
}

/// The sidebar templates every tab gets, as in `sidebar.kdl`.
const TAB_TEMPLATES: &str = r#"    default_tab_template {
        pane split_direction="vertical" {
            pane size=30 borderless=true {
                plugin location="file:~/.config/zellij/plugins/sidebar.wasm"
            }
            children
        }
    }
    new_tab_template {
        pane split_direction="vertical" {
            pane size=30 borderless=true {
                plugin location="file:~/.config/zellij/plugins/sidebar.wasm"
            }
            pane
        }
    }
"#;

/// A project's `tab` node, named into the project and opening in `cwd` (or a `cwd` of its
/// own, relative to the project's).
fn project_tab(tab: &KdlNode, project: &str, cwd: &str) -> KdlNode {
    let mut tab = tab.clone();
    tab.insert("name", full_name(project, None));
    let own = tab.get("cwd").and_then(|e| e.value().as_string()).map(str::to_string);
    let cwd = match own {
        Some(own) if own.starts_with('/') => own,
        Some(own) => format!("{}/{own}", cwd.trim_end_matches('/')),
        None => cwd.to_string(),
    };
    tab.insert("cwd", cwd);
    tab
}

/// One layout holding every project's tabs, in order, with the sidebar templates. Each
/// project is (its `tab` nodes, name, cwd). The first project's `focus=true` tab, or else
/// its first tab, gets focus.
pub fn session_layout(projects: &[(&[KdlNode], &str, &str)]) -> String {
    let mut tabs: Vec<KdlNode> = Vec::new();
    let mut focus = None;
    for (n, (project_tabs, project, cwd)) in projects.iter().enumerate() {
        for tab in project_tabs.iter() {
            let focused = tab.get("focus").and_then(|e| e.value().as_bool()) == Some(true);
            if n == 0 && focused && focus.is_none() {
                focus = Some(tabs.len());
            }
            let mut tab = project_tab(tab, project, cwd);
            // remove() compares identifiers with their source text, so it misses parsed ones.
            tab.entries_mut().retain(|e| e.name().map(|n| n.value()) != Some("focus"));
            tabs.push(tab);
        }
    }
    if let Some(tab) = tabs.get_mut(focus.unwrap_or(0)) {
        tab.insert("focus", true);
    }
    let mut out = format!("layout {{\n{TAB_TEMPLATES}");
    for mut tab in tabs {
        tab.fmt();
        for line in tab.to_string().trim().lines() {
            out.push_str(&format!("    {line}\n"));
        }
    }
    out.push_str("}\n");
    out
}

/// `base`, or `base 2`, `base 3`, … whichever no live session has.
pub fn unique_session_name(base: &str, live: &[String]) -> String {
    std::iter::once(base.to_string())
        .chain((2..).map(|n| format!("{base} {n}")))
        .find(|name| !live.contains(name))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kdl::KdlDocument;

    fn tabs(kdl: &str) -> Vec<KdlNode> {
        let doc: KdlDocument = kdl.parse().unwrap();
        doc.nodes().to_vec()
    }

    #[test]
    fn joins_projects_in_order() {
        let one = tabs(r#"tab { pane command="hx"; }
tab focus=true name="git" { pane command="sh" { args "-c" "echo '}'"; }; }"#);
        let two = tabs(r#"tab focus=true cwd="sub"; tab cwd="/abs""#);
        let layout = session_layout(&[(&one, "one", "/h/app"), (&two, "two", "/h/x/")]);
        let doc: KdlDocument = layout.parse().unwrap();
        let tabs: Vec<&KdlNode> = doc.nodes()[0].children().unwrap().nodes().iter().filter(|n| n.name().value() == "tab").collect();
        let prop = |n: &KdlNode, k: &str| n.get(k).map(|e| e.value().to_string());
        assert_eq!(tabs.len(), 4);
        assert_eq!(prop(tabs[0], "name").as_deref(), Some(r#""one/""#));
        assert_eq!(prop(tabs[0], "cwd").as_deref(), Some(r#""/h/app""#));
        assert_eq!(prop(tabs[0], "focus"), None);
        assert_eq!(prop(tabs[1], "focus").as_deref(), Some("true"));
        assert!(layout.contains("echo '}'"));
        assert_eq!(prop(tabs[2], "name").as_deref(), Some(r#""two/""#));
        assert_eq!(prop(tabs[2], "cwd").as_deref(), Some(r#""/h/x/sub""#));
        assert_eq!(prop(tabs[2], "focus"), None);
        assert_eq!(prop(tabs[3], "cwd").as_deref(), Some(r#""/abs""#));
        assert_eq!(layout.matches("default_tab_template").count(), 1);
    }

    #[test]
    fn focuses_first_tab_without_focus() {
        let one = tabs("tab; tab");
        let layout = session_layout(&[(&one, "one", "/h")]);
        assert_eq!(layout.matches("focus=true").count(), 1);
        assert!(layout.contains(r#"tab name="one/" cwd="/h" focus=true"#));
    }

    #[test]
    fn numbers_taken_session_names() {
        let live = vec!["work".to_string(), "work 2".to_string()];
        assert_eq!(unique_session_name("home", &live), "home");
        assert_eq!(unique_session_name("work", &live), "work 3");
    }
}
