//! `cobalt-uia`: drive any AccessKit app (Cobalt on GPUI) through Windows UI Automation, so
//! checks run against the real window the way a person uses it.
//!
//! ```text
//! cobalt-uia [--pid N | --title TEXT] <verb> [args…]
//! cobalt-uia [--pid N | --title TEXT] batch        # one command per line on stdin, one JSON reply per line
//! ```
//!
//! A selector is `key=value` pairs joined by `;`: `role=button;name=Run`, `name~=status`
//! (contains, any case), `name^=SQLQuery` (starts with), `id=grid-a` (automation id), `nth=1`
//! (0-based among matches), `within=Servers` (search under the first element whose name contains
//! this). Roles are UI Automation control types in lower case: `button`, `edit`, `treeitem`,
//! `tabitem`, `checkbox`, `dataitem`, `datagrid`, `statusbar`, `text`, `menuitem`, `combobox`.
//!
//! Verbs: `windows`, `tree [sel] [depth]`, `find <sel>`, `invoke <sel>`, `click <sel> [right|double]`,
//! `set <sel> <text>`, `type <text>`, `keys <keys>` (uiautomation syntax: `{ctrl}a`, `{enter}`),
//! `value <sel>`, `toggle <sel>`, `expand <sel>`, `collapse <sel>`, `select <sel>`, `focus <sel>`,
//! `rows <sel> [max]` (descendant names, for grids and lists), `wait <sel> [ms]`, `gone <sel> [ms]`,
//! `shot <path.png> [sel]`, `try <command…>` (never fails). Every reply is one JSON object with `ok`.

#[cfg(not(windows))]
fn main() {
    eprintln!("cobalt-uia drives Windows UI Automation and runs on Windows only.");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    win::main();
}

/// Splits a command line: whitespace separates, double quotes group, `\"` escapes a quote.
#[cfg_attr(not(windows), allow(dead_code))]
fn split_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
                any = true;
            }
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// A parsed selector.
#[derive(Debug, Default, Clone, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
struct Selector {
    role: Option<String>,
    name: Option<String>,
    contains: Option<String>,
    prefix: Option<String>,
    id: Option<String>,
    nth: Option<usize>,
    within: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Selector {
    fn parse(text: &str) -> Result<Self, String> {
        let mut s = Selector::default();
        for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = if let Some(v) = part.strip_prefix("name~=") {
                ("name~", v)
            } else if let Some(v) = part.strip_prefix("name^=") {
                ("name^", v)
            } else {
                part.split_once('=').ok_or_else(|| format!("selector part {part:?} needs key=value"))?
            };
            let v = v.to_string();
            match k {
                "role" => s.role = Some(v.to_ascii_lowercase()),
                "name" => s.name = Some(v),
                "name~" => s.contains = Some(v.to_lowercase()),
                "name^" => s.prefix = Some(v),
                "id" => s.id = Some(v),
                "nth" => s.nth = Some(v.parse().map_err(|_| format!("nth must be a number, not {v:?}"))?),
                "within" => s.within = Some(v.to_lowercase()),
                _ => return Err(format!("unknown selector key {k:?} (role, name, name~, name^, id, nth, within)")),
            }
        }
        Ok(s)
    }

    fn matches(&self, role: &str, name: &str, id: &str) -> bool {
        self.role.as_deref().is_none_or(|r| r == role)
            && self.name.as_deref().is_none_or(|n| n == name)
            && self.contains.as_deref().is_none_or(|c| name.to_lowercase().contains(c))
            && self.prefix.as_deref().is_none_or(|p| name.starts_with(p))
            && self.id.as_deref().is_none_or(|i| i == id)
    }
}

#[cfg(windows)]
mod capture;

#[cfg(windows)]
mod win {
    use super::{split_line, Selector};
    use serde_json::{json, Value};
    use std::io::BufRead;
    use std::time::{Duration, Instant};
    use uiautomation::patterns::*;
    use uiautomation::types::{ExpandCollapseState, ToggleState, TreeScope};
    use uiautomation::{UIAutomation, UIElement};

    struct Target {
        pid: Option<u32>,
        title: Option<String>,
    }

    struct Driver {
        ua: UIAutomation,
        target: Target,
    }

    fn role_of(e: &UIElement) -> String {
        e.get_control_type().map(|t| format!("{t:?}").to_ascii_lowercase()).unwrap_or_default()
    }

    fn props(e: &UIElement) -> Value {
        let rect = e.get_bounding_rectangle().ok().map(|r| json!([r.get_left(), r.get_top(), r.get_width(), r.get_height()]));
        let mut v = json!({
            "role": role_of(e),
            "name": e.get_name().unwrap_or_default(),
            "id": e.get_automation_id().unwrap_or_default(),
            "enabled": e.is_enabled().unwrap_or(false),
            "focused": e.has_keyboard_focus().unwrap_or(false),
            "rect": rect,
        });
        let o = v.as_object_mut().unwrap();
        if let Ok(p) = e.get_pattern::<UIValuePattern>() {
            if let Ok(val) = p.get_value() {
                o.insert("value".into(), json!(val));
            }
        }
        if let Ok(p) = e.get_pattern::<UITogglePattern>() {
            if let Ok(s) = p.get_toggle_state() {
                o.insert("toggled".into(), json!(s == ToggleState::On));
            }
        }
        if let Ok(p) = e.get_pattern::<UIExpandCollapsePattern>() {
            if let Ok(s) = p.get_state() {
                o.insert("expanded".into(), json!(matches!(s, ExpandCollapseState::Expanded | ExpandCollapseState::PartiallyExpanded)));
            }
        }
        if let Ok(p) = e.get_pattern::<UISelectionItemPattern>() {
            if let Ok(s) = p.is_selected() {
                o.insert("selected".into(), json!(s));
            }
        }
        v
    }

    impl Driver {
        fn window(&self) -> Result<UIElement, String> {
            let all = match self.target.pid {
                // asking for every window on the desktop waits on any program that hangs
                Some(p) => crate::capture::handles_of(p).into_iter().filter_map(|h| self.ua.element_from_handle(h.into()).ok()).collect(),
                None => {
                    let root = self.ua.get_root_element().map_err(|e| e.to_string())?;
                    root.find_all(TreeScope::Children, &self.ua.create_true_condition().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?
                }
            };
            // AccessKit windows first, so a console titled "…cobalt.exe" never wins over the app
            let mut all = all;
            all.sort_by_key(|w| w.get_framework_id().unwrap_or_default() != "AccessKit");
            for w in all {
                let pid_ok = self.target.pid.is_none_or(|p| w.get_process_id().ok() == Some(p));
                let title_ok = self.target.title.as_deref().is_none_or(|t| w.get_name().unwrap_or_default().to_lowercase().contains(&t.to_lowercase()));
                if pid_ok && title_ok {
                    self.wait_for_tree(&w)?;
                    return Ok(w);
                }
            }
            Err(match (&self.target.pid, &self.target.title) {
                (Some(p), _) => format!("no window for process {p}"),
                (_, Some(t)) => format!("no window titled like {t:?}"),
                _ => "no window".into(),
            })
        }

        /// AccessKit builds a window's tree when something first asks for it, and until then the
        /// window has only its title bar.
        fn wait_for_tree(&self, w: &UIElement) -> Result<(), String> {
            if w.get_framework_id().unwrap_or_default() != "AccessKit" {
                return Ok(());
            }
            let cond = self.ua.create_true_condition().map_err(|e| e.to_string())?;
            for _ in 0..40 {
                let kids = w.find_all(TreeScope::Children, &cond).unwrap_or_default();
                if kids.iter().any(|k| k.get_framework_id().unwrap_or_default() == "AccessKit") {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(())
        }

        /// Keyboard and mouse input go to the foreground window, so bring the app forward first
        /// (unless focus is already inside it).
        fn foreground(&self) -> Result<(), String> {
            let w = self.window()?;
            let pid = w.get_process_id().ok();
            let focused_pid = self.ua.get_focused_element().ok().and_then(|f| f.get_process_id().ok());
            if pid.is_some() && focused_pid != pid {
                w.set_focus().map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_millis(150));
            }
            Ok(())
        }

        fn descendants(&self, under: &UIElement) -> Result<Vec<UIElement>, String> {
            let cond = self.ua.create_true_condition().map_err(|e| e.to_string())?;
            under.find_all(TreeScope::Descendants, &cond).map_err(|e| e.to_string())
        }

        fn find_all(&self, sel: &Selector) -> Result<Vec<UIElement>, String> {
            let mut root = self.window()?;
            if let Some(w) = &sel.within {
                root = self
                    .descendants(&root)?
                    .into_iter()
                    .find(|e| e.get_name().unwrap_or_default().to_lowercase().contains(w))
                    .ok_or_else(|| format!("nothing named like {w:?} to search within"))?;
            }
            let found: Vec<UIElement> = self
                .descendants(&root)?
                .into_iter()
                .filter(|e| sel.matches(&role_of(e), &e.get_name().unwrap_or_default(), &e.get_automation_id().unwrap_or_default()))
                .collect();
            Ok(match sel.nth {
                Some(n) => found.into_iter().nth(n).into_iter().collect(),
                None => found,
            })
        }

        fn one(&self, sel_text: &str) -> Result<UIElement, String> {
            let sel = Selector::parse(sel_text)?;
            let mut all = self.find_all(&sel)?;
            match all.len() {
                0 => Err(format!("nothing matches {sel_text:?}")),
                1 => Ok(all.remove(0)),
                n if sel.nth.is_none() => {
                    let names: Vec<String> = all.iter().take(6).map(|e| format!("{}:{}", role_of(e), e.get_name().unwrap_or_default())).collect();
                    Err(format!("{n} elements match {sel_text:?} (add nth= or narrow it): {}", names.join(", ")))
                }
                _ => Ok(all.remove(0)),
            }
        }

        fn tree(&self, e: &UIElement, depth: usize) -> Value {
            let mut v = props(e);
            if depth > 0 {
                if let Ok(walker) = self.ua.get_control_view_walker() {
                    let mut kids = Vec::new();
                    let mut next = walker.get_first_child(e).ok();
                    while let Some(c) = next {
                        kids.push(self.tree(&c, depth - 1));
                        next = walker.get_next_sibling(&c).ok();
                    }
                    if !kids.is_empty() {
                        v["children"] = json!(kids);
                    }
                }
            }
            v
        }

        fn run(&self, args: &[String]) -> Result<Value, String> {
            let verb = args.first().map(String::as_str).ok_or("no verb")?;
            // `try <command…>`: run it and report, but never fail (for prompts that may not appear)
            if verb == "try" {
                return Ok(match self.run(&args[1..]) {
                    Ok(v) => json!({"tried": v}),
                    Err(e) => json!({"skipped": e}),
                });
            }
            let arg = |i: usize, what: &str| args.get(i).cloned().ok_or_else(|| format!("{verb} needs {what}"));
            match verb {
                "windows" => {
                    let root = self.ua.get_root_element().map_err(|e| e.to_string())?;
                    let all = root.find_all(TreeScope::Children, &self.ua.create_true_condition().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                    Ok(json!({"windows": all.iter().map(|w| json!({"pid": w.get_process_id().unwrap_or(0), "title": w.get_name().unwrap_or_default(), "class": w.get_classname().unwrap_or_default(), "framework": w.get_framework_id().unwrap_or_default()})).collect::<Vec<_>>()}))
                }
                "tree" => {
                    let (root, depth) = match args.get(1) {
                        Some(s) if s.parse::<usize>().is_err() => (self.one(s)?, args.get(2).and_then(|d| d.parse().ok()).unwrap_or(4)),
                        Some(d) => (self.window()?, d.parse().unwrap_or(4)),
                        None => (self.window()?, 4),
                    };
                    Ok(json!({"tree": self.tree(&root, depth)}))
                }
                "find" => {
                    let sel = Selector::parse(&arg(1, "a selector")?)?;
                    let all = self.find_all(&sel)?;
                    Ok(json!({"count": all.len(), "elements": all.iter().take(200).map(props).collect::<Vec<_>>()}))
                }
                "invoke" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    if let Ok(p) = e.get_pattern::<UIInvokePattern>() {
                        p.invoke().map_err(|x| x.to_string())?;
                        return Ok(json!({"via": "invoke"}));
                    }
                    if let Ok(p) = e.get_pattern::<UITogglePattern>() {
                        p.toggle().map_err(|x| x.to_string())?;
                        return Ok(json!({"via": "toggle"}));
                    }
                    if let Ok(p) = e.get_pattern::<UISelectionItemPattern>() {
                        p.select().map_err(|x| x.to_string())?;
                        return Ok(json!({"via": "select"}));
                    }
                    if let Ok(p) = e.get_pattern::<UIExpandCollapsePattern>() {
                        p.expand().map_err(|x| x.to_string())?;
                        return Ok(json!({"via": "expand"}));
                    }
                    e.click().map_err(|x| x.to_string())?;
                    Ok(json!({"via": "click"}))
                }
                "click" => {
                    self.foreground()?;
                    let e = self.one(&arg(1, "a selector")?)?;
                    match args.get(2).map(String::as_str) {
                        Some("right") => e.right_click(),
                        Some("double") => e.double_click(),
                        _ => e.click(),
                    }
                    .map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "set" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    let text = arg(2, "the text")?;
                    if let Ok(p) = e.get_pattern::<UIValuePattern>() {
                        if p.set_value(&text).is_ok() {
                            return Ok(json!({"via": "value"}));
                        }
                    }
                    e.set_focus().map_err(|x| x.to_string())?;
                    e.send_keys("{ctrl}a", 10).map_err(|x| x.to_string())?;
                    e.send_text(&text, 5).map_err(|x| x.to_string())?;
                    Ok(json!({"via": "keyboard"}))
                }
                "type" => {
                    self.foreground()?;
                    let text = args[1..].join(" ");
                    let e = self.ua.get_focused_element().map_err(|x| x.to_string())?;
                    e.send_text(&text, 5).map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "keys" => {
                    self.foreground()?;
                    let keys = args[1..].join(" ");
                    let e = self.ua.get_focused_element().map_err(|x| x.to_string())?;
                    e.send_keys(&keys, 20).map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "value" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    if let Ok(p) = e.get_pattern::<UITextPattern>() {
                        if let Ok(t) = p.get_document_range().and_then(|r| r.get_text(-1)) {
                            return Ok(json!({"value": t, "via": "text"}));
                        }
                    }
                    if let Ok(p) = e.get_pattern::<UIValuePattern>() {
                        if let Ok(v) = p.get_value() {
                            return Ok(json!({"value": v, "via": "value"}));
                        }
                    }
                    Ok(json!({"value": e.get_name().unwrap_or_default(), "via": "name"}))
                }
                "toggle" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    let p = e.get_pattern::<UITogglePattern>().map_err(|_| "not a toggle".to_string())?;
                    p.toggle().map_err(|x| x.to_string())?;
                    Ok(json!({"toggled": p.get_toggle_state().map(|s| s == ToggleState::On).unwrap_or(false)}))
                }
                "expand" | "collapse" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    let p = e.get_pattern::<UIExpandCollapsePattern>().map_err(|_| "can't expand or collapse".to_string())?;
                    if verb == "expand" { p.expand() } else { p.collapse() }.map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "select" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    let p = e.get_pattern::<UISelectionItemPattern>().map_err(|_| "not selectable".to_string())?;
                    p.select().map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "focus" => {
                    self.foreground()?;
                    let e = self.one(&arg(1, "a selector")?)?;
                    e.set_focus().map_err(|x| x.to_string())?;
                    Ok(json!({}))
                }
                "rows" => {
                    let e = self.one(&arg(1, "a selector")?)?;
                    let max: usize = args.get(2).and_then(|m| m.parse().ok()).unwrap_or(50);
                    let items: Vec<Value> = self.descendants(&e)?.iter().take(max).map(|c| json!([role_of(c), c.get_name().unwrap_or_default()])).collect();
                    Ok(json!({"items": items}))
                }
                "wait" | "gone" => {
                    let sel_text = arg(1, "a selector")?;
                    let sel = Selector::parse(&sel_text)?;
                    let ms: u64 = args.get(2).and_then(|m| m.parse().ok()).unwrap_or(10_000);
                    let start = Instant::now();
                    loop {
                        let found = self.find_all(&sel).map(|v| v.into_iter().next()).unwrap_or(None);
                        match (verb, found) {
                            ("wait", Some(e)) => return Ok(json!({"element": props(&e), "ms": start.elapsed().as_millis()})),
                            ("gone", None) => return Ok(json!({"ms": start.elapsed().as_millis()})),
                            _ => {}
                        }
                        if start.elapsed() > Duration::from_millis(ms) {
                            return Err(format!("{verb} {sel_text:?} timed out after {ms} ms"));
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                "shot" => {
                    let path = arg(1, "a .png path")?;
                    let e = match args.get(2) {
                        Some(s) => self.one(s)?,
                        None => self.window()?,
                    };
                    // the window's own pixels when it will draw them (another window may cover
                    // it), else the screen
                    let r = e.get_bounding_rectangle().map_err(|x| x.to_string())?;
                    let own = e.get_process_id().ok().and_then(|pid| crate::capture::capture(pid, [r.get_left(), r.get_top(), r.get_right() - r.get_left(), r.get_bottom() - r.get_top()]));
                    let (shot, from) = match own {
                        Some((px, w, h)) => (uiautomation::screenshots::Screenshot::new(px, w, h), "window"),
                        None => (uiautomation::screenshots::Screenshot::capture_element(&e).map_err(|x| x.to_string())?, "screen"),
                    };
                    shot.save_png(&path).map_err(|x| x.to_string())?;
                    Ok(json!({"path": path, "width": shot.width(), "height": shot.height(), "from": from}))
                }
                _ => Err(format!("unknown verb {verb:?}")),
            }
        }
    }

    fn reply(r: Result<Value, String>) -> String {
        match r {
            Ok(mut v) => {
                v["ok"] = json!(true);
                v.to_string()
            }
            Err(e) => json!({"ok": false, "error": e}).to_string(),
        }
    }

    pub fn main() {
        let mut args: Vec<String> = std::env::args().skip(1).collect();
        let mut target = Target { pid: None, title: None };
        while let Some(flag) = args.first().cloned() {
            match flag.as_str() {
                "--pid" if args.len() > 1 => {
                    target.pid = args[1].parse().ok();
                    args.drain(..2);
                }
                "--title" if args.len() > 1 => {
                    target.title = Some(args[1].clone());
                    args.drain(..2);
                }
                _ => break,
            }
        }
        if target.pid.is_none() && target.title.is_none() {
            target.title = Some("Cobalt".into());
        }
        let ua = match UIAutomation::new() {
            Ok(u) => u,
            Err(e) => {
                println!("{}", reply(Err(format!("UI Automation unavailable: {e}"))));
                std::process::exit(1);
            }
        };
        let d = Driver { ua, target };
        if args.first().map(String::as_str) == Some("batch") {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines() {
                let Ok(line) = line else { break };
                let parts = split_line(&line);
                if parts.is_empty() || parts[0].starts_with('#') {
                    continue;
                }
                if parts[0] == "quit" {
                    break;
                }
                println!("{}", reply(d.run(&parts)));
            }
            return;
        }
        let r = d.run(&args);
        let failed = r.is_err();
        println!("{}", reply(r));
        if failed {
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_words() {
        assert_eq!(split_line(r#"set "role=edit;name=query editor" "SELECT \"x\" 1""#), vec!["set", "role=edit;name=query editor", r#"SELECT "x" 1"#]);
        assert_eq!(split_line("  invoke   name=Run "), vec!["invoke", "name=Run"]);
    }

    #[test]
    fn selectors_parse_and_match() {
        let s = Selector::parse("role=Button;name~=RUN;nth=1").unwrap();
        assert_eq!(s.role.as_deref(), Some("button"));
        assert!(s.matches("button", "Run query", ""));
        assert!(!s.matches("edit", "Run", ""));
        assert!(Selector::parse("bogus").is_err());
        assert!(Selector::parse("name^=SQLQuery").unwrap().matches("tabitem", "SQLQuery_1", ""));
    }
}
