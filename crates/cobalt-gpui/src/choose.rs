//! The connection picker's rows: the library in the Servers tree's order (ungrouped servers
//! first, then each group with its subgroups), each server carrying its group's colour, and a
//! typed filter that keeps only the matching servers and the groups that hold them.

use cobalt_core::{Color, ConnectionProfile, GroupId, ProfileId};
use cobalt_workbench::state::Library;

pub enum Pick {
    /// A group heading (not selectable).
    Group { name: String, color: Color, depth: usize, count: usize },
    /// A server; `color` is its own colour, else its group's.
    Conn { id: ProfileId, name: String, detail: String, color: Option<Color>, depth: usize },
}

impl Pick {
    pub fn id(&self) -> Option<ProfileId> {
        match self {
            Pick::Conn { id, .. } => Some(*id),
            Pick::Group { .. } => None,
        }
    }
}

/// The picker's rows for `filter` (case-insensitive; matches the name, server, database or the
/// group's name).
pub fn rows(lib: &Library, filter: &str) -> Vec<Pick> {
    let f = filter.trim().to_lowercase();
    let mut out = Vec::new();
    let known = |g: Option<GroupId>| g.is_some_and(|g| lib.groups.iter().any(|x| x.id == g));
    for p in lib.profiles.iter().filter(|p| !known(p.group)) {
        if matches(p, &f) {
            out.push(conn(lib, p, 0));
        }
    }
    for g in lib.groups.iter().filter(|g| g.parent.is_none()) {
        group(lib, g.id, 0, &f, false, &mut out);
    }
    out
}

fn group(lib: &Library, id: GroupId, depth: usize, f: &str, inherited: bool, out: &mut Vec<Pick>) {
    let Some(g) = lib.group(id) else { return };
    // a group whose name matches shows all its servers
    let all = inherited || (!f.is_empty() && g.name.to_lowercase().contains(f));
    let members: Vec<&ConnectionProfile> = lib.profiles.iter().filter(|p| p.group == Some(id)).collect();
    let head = out.len();
    out.push(Pick::Group { name: g.name.clone(), color: g.color, depth, count: members.len() });
    // subgroups first, then the group's own servers, as the Servers tree reads
    for child in lib.groups.iter().filter(|c| c.parent == Some(id)) {
        group(lib, child.id, depth + 1, f, all, out);
    }
    out.extend(members.iter().filter(|p| all || matches(p, f)).map(|p| conn(lib, p, depth + 1)));
    if out.len() == head + 1 {
        out.pop();
    }
}

fn conn(lib: &Library, p: &ConnectionProfile, depth: usize) -> Pick {
    let detail = match p.database.as_deref().filter(|d| !d.is_empty()) {
        Some(db) if p.name.is_some() => format!("{} · {db}", p.server),
        Some(db) => db.to_string(),
        None if p.name.is_some() => p.server.clone(),
        None => String::new(),
    };
    Pick::Conn { id: p.id, name: p.display_name(), detail, color: lib.color_for(p), depth }
}

fn matches(p: &ConnectionProfile, f: &str) -> bool {
    f.is_empty()
        || p.display_name().to_lowercase().contains(f)
        || p.server.to_lowercase().contains(f)
        || p.database.as_deref().is_some_and(|d| d.to_lowercase().contains(f))
}

/// The selectable row after (or before) `from` among `rows`, staying put at either end.
pub fn step(rows: &[Pick], from: usize, down: bool) -> usize {
    let conns: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.id().is_some()).map(|(i, _)| i).collect();
    let Some(pos) = conns.iter().position(|&i| i >= from) else { return conns.last().copied().unwrap_or(0) };
    let pos = if conns[pos] != from {
        // `from` was a heading or past the list: land on the nearest server
        if down { pos } else { pos.saturating_sub(1) }
    } else if down {
        (pos + 1).min(conns.len() - 1)
    } else {
        pos.saturating_sub(1)
    };
    conns[pos]
}

/// The first selectable row (or 0).
pub fn first(rows: &[Pick]) -> usize {
    rows.iter().position(|r| r.id().is_some()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::{AuthMethod, ServerGroup};

    fn lib() -> (Library, [ProfileId; 4]) {
        let mut lib = Library::default();
        let prod = ServerGroup::new("prod", Color(200, 40, 40));
        let mut eu = ServerGroup::new("eu", Color(40, 40, 200));
        eu.parent = Some(prod.id);
        let mk = |name: &str, group: Option<GroupId>| {
            let mut p = ConnectionProfile::new(format!("{name}.host"), AuthMethod::None);
            p.name = Some(name.into());
            p.group = group;
            p
        };
        let loose = mk("loose", None);
        let a = mk("alpha", Some(prod.id));
        let mut b = mk("beta", Some(eu.id));
        b.color = Some(Color(1, 2, 3));
        let c = mk("gamma", Some(prod.id));
        let ids = [loose.id, a.id, b.id, c.id];
        lib.profiles = vec![loose, a, b, c];
        lib.groups = vec![prod, eu];
        (lib, ids)
    }

    fn shape(rows: &[Pick]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Pick::Group { name, depth, count, .. } => format!("{depth}:[{name} {count}]"),
                Pick::Conn { name, depth, .. } => format!("{depth}:{name}"),
            })
            .collect()
    }

    #[test]
    fn groups_in_tree_order_with_colours() {
        let (lib, ids) = lib();
        let rows = rows(&lib, "");
        assert_eq!(shape(&rows), ["0:loose", "0:[prod 2]", "1:[eu 1]", "2:beta", "1:alpha", "1:gamma"]);
        let colour = |id| rows.iter().find_map(|r| match r {
            Pick::Conn { id: i, color, .. } if *i == id => Some(*color),
            _ => None,
        });
        assert_eq!(colour(ids[0]), Some(None));
        assert_eq!(colour(ids[1]), Some(Some(Color(200, 40, 40))), "a server takes its group's colour");
        assert_eq!(colour(ids[2]), Some(Some(Color(1, 2, 3))), "its own colour wins");
    }

    #[test]
    fn filter_keeps_matches_and_their_groups() {
        let (lib, _) = lib();
        assert_eq!(shape(&rows(&lib, "BETA")), ["0:[prod 2]", "1:[eu 1]", "2:beta"]);
        assert_eq!(shape(&rows(&lib, "prod")), ["0:[prod 2]", "1:[eu 1]", "2:beta", "1:alpha", "1:gamma"], "a group's name shows its servers");
        assert!(rows(&lib, "nothing").is_empty());
    }

    #[test]
    fn arrows_skip_headings() {
        let (lib, _) = lib();
        let rows = rows(&lib, "");
        assert_eq!(first(&rows), 0);
        assert_eq!(step(&rows, 0, true), 3);
        assert_eq!(step(&rows, 3, true), 4);
        assert_eq!(step(&rows, 5, true), 5);
        assert_eq!(step(&rows, 4, false), 3);
        assert_eq!(step(&rows, 3, false), 0);
        assert_eq!(step(&rows, 1, true), 3, "from a heading, down lands on the next server");
        assert_eq!(step(&rows, 0, false), 0);
        let only = super::rows(&lib, "beta");
        assert_eq!(first(&only), 2);
    }
}
