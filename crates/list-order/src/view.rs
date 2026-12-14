//! What clients derive from the list, keeping its order (docs/app-protocol.md,
//! Chat list): rows left shown while exited chats hide, search, and the chats
//! Mark as Read covers.
use std::collections::HashSet;

/// A row of the list as a view reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place<'a> {
    /// Its chat's ID.
    pub chat: &'a str,
    pub depth: u32,
    pub elsewhere: bool,
    /// Its chat hides in this view.
    pub hidden: bool,
    /// Its chat's project's group, none for chats in none.
    pub group: Option<&'a str>,
}

/// A row left shown: its index in its section, and where it sits now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub index: usize,
    pub depth: u32,
    pub elsewhere: bool,
}

/// What a section's ancestor row became.
#[derive(Clone, Copy)]
enum Above<'a> {
    Hidden,
    /// Gone with a moved row a chat already shows elsewhere.
    Dropped,
    Kept {
        depth: u32,
        group: Option<&'a str>,
    },
}

/// Each row of `sections`, each `(its group, its rows)`, still shown with its
/// hidden rows gone: a shown row beneath hidden ones moves up beneath its
/// nearest shown manager row, depth 0 when none, its `elsewhere` read again
/// against that row's project, or at depth 0 the section's. A chat shows once
/// among moved rows: a moved row goes, with the rows beneath it, when the same
/// chat has another shown row no hidden row is above, or an earlier moved row.
/// Every section stays, an emptied one too.
pub fn shown(sections: &[(Option<&str>, &[Place])]) -> Vec<Vec<Shown>> {
    // Chats with a row shown in place.
    let mut anchored: HashSet<&str> = HashSet::new();
    for (_, rows) in sections {
        let mut hidden_at: Vec<u32> = Vec::new();
        for row in rows.iter() {
            hidden_at.retain(|&depth| depth < row.depth);
            if row.hidden {
                hidden_at.push(row.depth);
            } else if hidden_at.is_empty() {
                anchored.insert(row.chat);
            }
        }
    }
    let mut moved_seen: HashSet<&str> = HashSet::new();
    sections
        .iter()
        .map(|(section_group, rows)| {
            let mut out = Vec::new();
            let mut stack: Vec<(u32, Above)> = Vec::new();
            for (index, row) in rows.iter().enumerate() {
                while stack.last().is_some_and(|(depth, _)| *depth >= row.depth) {
                    stack.pop();
                }
                if stack.iter().any(|(_, a)| matches!(a, Above::Dropped)) {
                    stack.push((row.depth, Above::Dropped));
                    continue;
                }
                if row.hidden {
                    stack.push((row.depth, Above::Hidden));
                    continue;
                }
                let moved = stack.iter().any(|(_, a)| matches!(a, Above::Hidden));
                let parent = stack.iter().rev().find_map(|(_, a)| match a {
                    Above::Kept { depth, group } => Some((*depth, *group)),
                    _ => None,
                });
                let depth = parent.map_or(0, |(depth, _)| depth + 1);
                let mut elsewhere = row.elsewhere;
                if moved {
                    if anchored.contains(row.chat) || !moved_seen.insert(row.chat) {
                        stack.push((row.depth, Above::Dropped));
                        continue;
                    }
                    elsewhere = match parent {
                        Some((_, group)) => row.group != group,
                        None => row.group != *section_group,
                    };
                }
                stack.push((
                    row.depth,
                    Above::Kept {
                        depth,
                        group: row.group,
                    },
                ));
                out.push(Shown {
                    index,
                    depth,
                    elsewhere,
                });
            }
            out
        })
        .collect()
}

/// Whether `text` holds `query`, ignoring case; an empty query is in anything.
pub fn holds(text: &str, query: &str) -> bool {
    let query = query.trim_matches([' ', '\t']);
    query.is_empty() || text.to_lowercase().contains(&query.to_lowercase())
}

/// The rows a search keeps, by index, of rows at `depths` whose chats
/// `matched` says match: a matching row keeps the rows beneath it; one that
/// does not stays while a row beneath it matches.
pub fn matching(depths: &[u32], matched: &[bool]) -> Vec<usize> {
    fn block_end(depths: &[u32], start: usize) -> usize {
        (start + 1..depths.len())
            .find(|&i| depths[i] <= depths[start])
            .unwrap_or(depths.len())
    }
    fn kept(depths: &[u32], matched: &[bool], start: usize, end: usize, out: &mut Vec<usize>) {
        if matched[start] {
            out.extend(start..end);
            return;
        }
        let mut found = Vec::new();
        let mut at = start + 1;
        while at < end {
            let next = block_end(depths, at).min(end);
            kept(depths, matched, at, next, &mut found);
            at = next;
        }
        if !found.is_empty() {
            out.push(start);
            out.extend(found);
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < depths.len() {
        let end = block_end(depths, at);
        kept(depths, matched, at, end, &mut out);
        at = end;
    }
    out
}

/// The rows a reorder may move the row at `at` among, by index, itself
/// included, in order: rows `(depth, band)` of its depth beneath the same row
/// (or the section's top rows) in its band. Empty when `at` is past the end.
pub fn siblings<B: PartialEq>(rows: &[(u32, B)], at: usize) -> Vec<usize> {
    let Some((depth, band)) = rows.get(at) else {
        return Vec::new();
    };
    let start = rows[..at]
        .iter()
        .rposition(|(d, _)| d < depth)
        .map_or(0, |parent| parent + 1);
    rows[start..]
        .iter()
        .enumerate()
        .take_while(|(_, (d, _))| d >= depth)
        .filter(|(_, (d, b))| d == depth && b == band)
        .map(|(i, _)| start + i)
        .collect()
}

/// A section's rows, by index, as a reorder shows them before the server's
/// list comes back: rows at `depths` of chats `keys`; `moving`, siblings in
/// the order asked, each with the rows beneath it, take the places their
/// blocks held. Only the siblings of the first moved row move: beneath the
/// same row, at its depth.
pub fn moved(depths: &[u32], keys: &[&str], moving: &[&str]) -> Vec<usize> {
    let end = |start: usize| {
        (start + 1..depths.len())
            .find(|&i| depths[i] <= depths[start])
            .unwrap_or(depths.len())
    };
    let parent = |at: usize| (0..at).rev().find(|&i| depths[i] < depths[at]);
    let mut blocks: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while at < depths.len() {
        let first = blocks.first().map(|&(start, _)| start);
        if moving.contains(&keys[at])
            && first.is_none_or(|first| depths[at] == depths[first] && parent(at) == parent(first))
            && !blocks.iter().any(|&(start, _)| keys[start] == keys[at])
        {
            let block = (at, end(at));
            blocks.push(block);
            at = block.1;
        } else {
            at += 1;
        }
    }
    let mut ordered = blocks.clone();
    ordered.sort_by_key(|&(start, _)| moving.iter().position(|key| *key == keys[start]));
    let mut out = Vec::with_capacity(depths.len());
    let mut at = 0;
    while at < depths.len() {
        match blocks.iter().position(|&(start, _)| start == at) {
            Some(slot) => {
                let (start, stop) = ordered[slot];
                out.extend(start..stop);
                at = blocks[slot].1;
            }
            None => {
                out.push(at);
                at += 1;
            }
        }
    }
    out
}

/// What Mark as Read covers, each chat once, in order, of `sections`, each
/// its rows' `(chat, depth)`: each of `chats` itself, though no row holds it
/// (the Master), then its rows with every row beneath them, wherever they
/// are; then every row of each section at `projects`.
pub fn covers<'a>(
    sections: &[&[(&'a str, u32)]],
    chats: &[&'a str],
    projects: &[usize],
) -> Vec<&'a str> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for &chat in chats {
        if seen.insert(chat) {
            out.push(chat);
        }
        for rows in sections {
            let mut at = 0;
            while at < rows.len() {
                if rows[at].0 != chat {
                    at += 1;
                    continue;
                }
                let depth = rows[at].1;
                let mut end = at + 1;
                while end < rows.len() && rows[end].1 > depth {
                    end += 1;
                }
                for &(id, _) in &rows[at..end] {
                    if seen.insert(id) {
                        out.push(id);
                    }
                }
                at = end;
            }
        }
    }
    for &project in projects {
        for &(id, _) in sections.get(project).copied().unwrap_or_default() {
            if seen.insert(id) {
                out.push(id);
            }
        }
    }
    out
}

/// What Mark all as read covers, each chat once: the Master, every row in
/// list order, then each of `everyone` in no row.
pub fn covers_all<'a>(
    master: Option<&'a str>,
    sections: &[&[(&'a str, u32)]],
    everyone: &[&'a str],
) -> Vec<&'a str> {
    let mut seen: HashSet<&str> = HashSet::new();
    master
        .into_iter()
        .chain(
            sections
                .iter()
                .flat_map(|rows| rows.iter().map(|(id, _)| *id)),
        )
        .chain(everyone.iter().copied())
        .filter(|id| seen.insert(id))
        .collect()
}
