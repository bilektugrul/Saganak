//! Keyboard shortcuts for the download list and the window.

use std::rc::Rc;

use saganak_domain::download::DownloadId;
use saganak_domain::settings::DeleteMode;
use saganak_service::Move;
use slint::ComponentHandle;

use super::{Presenter, StatusFilter, has_file, later, ui_id};
use crate::list::sends::sent_id;
use crate::os::tray;
use crate::platform::show_in_folder;

/// Where a "Move in the queue" entry or shortcut puts the waiting downloads.
pub fn move_of(action: &str) -> Option<Move> {
    match action {
        "order-top" => Some(Move::Top),
        "order-up" => Some(Move::Up),
        "order-down" => Some(Move::Down),
        "order-bottom" => Some(Move::Bottom),
        _ => None,
    }
}

/// The interface sizes, smallest first; matches the settings page.
pub const SCALES: [u16; 6] = [80, 90, 100, 110, 125, 150];

/// The next size up or down from `now`, or the default for 0.
pub fn zoom(now: u16, step: i8) -> u16 {
    if step == 0 {
        return 100;
    }
    let at = SCALES.iter().position(|&s| s >= now).unwrap_or(SCALES.len() - 1);
    let next = if step > 0 {
        (at + 1).min(SCALES.len() - 1)
    } else {
        at.saturating_sub(1)
    };
    SCALES[next]
}

impl Presenter {
    /// What a list shortcut acts on: the chosen downloads, or the focused one when none are chosen.
    fn key_targets(&self) -> Vec<DownloadId> {
        let s = self.state.borrow();
        let chosen = s.selection.targets(&s.order);
        if chosen.is_empty() {
            s.selection.focus.into_iter().collect()
        } else {
            chosen
        }
    }

    pub(super) fn list_key(self: &std::rc::Rc<Self>, action: &str) {
        let focus = self.state.borrow().selection.focus;
        let targets = self.key_targets();
        let deleted = self.state.borrow().filter.status == StatusFilter::Deleted;
        match action {
            "activate" => {
                if let Some(id) = focus {
                    self.row_activated(id);
                }
            }
            "details" => {
                if let (Some(id), Some(w)) = (focus, self.window()) {
                    w.global::<crate::DetailState>().set_focus_wanted(true);
                    w.invoke_open_details(ui_id(id));
                }
            }
            "toggle" if !deleted => {
                let running = {
                    let s = self.state.borrow();
                    s.entries().any(|d| targets.contains(&d.id) && s.can_pause(d))
                };
                if running {
                    self.pause(&targets);
                } else {
                    self.resume(&targets);
                }
            }
            "pause" if !deleted => self.pause(&targets),
            "resume" if !deleted => self.resume(&targets),
            "copy" => self.copy_links(&targets),
            "undo" => self.undo_snack(),
            "folder" if !deleted => {
                if let Some(sent) = focus.and_then(sent_id) {
                    self.show_send_folder(sent);
                    return;
                }
                let chosen = focus.and_then(|id| self.download(id)).filter(has_file);
                if let Some(path) = chosen.as_ref().and_then(Self::file_path) {
                    show_in_folder(&path);
                }
            }
            "delete-files" if !deleted && !targets.is_empty() => {
                self.ask_delete_as(targets, Some(DeleteMode::RecordAndFiles));
            }
            "delete" if !targets.is_empty() => {
                if deleted {
                    self.ask_purge(targets);
                } else {
                    self.ask_delete(targets);
                }
            }
            _ if !deleted => {
                if let Some(to) = move_of(action) {
                    self.service.move_in_queue(&targets, to);
                }
            }
            _ => {}
        }
    }

    pub(super) fn window_key(self: &Rc<Self>, action: &str) {
        match action {
            "pause-all" => self.service.pause_all(false),
            "resume-all" => self.service.resume_all(),
            "zoom-in" | "zoom-out" | "zoom-reset" => {
                let step = match action {
                    "zoom-in" => 1,
                    "zoom-out" => -1,
                    _ => 0,
                };
                self.service.update_settings(|s| s.ui_scale = zoom(s.ui_scale, step));
            }
            "show-main" => self.show_window(),
            "show-stats" => self.open_stats(),
            "show-settings" => self.open_settings(None),
            "show-logs" | "show-requests" => {
                self.show_window();
                if let Some(w) = self.window() {
                    w.set_section(if action == "show-logs" { 2 } else { 4 });
                }
            }
            "hide" if tray::installed() => later(|p| p.hide_window()),
            "hide" => later(|p| p.quit_from_close()),
            #[cfg(feature = "torrent")]
            "open-torrent" => self.open_torrent_files(),
            "quit" => self.quit_requested(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::zoom;

    #[test]
    fn zoom_steps_through_the_sizes_and_stops_at_the_ends() {
        assert_eq!(zoom(100, 1), 110);
        assert_eq!(zoom(100, -1), 90);
        assert_eq!(zoom(150, 1), 150);
        assert_eq!(zoom(80, -1), 80);
        assert_eq!(zoom(105, 1), 125, "an odd size moves on from the next one up");
        assert_eq!(zoom(125, 0), 100);
    }
}
