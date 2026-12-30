//! A torrent's file tree as rows for a list; only the rows on screen are made.

use std::cell::{Cell, RefCell};

use saganak_domain::format;
use saganak_domain::torrent::filter::Query;
use saganak_domain::torrent::{FilePriority, TorrentFile};
use slint::{Model, ModelNotify, ModelTracker};

use super::file_tree::{Check, Row, Tree};
use crate::TorrentFileRow;
use crate::order::Order;
use crate::selection::Selection;

pub const PRIORITIES: [FilePriority; 4] = [
    FilePriority::Skip,
    FilePriority::Normal,
    FilePriority::High,
    FilePriority::Maximum,
];

pub struct Files {
    pub tree: RefCell<Tree>,
    pub prio: RefCell<Vec<FilePriority>>,
    pub filter: RefCell<Query>,
    /// Bytes present per file; empty when that isn't shown.
    pub have: RefCell<Vec<u64>>,
    /// The chosen nodes.
    pub selection: RefCell<Selection<u32>>,
    pub decimal: char,
    sorted: Cell<Order>,
    notify: ModelNotify,
}

impl Files {
    pub fn new(files: &[TorrentFile], prio: Vec<FilePriority>, decimal: char) -> Self {
        Self {
            tree: RefCell::new(Tree::build(files)),
            prio: RefCell::new(prio),
            filter: RefCell::default(),
            have: RefCell::default(),
            selection: RefCell::default(),
            decimal,
            sorted: Cell::new(Order {
                column: 0,
                descending: false,
            }),
            notify: ModelNotify::default(),
        }
    }

    fn ui(&self, r: Row) -> TorrentFileRow {
        let have = self.have.borrow();
        let selection = self.selection.borrow();
        let (mut downloaded, mut remaining, mut progress) = (String::new(), String::new(), -1.0);
        if !have.is_empty() {
            let (tree, filter) = (self.tree.borrow(), self.filter.borrow());
            let here = tree.sum_under(r.node, &filter, &have);
            progress = fraction(here, r.size);
            if r.check != Check::Off {
                downloaded = format::bytes(here, self.decimal);
                let left = tree.left_under(r.node, &filter, &self.prio.borrow(), &have);
                remaining = format::bytes(left, self.decimal);
            }
        }
        TorrentFileRow {
            node: i32::try_from(r.node).unwrap_or(-1),
            depth: i32::from(r.depth),
            name: r.name.into(),
            size: format::bytes(r.size, self.decimal).into(),
            folder: r.folder,
            expanded: r.expanded,
            check: match r.check {
                Check::Off => 0,
                Check::On => 1,
                Check::Mixed => 2,
            },
            priority: r
                .priority
                .and_then(|p| PRIORITIES.iter().position(|x| *x == p))
                .map_or(-1, |i| i32::try_from(i).unwrap_or(-1)),
            progress,
            downloaded: downloaded.into(),
            remaining: remaining.into(),
            selected: selection.selected.contains(&r.node),
            focused: selection.focus == Some(r.node),
        }
    }

    pub fn changed(&self) {
        self.notify.reset();
    }

    /// The figures changed but not which rows there are, so the list keeps its place.
    pub fn repaint(&self) {
        for row in 0..self.row_count() {
            self.notify.row_changed(row);
        }
    }

    /// Puts the files in another order; they have to be repainted afterwards.
    pub fn sort(&self, order: Order) {
        self.sorted.set(order);
        self.arrange();
    }

    /// Puts the files in their order again after what they are sorted by changed.
    pub fn arrange(&self) {
        self.tree.borrow().arrange(
            self.sorted.get(),
            &self.filter.borrow(),
            &self.prio.borrow(),
            &self.have.borrow(),
        );
    }

    pub fn is_sorted_by_progress(&self) -> bool {
        matches!(self.sorted.get().column, 2 | 4 | 5)
    }

    /// The row of the focused file.
    pub fn focused_row(&self) -> Option<i32> {
        let focus = self.selection.borrow().focus?;
        let row = self.order().iter().position(|n| *n == focus)?;
        i32::try_from(row).ok()
    }

    pub fn order(&self) -> Vec<u32> {
        self.tree.borrow().shown(&self.filter.borrow())
    }
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
fn fraction(have: u64, size: u64) -> f32 {
    if size == 0 {
        1.0
    } else {
        (have as f64 / size as f64) as f32
    }
}

impl Model for Files {
    type Data = TorrentFileRow;

    fn row_count(&self) -> usize {
        self.tree
            .borrow()
            .visible(&self.filter.borrow(), &self.prio.borrow(), 0..0)
            .0
    }

    fn row_data(&self, row: usize) -> Option<TorrentFileRow> {
        let (_, rows) = self
            .tree
            .borrow()
            .visible(&self.filter.borrow(), &self.prio.borrow(), row..row + 1);
        rows.into_iter().next().map(|r| self.ui(r))
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}
