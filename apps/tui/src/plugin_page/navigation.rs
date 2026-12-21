//! Focus movement, lane switching, card activation, and pointer hit-testing.

use super::*;

impl View {
    /// Moves the focus that way: along a lane's cards and between lanes by
    /// their order, as the apps do, else to the nearest node drawn there.
    /// Narrow, Left and Right with nothing that way switch lanes.
    /// The first card drawn, else the first notice: what the page selects
    /// as it opens.
    fn opening(&self, drawn: &[(String, Rect)]) -> Option<String> {
        let first = |kind: &str| {
            drawn
                .iter()
                .find(|(key, _)| {
                    self.page
                        .nodes
                        .get(key)
                        .is_some_and(|node| node["kind"] == kind)
                })
                .map(|(key, _)| key.clone())
        };
        let opened = first("agent").or_else(|| first("notice"));
        if self.document.get() {
            return opened
                .or_else(|| first("row"))
                .or_else(|| first("diff_file"))
                .or_else(|| first("section"));
        }
        opened
    }

    /// Selects what the page opens on once it is drawn, while nothing is
    /// selected.
    pub(crate) fn settle(&mut self) {
        if self.focus.is_none() {
            self.focus = self.opening(&self.focusable());
        }
    }

    pub(crate) fn step(&mut self, direction: Direction, look: &Look) {
        if self.document.get() {
            return self.document_step(direction);
        }
        let drawn = self.focusable();
        let lanes = self.lanes(look);
        let Some(focus) = self.focus.clone().filter(|focus| {
            drawn.iter().any(|(key, _)| key == focus)
                || lanes.iter().any(|(_, cards)| cards.contains(focus))
        }) else {
            self.focus = self
                .opening(&drawn)
                .or_else(|| drawn.first().map(|(key, _)| key.clone()));
            return;
        };
        let at_lane = lanes.iter().position(|(_, cards)| cards.contains(&focus));
        if let Some(lane) = at_lane {
            let cards = &lanes[lane].1;
            let index = cards.iter().position(|card| *card == focus).unwrap_or(0);
            match direction {
                Direction::Down if index + 1 < cards.len() => {
                    self.focus = Some(cards[index + 1].clone());
                    return;
                }
                Direction::Up if index > 0 => {
                    self.focus = Some(cards[index - 1].clone());
                    return;
                }
                Direction::Left | Direction::Right => {
                    let forward = direction == Direction::Right;
                    let others: Vec<usize> = if forward {
                        (lane + 1..lanes.len()).collect()
                    } else {
                        (0..lane).rev().collect()
                    };
                    if self.narrow.get() {
                        // The next lane opens, even with no card to focus.
                        if let Some(&next) = others.first() {
                            self.lane = Some(lanes[next].0.clone());
                            let cards = &lanes[next].1;
                            self.focus = cards
                                .get(crate::select::within(index, cards.len()))
                                .cloned();
                        }
                        return;
                    }
                    if let Some(next) = others.into_iter().find(|next| !lanes[*next].1.is_empty()) {
                        let cards = &lanes[next].1;
                        self.focus = Some(cards[index.min(cards.len() - 1)].clone());
                        return;
                    }
                }
                _ => {}
            }
        }
        // The nearest node drawn that way.
        let Some((_, from)) = drawn.iter().find(|(key, _)| *key == focus) else {
            return;
        };
        let center = |rect: &Rect| {
            (
                i32::from(rect.x) * 2 + i32::from(rect.width),
                i32::from(rect.y) * 2 + i32::from(rect.height),
            )
        };
        let (fx, fy) = center(from);
        let best = drawn
            .iter()
            .filter(|(key, _)| *key != focus)
            .filter_map(|(key, rect)| {
                let (x, y) = center(rect);
                let (dx, dy) = (x - fx, y - fy);
                let (along, across) = match direction {
                    Direction::Up => (-dy, dx),
                    Direction::Down => (dy, dx),
                    Direction::Left => (-dx, dy),
                    Direction::Right => (dx, dy),
                };
                (along > 0).then_some((along + across.abs() * 2, key))
            })
            .min_by_key(|(score, _)| *score)
            .map(|(_, key)| key.clone());
        if let Some(best) = best {
            self.focus = Some(best);
        } else if self.narrow.get()
            && matches!(direction, Direction::Left | Direction::Right)
            && let Some(lanes_key) = self.lanes_key(look)
        {
            let keys: Vec<String> = lanes.iter().map(|(lane, _)| lane.clone()).collect();
            let open = self.open_lane(&lanes_key, &keys, look);
            let at = keys.iter().position(|lane| *lane == open).unwrap_or(0);
            let next = if direction == Direction::Right {
                crate::select::down(at, keys.len())
            } else {
                at.saturating_sub(1)
            };
            self.lane = Some(keys[next].clone());
        }
    }

    /// The first or last card of the focused card's lane.
    pub(crate) fn end(&mut self, last: bool, look: &Look) {
        if self.document.get() {
            return self.document_end(last);
        }
        let lanes = self.lanes(look);
        let lane = self
            .focus
            .as_ref()
            .and_then(|focus| lanes.iter().find(|(_, cards)| cards.contains(focus)))
            .or_else(|| lanes.iter().find(|(_, cards)| !cards.is_empty()));
        if let Some((_, cards)) = lane {
            self.focus = if last { cards.last() } else { cards.first() }.cloned();
        }
    }

    /// A page on or back: in a document a screenful of rows, else five steps.
    pub(crate) fn page(&mut self, down: bool, look: &Look) {
        if self.document.get() {
            return self.document_page(down);
        }
        let direction = if down { Direction::Down } else { Direction::Up };
        for _ in 0..5 {
            self.step(direction, look);
        }
    }

    /// The wheel: a document scrolls, a page with lanes moves the focus.
    pub(crate) fn wheel(&mut self, down: bool, look: &Look) {
        if self.document.get() {
            return self.document_scroll(if down { 3 } else { -3 });
        }
        self.step(if down { Direction::Down } else { Direction::Up }, look);
    }

    /// What Enter does on the focused node.
    pub(crate) fn activate(&mut self) -> Option<Act> {
        if self.document.get() {
            return self.document_activate();
        }
        self.activate_node()
    }

    pub(super) fn activate_node(&mut self) -> Option<Act> {
        let key = self.focus.clone()?;
        let node = self.page.nodes.get(&key)?;
        if node["kind"] == "agent" {
            return Some(Act::Open(key));
        }
        if node["kind"] == "toggle_row" {
            return self.toggle_act(&key, node);
        }
        if let Some(ask) = Self::button_ask(&key, node) {
            return Some(ask);
        }
        let on = on(&node["on"])?;
        let confirm = text(&node["confirm"]);
        if !confirm.is_empty() {
            return Some(Act::Confirm(confirm.to_owned(), on, key));
        }
        Some(Act::Follow(on, key, None))
    }

    /// The node a click at this cell lands on, which takes the focus.
    pub(crate) fn click(&mut self, column: u16, row: u16) -> Option<String> {
        if self.document.get() {
            return self.document_click(column, row);
        }
        let position = Position::new(column, row);
        let hit = self
            .focusable()
            .into_iter()
            .find(|(_, rect)| rect.contains(position))
            .map(|(key, _)| key)?;
        self.focus = Some(hit.clone());
        Some(hit)
    }

    /// Picks these values of facets, as a `filter` click does.
    pub(crate) fn pick(&mut self, facets: &BTreeMap<String, Vec<String>>) {
        let mut filter = self.filter.clone();
        for (facet, values) in facets {
            filter.facets.insert(facet.clone(), values.clone());
        }
        self.set_filter(filter);
    }

    /// The focused agent card's overview entry.
    pub(crate) fn agent(&self, key: &str) -> Option<&Value> {
        self.page
            .nodes
            .get(key)
            .filter(|node| node["kind"] == "agent")
            .map(|node| &node["agent"])
    }
}
