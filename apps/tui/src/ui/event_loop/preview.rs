//! Preview capture, terminal fitting, icon setup, and remembered chooser preferences.

use super::super::*;

/// How often the preview reads a screen through the worker.
const WORKER_SCREEN_INTERVAL: Duration = Duration::from_secs(1);

/// The preview's server key for a sandbox agent's screen, which the worker
/// serves: never a tmux server's.
const SANDBOX_PREVIEW: &str = "\x1fsandbox";

/// Where the chooser remembers the Nerd Font code points it last found.
const FONT_RANGES: &str = "nerd_font_ranges";

/// Updates the preview capture or sandbox screen for the current frame.
pub(super) fn update_preview(
    app: &mut App,
    terminals: &Terminals,
    size: Size,
    preview_interval: Duration,
    screens_wake: &mpsc::SyncSender<()>,
) -> bool {
    let preview_shown = app.schedule_manager.is_none()
        && app.tasks_screen.is_none()
        && app.overview.is_none()
        && app.by_state.is_none()
        && !app.chats_shown
        && app.preview_visible(size.width, size.height)
        && !matches!(app.mode, Mode::Help);
    // The selected agent's chat in the preview takes no capture.
    let chat_panel = preview_shown && app.chat_panel_shown();
    if chat_panel {
        app.follow_chat_panel();
    }
    // An agent in no pane here (a sandbox's, another worker's) shows
    // the screen its worker reads, by its process key.
    let capturing = preview_shown
        && !chat_panel
        && (app.selected_pane().is_some() || app.worker_screen().is_some());
    let target = capturing
        .then(|| {
            app.selected_pane().map(Pane::location).or_else(|| {
                app.worker_screen()
                    .map(|key| TerminalRef::new(SANDBOX_PREVIEW.into(), key))
            })
        })
        .flatten();
    // A sandbox's screen is the worker's to give, on its own thread: a
    // sandbox slow to answer never holds the keys up.
    let sandbox_key = target
        .as_ref()
        .filter(|pane| pane.server == SANDBOX_PREVIEW)
        .map(|pane| pane.target.clone());
    if let Some(key) = &sandbox_key {
        let screens = app.sandbox_screens.get_or_insert_with(|| {
            crate::sandboxes_ui::Screens::new(terminals.socket(), screens_wake.clone())
        });
        screens.want(Some((key, WORKER_SCREEN_INTERVAL)));
        let pane = target
            .clone()
            .unwrap_or_else(|| TerminalRef::new(String::new(), String::new()));
        if Some(&pane) != app.preview_pane.as_ref() {
            app.preview_scroll = Scroll::default();
            app.preview = None;
            app.preview_error.clear();
            app.preview_pane = Some(pane);
        }
        match screens.take(key) {
            Some(Ok(preview)) => {
                app.preview = Some(preview);
                app.preview_error.clear();
            }
            Some(Err(error)) => {
                app.preview = None;
                app.preview_error = error;
            }
            None => {}
        }
    } else if let Some(screens) = &app.sandbox_screens {
        screens.want(None);
    }
    if let Some(pane) = target.filter(|_| sandbox_key.is_none())
        && (Some(&pane) != app.preview_pane.as_ref()
            || app.preview_time.elapsed() >= preview_interval)
    {
        // Schedule from capture start so capture/render time doesn't
        // accumulate on top of the frame interval.
        app.preview_time = Instant::now();
        if Some(&pane) != app.preview_pane.as_ref() {
            app.preview_scroll = Scroll::default();
        }
        match crate::preview::capture(terminals, &pane) {
            Ok(preview) => {
                fit_preview(app, terminals, &pane, preview.size());
                app.preview = Some(preview);
                app.preview_error.clear();
            }
            Err(error) => {
                app.preview = None;
                app.preview_error = error.to_string();
            }
        }
        app.preview_pane = Some(pane);
    }
    capturing
}

/// Whether exited conversations were hidden when the chooser last changed it.
pub(super) fn load_hide_exited() -> bool {
    remembered("hide_exited").unwrap_or(false)
}

/// The project file rows the owner opened or folded, by folder.
pub(super) fn load_file_open() -> HashMap<String, bool> {
    chooser_choices()["project_file_open"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(folder, open)| Some((folder.clone(), open.as_bool()?)))
        .collect()
}

pub(super) fn save_file_open(open: &HashMap<String, bool>) {
    remember_value("project_file_open", serde_json::json!(open));
}

/// Ask the host to size a previewed pane that is not the preview's size, once
/// per pane and size, again after a while if it still is not: a client that
/// showed its window meanwhile sized it back. Terminals leave panes they may not
/// size as they are, and a failure leaves the preview showing the pane as is.
fn fit_preview(
    app: &mut App,
    terminals: &crate::terminal::Terminals,
    pane: &TerminalRef,
    size: (u16, u16),
) {
    let area = app.preview_area;
    // The screen's size is rows by columns.
    if area.is_empty() || size == (area.height, area.width) {
        return;
    }
    if app
        .preview_fit
        .as_ref()
        .is_some_and(|(fitted, width, height, at)| {
            fitted == pane
                && (*width, *height) == (area.width, area.height)
                && at.elapsed() < PREVIEW_REFIT
        })
    {
        return;
    }
    // Another window: the one held for the last is put back first.
    let held = app.held_fit.borrow_mut().replace(pane.clone());
    if let Some(held) = held.filter(|held| window_of(held) != window_of(pane)) {
        let _ = terminals.unfit(&held, true);
    }
    app.preview_fit = Some((pane.clone(), area.width, area.height, Instant::now()));
    let _ = terminals.fit(app.viewport.as_deref(), pane, area.width, area.height);
}

/// The window a pane's location names.
fn window_of(location: &TerminalRef) -> Option<&str> {
    vendetta_terminal::split_target(&location.target)
        .ok()
        .and_then(|(_, window, _)| window)
}

/// Puts back the window the preview held sized for the chooser's own viewport,
/// as it was, before the chooser shows a pane: the open then decides what that
/// window shows. The preview fits it again if it still shows one there.
pub(super) fn put_back_fit(app: &mut App, terminals: &crate::terminal::Terminals) {
    let held = app.held_fit.borrow_mut().take();
    if let Some(held) = held {
        let _ = terminals.unfit(&held, true);
    }
    app.preview_fit = None;
}

/// Puts back the window the preview held as the chooser closes on an error
/// or a panic; a chooser that opens something puts it back first.
pub(in crate::ui) struct Unfit(
    pub(super) Terminals,
    pub(super) std::rc::Rc<std::cell::RefCell<Option<TerminalRef>>>,
);

impl Drop for Unfit {
    fn drop(&mut self) {
        if let Some(held) = self.1.borrow_mut().take() {
            let _ = self.0.unfit(&held, true);
        }
    }
}

/// Sets the chooser's icons: in `auto`, from the fonts it remembers, with a
/// receiver of the fonts as fontconfig lists them now, or, remembering none,
/// from fontconfig at once.
pub(super) fn start_icons(
    app: &mut App,
    wake: mpsc::SyncSender<()>,
) -> Option<mpsc::Receiver<Vec<(u32, u32)>>> {
    let mode = app.config.icons;
    if mode != vendetta_ui_common::icons::Icons::Auto {
        app.icons = IconSet::detect(mode);
        return None;
    }
    let remembered: Option<Vec<(u32, u32)>> =
        serde_json::from_value(remembered_value(FONT_RANGES)).ok();
    let Some(ranges) = remembered else {
        let ranges = vendetta_ui_common::icons::nerd_fonts();
        remember_value(FONT_RANGES, serde_json::json!(ranges));
        app.icons = IconSet::with_ranges(mode, ranges);
        return None;
    };
    app.icons = IconSet::with_ranges(mode, ranges);
    let (sender, receiver) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let _ = sender.send(vendetta_ui_common::icons::nerd_fonts());
        let _ = wake.try_send(());
    });
    Some(receiver)
}

/// Each listed harness that declares its glyph large and whose glyph is one
/// character, with its colour.
pub(super) fn large_icon_requests(icons: &IconSet) -> Vec<(String, char, [u8; 3])> {
    crate::harnesses::ids()
        .into_iter()
        .filter(|provider| crate::harnesses::get(provider).is_some_and(|h| h.icon.large_glyph))
        .filter_map(|provider| {
            let (glyph, color) = icons.badge(&provider);
            let mut chars = glyph.chars();
            let (Some(glyph), None, Color::Rgb(red, green, blue)) =
                (chars.next(), chars.next(), color)
            else {
                return None;
            };
            Some((provider, glyph, [red, green, blue]))
        })
        .collect()
}

pub(super) fn remember_font_ranges(ranges: &[(u32, u32)]) {
    remember_value(FONT_RANGES, serde_json::json!(ranges));
}
