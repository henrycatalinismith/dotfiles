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

fn prop(node: &KdlNode, key: &str) -> Option<String> {
    node.get(key).and_then(|e| e.value().as_string()).map(str::to_string)
}

/// remove() compares identifiers with their source text, so it misses parsed ones.
fn drop_props(node: &mut KdlNode, keys: &[&str]) {
    node.entries_mut().retain(|e| !e.name().is_some_and(|n| keys.contains(&n.value())));
}

fn set_prop(node: &mut KdlNode, key: &str, value: String) {
    drop_props(node, &[key]);
    node.insert(key, value);
}

fn is_named(node: &KdlNode, name: &str) -> bool {
    node.name().value() == name
}

/// `path` resolved against `base` if it's relative.
fn absolute(path: &str, base: &str) -> String {
    if path.starts_with('/') || base.is_empty() {
        path.to_string()
    } else {
        format!("{}/{path}", base.trim_end_matches('/'))
    }
}

/// `path` as a project file should give it: nothing if it's `base`, relative if it's inside.
fn relative(path: &str, base: &str) -> Option<String> {
    let base = base.trim_end_matches('/');
    if path.trim_end_matches('/') == base {
        return None;
    }
    Some(path.strip_prefix(&format!("{base}/")).unwrap_or(path).to_string())
}

/// Whether a dumped pane is a tab's sidebar.
fn is_sidebar(pane: &KdlNode) -> bool {
    pane.children().is_some_and(|c| {
        c.nodes().iter().any(|n| is_named(n, "plugin") && prop(n, "location").is_some_and(|l| l.contains("sidebar.wasm")))
    })
}

/// A command pane as a project file gives it: program name, args, and whether it starts
/// suspended.
#[derive(Clone, Debug, PartialEq)]
pub struct SpecCommand {
    pub program: String,
    pub args: Vec<String>,
    pub suspended: bool,
    pub name: Option<String>,
}

fn args_of(pane: &KdlNode) -> Vec<String> {
    pane.children()
        .and_then(|c| c.get("args"))
        .map(|a| a.entries().iter().filter(|e| e.name().is_none()).filter_map(|e| e.value().as_string().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// Every command pane in a project's `tab` nodes, at any depth.
pub fn spec_commands(tabs: &[KdlNode]) -> Vec<SpecCommand> {
    fn walk(node: &KdlNode, out: &mut Vec<SpecCommand>) {
        if is_named(node, "pane") {
            if let Some(command) = prop(node, "command") {
                let suspended = node.children().and_then(|c| c.get("start_suspended")).and_then(|n| n.entries().first()).and_then(|e| e.value().as_bool()) == Some(true);
                out.push(SpecCommand { program: command.rsplit('/').next().unwrap_or(&command).to_string(), args: args_of(node), suspended, name: prop(node, "name") });
            }
        }
        for child in node.children().map(|c| c.nodes()).unwrap_or_default() {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    for tab in tabs {
        walk(tab, &mut out);
    }
    out
}

/// Tidies a dumped pane for a project file. Commands keep only the program's name, cwds
/// become relative to the project, and the dump's own state (sizes of a lone pane aside)
/// goes. Args, start_suspended and a pane name survive only when `known` (the project file's own
/// command panes) has the same program with the same args. A split left holding a single
/// pane once the sidebar is gone becomes that pane.
fn saved_pane(mut pane: KdlNode, layout_cwd: &str, project_cwd: &str, known: &[SpecCommand]) -> KdlNode {
    drop_props(&mut pane, &["default_bg", "default_fg", "focus", "name"]);
    let mut keep: Option<&SpecCommand> = None;
    if let Some(command) = prop(&pane, "command") {
        let program = command.rsplit('/').next().unwrap_or(&command).to_string();
        let args = args_of(&pane);
        keep = known.iter().find(|k| !k.args.is_empty() && k.program == program && k.args == args);
        set_prop(&mut pane, "command", program);
        if let Some(name) = keep.and_then(|k| k.name.clone()) {
            pane.insert("name", name);
        }
    }
    match prop(&pane, "cwd").map(|c| absolute(&c, layout_cwd)).and_then(|c| relative(&c, project_cwd)) {
        Some(cwd) => set_prop(&mut pane, "cwd", cwd),
        None => drop_props(&mut pane, &["cwd"]),
    }
    if let Some(children) = pane.children_mut().as_mut() {
        let nodes = std::mem::take(children.nodes_mut());
        *children.nodes_mut() = nodes
            .into_iter()
            .filter(|n| {
                !(is_named(n, "args") && keep.is_none())
                    && !(is_named(n, "start_suspended") && !keep.is_some_and(|k| k.suspended))
                    && !is_sidebar(n)
            })
            .map(|n| if is_named(&n, "pane") { saved_pane(n, layout_cwd, project_cwd, known) } else { n })
            .collect();
    }
    let children: Vec<KdlNode> = pane.children().map(|c| c.nodes().to_vec()).unwrap_or_default();
    if children.is_empty() {
        *pane.children_mut() = None;
    }
    let only_split = pane.entries().iter().all(|e| e.name().is_some_and(|n| n.value() == "split_direction"));
    if only_split && children.len() == 1 && is_named(&children[0], "pane") {
        let mut inner = children[0].clone();
        drop_props(&mut inner, &["size"]);
        let size = pane.get("size").cloned();
        if let Some(size) = size {
            inner.entries_mut().push(size);
        }
        return inner;
    }
    pane
}

/// A tab from `dump_session_layout_for_tab`, as a project file's `tab` node.
pub fn saved_tab(dump: &str, project_cwd: &str, focused: bool, known: &[SpecCommand]) -> Option<KdlNode> {
    let doc: kdl::KdlDocument = dump.parse().ok()?;
    let layout = doc.get("layout")?;
    let layout_cwd = layout.children()?.get("cwd").and_then(|n| n.entries().first()).and_then(|e| e.value().as_string()).unwrap_or("").to_string();
    let mut tab = layout.children()?.nodes().iter().find(|n| is_named(n, "tab"))?.clone();
    drop_props(&mut tab, &["name", "focus", "hide_floating_panes"]);
    let explicit = prop(&tab, "cwd").map(|c| absolute(&c, &layout_cwd));
    let tab_cwd = explicit.clone().unwrap_or(layout_cwd);
    drop_props(&mut tab, &["cwd"]);
    if let Some(cwd) = explicit.and_then(|c| relative(&c, project_cwd)) {
        tab.insert("cwd", cwd);
    }
    if let Some(children) = tab.children_mut().as_mut() {
        let nodes = std::mem::take(children.nodes_mut());
        *children.nodes_mut() = nodes
            .into_iter()
            .filter(|n| is_named(n, "pane") && !is_sidebar(n))
            .map(|n| {
                let mut pane = saved_pane(n, &tab_cwd, project_cwd, known);
                drop_props(&mut pane, &["size"]);
                pane
            })
            .collect();
        // A tab holding one plain pane that's only a split is just that split.
        let nodes = children.nodes_mut();
        if nodes.len() == 1 && nodes[0].entries().is_empty() {
            if let Some(inner) = nodes[0].children().map(|c| c.nodes().to_vec()) {
                *nodes = inner;
            }
        }
    }
    if focused {
        tab.insert("focus", true);
    }
    Some(tab)
}

/// A project file. `cwd` is written as given, so `~/…` stays readable.
pub fn project_file(cwd: &str, tabs: &[KdlNode]) -> String {
    let mut out = format!("project {{\n    cwd {}\n", kdl::KdlValue::String(cwd.to_string()));
    for tab in tabs {
        let mut tab = tab.clone();
        tab.fmt();
        for line in tab.to_string().trim().lines() {
            out.push_str(&format!("    {line}\n"));
        }
    }
    out.push_str("}\n");
    out
}

/// A session template opening `projects` in order.
pub fn session_file(projects: &[String]) -> String {
    let mut out = String::from("session {\n");
    for p in projects {
        out.push_str(&format!("    project {}\n", kdl::KdlValue::String(p.clone())));
    }
    out.push_str("}\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use kdl::KdlDocument;

    const DUMP: &str = r##"layout {
    cwd "/h"
    tab name="home/0" focus=true hide_floating_panes=true {
        pane split_direction="vertical" {
            pane size=30 borderless=true {
                plugin location="file:/h/.config/zellij/plugins/sidebar.wasm"
            }
            pane size="50%"
            pane command="/opt/homebrew/bin/opencode" cwd="app/src" focus=true size="50%" {
                args "-s" "ses_1"
                start_suspended true
            }
        }
    }
    new_tab_template {
        pane
    }
}"##;

    #[test]
    fn saves_a_split_tab() {
        let tab = saved_tab(DUMP, "/h/app", true, &[]).unwrap();
        let file = project_file("~/app", &[tab]);
        assert_eq!(
            file,
            r#"project {
    cwd "~/app"
    tab focus=true {
        pane split_direction="vertical" {
            pane size="50%"
            pane size="50%" command="opencode" cwd="src"
        }
    }
}
"#
        );
        let doc: KdlDocument = file.parse().unwrap();
        assert!(doc.get("project").is_some());
    }

    #[test]
    fn unwraps_a_lone_pane() {
        let dump = r##"layout {
    cwd "/h"
    tab name="x/1" {
        pane split_direction="vertical" {
            pane command="hx" cwd="app" default_bg="#05181d" {
                start_suspended true
            }
        }
    }
}"##;
        let tab = saved_tab(dump, "/h/app", false, &[]).unwrap();
        assert_eq!(project_file("~/app", &[tab]), "project {\n    cwd \"~/app\"\n    tab {\n        pane command=\"hx\"\n    }\n}\n");
    }

    #[test]
    fn lifts_a_plain_split_into_the_tab() {
        let dump = r#"layout {
    cwd "/h/app"
    tab name="x/1" {
        pane split_direction="vertical" {
            pane size=30 borderless=true {
                plugin location="file:/h/.config/zellij/plugins/sidebar.wasm"
            }
            pane {
                pane size="50%"
                pane command="lazygit" size="50%"
            }
        }
    }
}"#;
        let tab = saved_tab(dump, "/h/app", false, &[]).unwrap();
        assert_eq!(
            project_file("~/app", &[tab]),
            "project {\n    cwd \"~/app\"\n    tab {\n        pane size=\"50%\"\n        pane size=\"50%\" command=\"lazygit\"\n    }\n}\n"
        );
    }

    #[test]
    fn keeps_args_the_project_file_had() {
        let known = spec_commands(&tabs(
            r#"tab { pane command="dotnet" name="api" { args "watch" "run"; start_suspended true; }; }
tab { pane command="opencode"; }"#,
        ));
        let dump = r##"layout {
    cwd "/h/app"
    tab name="x/1" {
        pane split_direction="vertical" {
            pane size=30 borderless=true {
                plugin location="file:/h/.config/zellij/plugins/sidebar.wasm"
            }
            pane split_direction="horizontal" {
                pane command="/usr/local/bin/dotnet" size="50%" {
                    args "watch" "run"
                    start_suspended true
                }
                pane command="/opt/homebrew/bin/opencode" name="OC | x" size="50%" {
                    args "-s" "ses_1"
                    start_suspended true
                }
            }
        }
    }
}"##;
        let tab = saved_tab(dump, "/h/app", false, &known).unwrap();
        let file = project_file("~/app", &[tab]);
        assert!(file.contains(r#"args "watch" "run""#), "{file}");
        assert_eq!(file.matches("start_suspended").count(), 1, "{file}");
        assert!(!file.contains("ses_1"), "{file}");
        assert!(file.contains(r#"name="api""#), "{file}");
        assert_eq!(file.matches("name=").count(), 1, "{file}");
    }

    #[test]
    fn writes_session_files() {
        assert_eq!(session_file(&["a".into(), "b c".into()]), "session {\n    project \"a\"\n    project \"b c\"\n}\n");
    }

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
