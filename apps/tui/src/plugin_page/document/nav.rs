//! Document navigation, scrolling, activation, and pointer hit-testing.

use super::{OPEN_FILE, Target, target_row};
use crate::plugin_page::{Act, Direction, On, View, on, text};
use ratatui::layout::Position;

impl View {
    /// The focused node and item.
    pub(crate) fn spot(&self) -> Option<(String, Option<usize>)> {
        self.focus.clone().map(|key| (key, self.cursor))
    }

    fn set_spot(&mut self, key: String, item: Option<usize>) {
        self.focus = Some(key);
        self.cursor = item;
        self.follow.set(true);
    }

    fn targets(&self) -> Vec<(usize, Target)> {
        self.built
            .borrow()
            .rows
            .iter()
            .enumerate()
            .flat_map(|(index, row)| {
                row.targets
                    .iter()
                    .map(move |target| (index, target.clone()))
            })
            .collect()
    }

    /// Moves to the next target that way; one far off scrolls the view
    /// toward it first, so rows with nothing to focus are read on the way.
    /// While a mark is being picked, only along its own lines.
    pub(crate) fn document_step(&mut self, direction: Direction) {
        let targets = self.targets();
        let height = usize::from(self.document_area.get().height.max(1));
        let Some((key, item)) = self.spot() else {
            if let Some((_, target)) = targets.first() {
                self.set_spot(target.key.clone(), target.item);
            }
            return;
        };
        let Some(at) = targets
            .iter()
            .position(|(_, target)| target.key == key && target.item == item)
        else {
            if let Some((_, target)) = targets.first() {
                self.set_spot(target.key.clone(), target.item);
            }
            return;
        };
        let (row, ref current) = targets[at];
        if let Some((node, _)) = &self.marking {
            if *node == key
                && let Some(item) = item
            {
                let lines: Vec<usize> = targets
                    .iter()
                    .filter(|(_, target)| target.key == *node)
                    .filter_map(|(_, target)| target.item)
                    .collect();
                let index = lines.iter().position(|line| *line == item).unwrap_or(0);
                let next = match direction {
                    Direction::Down => lines.get(index + 1),
                    Direction::Up => index.checked_sub(1).and_then(|index| lines.get(index)),
                    _ => None,
                };
                if let Some(next) = next {
                    let next = *next;
                    self.set_spot(key, Some(next));
                }
            }
            return;
        }
        match direction {
            Direction::Left | Direction::Right => {
                let same = targets
                    .iter()
                    .filter(|(other, _)| *other == row)
                    .map(|(_, target)| target.clone())
                    .collect::<Vec<_>>();
                let index = same
                    .iter()
                    .position(|target| target.key == current.key && target.item == current.item)
                    .unwrap_or(0);
                let next = if direction == Direction::Right {
                    same.get(index + 1)
                } else {
                    index.checked_sub(1).and_then(|index| same.get(index))
                };
                if let Some(next) = next {
                    self.set_spot(next.key.clone(), next.item);
                    return;
                }
                // On a file: Left folds it, Right opens it; in its body, Left
                // goes to its header.
                if let Some(node) = self.page.nodes.get(&key).cloned()
                    && node["kind"] == "diff_file"
                    && item.is_none()
                {
                    let open = direction == Direction::Right;
                    if self.file_open(&key, &node) != open {
                        self.opened.insert(key, open);
                        self.changed();
                    }
                } else if direction == Direction::Left
                    && let Some(header) = self.built.borrow().rows.get(row).and_then(|row| row.file)
                    && let Some(target) = self.built.borrow().rows[header].targets.first()
                {
                    let (key, item) = (target.key.clone(), target.item);
                    self.focus = Some(key);
                    self.cursor = item;
                    self.follow.set(true);
                }
            }
            Direction::Down | Direction::Up => {
                let down = direction == Direction::Down;
                let line = if down {
                    targets[at + 1..].iter().find(|(other, _)| *other > row)
                } else {
                    targets[..at].iter().rev().find(|(other, _)| *other < row)
                }
                .map(|(other, _)| *other);
                // On that line, the target nearest this one's column; the
                // leftmost of two as near.
                let next = line.and_then(|line| {
                    targets
                        .iter()
                        .filter(|(other, _)| *other == line)
                        .min_by_key(|(_, target)| target.x.abs_diff(current.x))
                });
                let offset = self.offset.get();
                match next {
                    Some((other, target)) if other.abs_diff(row) < height => {
                        self.set_spot(target.key.clone(), target.item);
                    }
                    _ => {
                        // Far off, or none that way: the view scrolls on.
                        let by = height.saturating_sub(2).max(1);
                        self.offset.set(if down {
                            offset + by
                        } else {
                            offset.saturating_sub(by)
                        });
                        if let Some((other, target)) = next {
                            let shown = self.offset.get()..self.offset.get() + height;
                            if shown.contains(other) {
                                self.set_spot(target.key.clone(), target.item);
                            }
                        }
                    }
                }
            }
        }
    }

    /// A page of rows on or back, the focus on the first target in view.
    pub(crate) fn document_page(&mut self, down: bool) {
        let height = usize::from(self.document_area.get().height.max(1));
        let by = height.saturating_sub(2).max(1);
        let offset = self.offset.get();
        let offset = if down {
            offset + by
        } else {
            offset.saturating_sub(by)
        };
        self.offset.set(offset);
        let targets = self.targets();
        if let Some((_, target)) = targets
            .iter()
            .find(|(row, _)| *row >= offset && *row < offset + height)
        {
            self.focus = Some(target.key.clone());
            self.cursor = target.item;
        }
    }

    /// Scrolls the view by `rows`, the focus staying where it is.
    pub(crate) fn document_scroll(&mut self, rows: isize) {
        let offset = self.offset.get();
        self.offset.set(offset.saturating_add_signed(rows));
    }

    /// The top or the bottom.
    pub(crate) fn document_end(&mut self, last: bool) {
        let targets = self.targets();
        let pick = if last {
            targets.last()
        } else {
            targets.first()
        };
        self.offset.set(if last { usize::MAX / 2 } else { 0 });
        if let Some((_, target)) = pick {
            self.set_spot(target.key.clone(), target.item);
        }
    }

    /// The next or previous diff file's header.
    pub(crate) fn next_file(&mut self, forward: bool) {
        let targets = self.targets();
        let at = self.spot().and_then(|(key, item)| {
            targets
                .iter()
                .position(|(_, target)| target.key == key && target.item == item)
        });
        let is_file = |target: &Target| {
            target.item.is_none()
                && self
                    .page
                    .nodes
                    .get(&target.key)
                    .is_some_and(|node| node["kind"] == "diff_file")
        };
        let next = match (at, forward) {
            (Some(at), true) => targets[at + 1..].iter().find(|(_, target)| is_file(target)),
            (Some(at), false) => targets[..at]
                .iter()
                .rev()
                .find(|(_, target)| is_file(target)),
            (None, _) => targets.iter().find(|(_, target)| is_file(target)),
        };
        if let Some((_, target)) = next {
            self.set_spot(target.key.clone(), target.item);
            // On top, as a file opened from the tree.
            if let Some(row) = target_row(&self.built.borrow().rows, &target.key, None) {
                self.offset.set(row);
            }
            self.follow.set(false);
        }
    }

    /// Enter in a document: a file folds or opens (a lazy one asks for its
    /// lines), a tree's file opens and comes on top, a control's option or a
    /// row follows its `on`, and a line of a hunk that takes marks starts one.
    pub(crate) fn document_activate(&mut self) -> Option<Act> {
        let (key, item) = self.spot()?;
        let node = self.page.nodes.get(&key)?.clone();
        match (text(&node["kind"]), item) {
            ("diff_file", None) => {
                let open = !self.file_open(&key, &node);
                self.opened.insert(key.clone(), open);
                self.changed();
                None
            }
            ("diff_file", Some(OPEN_FILE)) => Some(Act::Follow(on(&node["on"])?, key, None)),
            ("file_tree", Some(index)) => {
                let file = self.tree_entries(&node).get(index)?.node.clone()?;
                self.opened.insert(file.clone(), true);
                self.changed();
                self.focus = Some(file.clone());
                self.cursor = None;
                self.pending_top = Some(file);
                None
            }
            ("segmented", Some(index)) => {
                let option = node["options"].get(index)?;
                Some(Act::Follow(on(&option["on"])?, key, None))
            }
            // A picker opens on its chosen option, and closes on it again.
            ("picker", None) => {
                let open = !self.opened.get(&key).copied().unwrap_or(false);
                self.opened.insert(key.clone(), open);
                self.changed();
                if open {
                    let options = node["options"].as_array()?;
                    let chosen = options.iter().position(|o| o["selected"] == true);
                    self.set_spot(key, chosen.or(Some(0)));
                }
                None
            }
            ("picker", Some(index)) => {
                let option = node["options"].get(index)?.clone();
                self.opened.insert(key.clone(), false);
                self.changed();
                self.set_spot(key, None);
                match on(&option["on"]) {
                    Some(On::Page(page)) if option["selected"] != true => Some(Act::Swap(page)),
                    _ => None,
                }
            }
            ("diff_hunk", Some(_)) => Some(Act::Mark),
            ("section", None) => {
                self.toggle_section();
                None
            }
            _ => self.activate_node(),
        }
    }

    /// A lazy file's lines asked for: it says it is loading until they come.
    /// The `on` of its first action, which asks.
    pub(crate) fn load(&mut self, key: &str) -> Option<On> {
        let node = self.page.nodes.get(key)?;
        let first = on(&node["actions"][0]["on"]).filter(|first| *first == On::Action)?;
        self.loading.insert(key.to_owned());
        self.changed();
        Some(first)
    }

    /// The node's rows came on top once built, as a file opened from its tree.
    pub(crate) fn settle_top(&mut self) {
        if let Some(key) = self.pending_top.take() {
            match target_row(&self.built.borrow().rows, &key, None) {
                Some(row) => self.offset.set(row),
                None => self.pending_top = Some(key),
            }
        }
    }

    /// The node a click at this cell lands on, with its item.
    pub(crate) fn document_click(&mut self, column: u16, row: u16) -> Option<String> {
        let position = Position::new(column, row);
        let (key, item) = self
            .spots
            .borrow()
            .iter()
            .find(|(_, _, rect)| rect.contains(position))
            .map(|(key, item, _)| (key.clone(), *item))?;
        self.focus = Some(key.clone());
        self.cursor = item;
        Some(key)
    }
}
