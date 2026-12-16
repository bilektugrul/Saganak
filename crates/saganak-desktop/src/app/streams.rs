//! The stream manager and mirror details: polls the selected stream's segments while either page is open.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use saganak_domain::download::{Download, DownloadId, Status};
use saganak_domain::format;
use saganak_service::StreamTrackView;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{Presenter, later};
use crate::stream_view::{self, Filter};
use crate::{SegmentRow, SourceCard, StreamState, TimelineRun};

#[derive(Default)]
struct Page {
    id: Option<DownloadId>,
    tracks: Option<Vec<StreamTrackView>>,
    loading: bool,
    timer: Option<slint::Timer>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
    static TOKEN: Cell<i32> = const { Cell::new(0) };
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn count(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

impl Presenter {
    /// Starts or stops polling as the stream manager or mirror details open and close.
    pub(super) fn detail_page_changed(self: &Rc<Self>) {
        let Some(w) = self.window() else { return };
        let page = w.get_detail_page();
        let id = self.selected();
        if page == 0 || id.is_none() {
            PAGE.with_borrow_mut(|p| *p = Page::default());
            return;
        }
        let s = w.global::<StreamState>();
        let fresh = PAGE.with_borrow(|p| p.id != id);
        if fresh {
            PAGE.with_borrow_mut(|p| *p = Page { id, ..Page::default() });
            s.set_state(0);
            s.set_track(0);
            s.set_filter(0);
            s.set_confirm_merge(false);
        }
        let timer = slint::Timer::default();
        let weak = Rc::downgrade(self);
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(1), move || {
            if let Some(p) = weak.upgrade() {
                p.poll_stream(false);
            }
        });
        PAGE.with_borrow_mut(|p| p.timer = Some(timer));
        self.poll_stream(true);
    }

    /// Asks for the segments every second while the stream runs, every four seconds otherwise.
    fn poll_stream(&self, now: bool) {
        let Some(id) = PAGE.with_borrow(|p| p.id) else { return };
        let running = self
            .download(id)
            .is_some_and(|d| d.status.is_running() || d.status.is_pending());
        let tick = TOKEN.with(|t| {
            t.set(t.get().wrapping_add(1));
            t.get()
        });
        if PAGE.with_borrow(|p| p.loading) || (!now && !running && tick % 4 != 0) {
            return;
        }
        PAGE.with_borrow_mut(|p| p.loading = true);
        let service = self.service.clone();
        self.rt.spawn(async move {
            let tracks = service.stream_segments(id).await;
            later(move |p| p.stream_loaded(id, tracks));
        });
    }

    fn stream_loaded(&self, id: DownloadId, tracks: Option<Vec<StreamTrackView>>) {
        let current = PAGE.with_borrow_mut(|p| {
            p.loading = false;
            if p.id != Some(id) {
                return false;
            }
            if tracks.is_some() {
                p.tracks = tracks;
            }
            true
        });
        if current {
            self.show_stream();
        }
    }

    fn show_stream(&self) {
        let Some(w) = self.window() else { return };
        let s = w.global::<StreamState>();
        let Some(id) = PAGE.with_borrow(|p| p.id) else { return };
        let Some(d) = self.download(id) else {
            s.set_state(3);
            return;
        };
        let decimal = self.formats().0;
        PAGE.with_borrow(|p| fill(&s, &d, p.tracks.as_deref(), p.loading, decimal));
    }

    fn scroll_segments(&self, row: i32) {
        let Some(w) = self.window() else { return };
        let s = w.global::<StreamState>();
        s.set_scroll_to(row);
        s.set_scroll_token(s.get_scroll_token().wrapping_add(1));
    }

    pub(super) fn stream_track_picked(&self, track: i32) {
        let Some(w) = self.window() else { return };
        w.global::<StreamState>().set_track(track);
        self.show_stream();
        self.scroll_segments(0);
    }

    pub(super) fn stream_filter_picked(&self, filter: i32) {
        let Some(w) = self.window() else { return };
        w.global::<StreamState>().set_filter(filter);
        self.show_stream();
        self.scroll_segments(0);
    }

    pub(super) fn stream_timeline_picked(&self, fraction: f32) {
        let Some(w) = self.window() else { return };
        let s = w.global::<StreamState>();
        let track = usize::try_from(s.get_track()).unwrap_or(0);
        let hit = PAGE.with_borrow(|p| {
            p.tracks
                .as_ref()
                .and_then(|t| t.get(track))
                .and_then(|t| stream_view::segment_at(&t.segments, fraction))
        });
        if let Some(row) = hit {
            s.set_filter(0);
            self.show_stream();
            self.scroll_segments(count(row));
        }
    }

    pub(super) fn stream_retry_all(&self) {
        if let Some(id) = PAGE.with_borrow(|p| p.id) {
            self.service.resume(&[id]);
        }
    }

    pub(super) fn stream_retry_one(&self, index: i32) {
        let (Some(id), Some(w)) = (PAGE.with_borrow(|p| p.id), self.window()) else {
            return;
        };
        let track = usize::try_from(w.global::<StreamState>().get_track()).unwrap_or(0);
        if let Ok(index) = usize::try_from(index) {
            self.service.retry_stream_segments(id, track, BTreeSet::from([index]));
        }
    }

    pub(super) fn stream_merge(&self) {
        if let Some(id) = PAGE.with_borrow(|p| p.id) {
            self.service.merge_stream(id);
        }
    }
}

fn source_card(s: &saganak_stream::StreamSourceInfo, decimal: char) -> SourceCard {
    #[allow(clippy::cast_precision_loss)]
    let interval = if s.interval_ms > 0 {
        format!("{:.1}", s.interval_ms as f64 / 1000.0).replace('.', &decimal.to_string())
    } else {
        String::new()
    };
    SourceCard {
        host: s.host.as_str().into(),
        segments: count(s.segments),
        bytes: if s.bytes > 0 {
            format::bytes(s.bytes, decimal).into()
        } else {
            SharedString::new()
        },
        active: count(s.active),
        refused: count(s.refused),
        errors: count(s.errors),
        last_error: s.last_error.as_deref().unwrap_or_default().into(),
        waiting: if s.waiting.is_zero() {
            SharedString::new()
        } else {
            stream_view::clock(s.waiting.as_secs_f64()).into()
        },
        limit: i32::from(s.limit),
        interval: interval.into(),
    }
}

/// Puts a stream's tracks into the stream manager's and mirror details' properties.
pub fn fill(s: &StreamState<'_>, d: &Download, tracks: Option<&[StreamTrackView]>, loading: bool, decimal: char) {
    let Some(tracks) = tracks.filter(|t| !t.is_empty()) else {
        s.set_state(if loading { 0 } else { 2 });
        return;
    };
    let index = usize::try_from(s.get_track()).unwrap_or(0).min(tracks.len() - 1);
    let segments = &tracks[index].segments;
    let (failed, seconds) = stream_view::failed_total(tracks);
    let sum = stream_view::summary(segments, decimal);
    s.set_state(1);
    s.set_review(d.status == Status::Review);
    s.set_running(d.status.is_running() || d.status.is_pending());
    s.set_failed(count(failed));
    s.set_failed_duration(stream_view::clock(seconds).into());
    s.set_tracks(model(
        tracks
            .iter()
            .map(|t| SharedString::from(stream_view::label(t)))
            .collect(),
    ));
    s.set_counts(model(
        stream_view::filter_counts(segments).into_iter().map(count).collect(),
    ));
    s.set_done(count(sum.done));
    s.set_total(count(sum.total));
    s.set_waiting(count(sum.waiting));
    s.set_failed_here(count(sum.failed));
    s.set_skipped(count(sum.skipped));
    s.set_duration(sum.duration.into());
    s.set_bytes(sum.bytes.into());
    s.set_runs(model(
        sum.runs
            .iter()
            .map(|r| TimelineRun {
                start: r.start,
                width: r.width,
                status: r.status,
            })
            .collect(),
    ));
    s.set_rows(model(
        stream_view::rows(segments, Filter::from_index(s.get_filter()), decimal)
            .into_iter()
            .map(|r| SegmentRow {
                index: count(r.index),
                range: r.range.into(),
                status: r.status,
                error: r.error.into(),
                source: r.source.into(),
                bytes: r.bytes.into(),
            })
            .collect(),
    ));
    s.set_sources(model(
        stream_view::sources(tracks)
            .iter()
            .map(|x| source_card(x, decimal))
            .collect(),
    ));
}
