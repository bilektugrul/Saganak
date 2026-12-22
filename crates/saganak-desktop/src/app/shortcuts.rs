//! Keyboard shortcuts for the download list and the window.

use saganak_domain::download::{DownloadId, Status};
use saganak_domain::settings::DeleteMode;
use saganak_service::Move;

use super::{Presenter, StatusFilter, later, ui_id};
use crate::platform::{open_file, show_in_folder};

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
                    w.set_selected_id(ui_id(id));
                }
            }
            "toggle" if !deleted => {
                let running = targets
                    .iter()
                    .any(|id| self.download(*id).is_some_and(|d| d.status.can_pause()));
                if running {
                    self.pause(&targets);
                } else {
                    self.resume(&targets);
                }
            }
            "pause" if !deleted => self.pause(&targets),
            "resume" if !deleted => self.resume(&targets),
            "copy" => self.copy_links(&targets),
            "undo" => {
                if self.window().is_some_and(|w| w.get_snack_shown()) {
                    self.undo_delete();
                }
            }
            "open" | "folder" if !deleted => {
                let Some(d) = focus.and_then(|id| self.download(id)) else {
                    return;
                };
                if d.status != Status::Completed {
                    return;
                }
                if let Some(path) = Self::file_path(&d) {
                    if action == "open" {
                        open_file(&path);
                    } else {
                        show_in_folder(&path);
                    }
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

    pub(super) fn window_key(&self, action: &str) {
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
            "hide" => later(|p| p.hide_window()),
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
