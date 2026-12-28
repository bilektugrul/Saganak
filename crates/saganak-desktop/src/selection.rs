//! Which downloads are chosen in the list, which one has the keyboard focus, and where a Shift range starts.
//! Works with ids in shown order, so a refresh that moves rows keeps the choice.

use saganak_domain::download::DownloadId;
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Selection<T = DownloadId> {
    pub selected: BTreeSet<T>,
    pub anchor: Option<T>,
    pub focus: Option<T>,
}

impl<T> Default for Selection<T> {
    fn default() -> Self {
        Self {
            selected: BTreeSet::new(),
            anchor: None,
            focus: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    /// A plain click: only this one.
    Only,
    /// Ctrl: add or remove this one.
    Toggle,
    /// Shift: everything from the anchor to this one.
    Range,
    /// Ctrl+Shift: add the range to what is chosen.
    AddRange,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Move {
    Up,
    Down,
    PageUp(usize),
    PageDown(usize),
    Home,
    End,
}

impl Pick {
    pub const fn of(ctrl: bool, shift: bool) -> Self {
        match (ctrl, shift) {
            (false, false) => Self::Only,
            (true, false) => Self::Toggle,
            (false, true) => Self::Range,
            (true, true) => Self::AddRange,
        }
    }
}

fn at<T: Copy + PartialEq>(order: &[T], id: Option<T>) -> Option<usize> {
    id.and_then(|id| order.iter().position(|&o| o == id))
}

impl<T: Copy + Ord> Selection<T> {
    pub fn pick(&mut self, order: &[T], id: T, pick: Pick) {
        self.focus = Some(id);
        let range = matches!(pick, Pick::Range | Pick::AddRange);
        if range && let (Some(from), Some(to)) = (at(order, self.anchor), at(order, Some(id))) {
            if pick == Pick::Range {
                self.selected.clear();
            }
            self.selected.extend(&order[from.min(to)..=from.max(to)]);
            return;
        }
        match pick {
            Pick::Only | Pick::Range => {
                self.selected.clear();
                self.selected.insert(id);
            }
            Pick::Toggle => {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
            }
            Pick::AddRange => {
                self.selected.insert(id);
            }
        }
        self.anchor = Some(id);
    }

    /// Moves the focus with a key; Shift (`extend`) takes the range, Ctrl (`keep`) moves only the focus.
    pub fn step(&mut self, order: &[T], to: Move, extend: bool, keep: bool) -> Option<T> {
        let last = order.len().checked_sub(1)?;
        let target = match at(order, self.focus) {
            None => match to {
                Move::Up | Move::PageUp(_) | Move::End => last,
                _ => 0,
            },
            Some(i) => match to {
                Move::Up => i.saturating_sub(1),
                Move::Down => (i + 1).min(last),
                Move::PageUp(n) => i.saturating_sub(n.max(1)),
                Move::PageDown(n) => (i + n.max(1)).min(last),
                Move::Home => 0,
                Move::End => last,
            },
        };
        let id = order[target];
        if keep && !extend {
            self.focus = Some(id);
        } else {
            self.pick(order, id, if extend { Pick::Range } else { Pick::Only });
        }
        Some(id)
    }

    /// Ctrl+Space: adds or removes the focused download.
    pub fn toggle_focus(&mut self) {
        if let Some(id) = self.focus {
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
            self.anchor = Some(id);
        }
    }

    pub fn all(&mut self, order: &[T]) {
        self.selected.extend(order);
        if self.focus.is_none() {
            self.focus = order.first().copied();
            self.anchor = self.focus;
        }
    }

    pub fn clear(&mut self) {
        self.selected.clear();
    }

    /// Keeps only what is still shown: a focus that went moves to the row now in its place.
    pub fn prune(&mut self, old: &[T], new: &[T]) {
        if !self.selected.is_empty() {
            let shown: BTreeSet<T> = new.iter().copied().collect();
            self.selected.retain(|id| shown.contains(id));
        }
        if self.focus.is_some() && at(new, self.focus).is_none() {
            let place = at(old, self.focus).unwrap_or(0);
            self.focus = new.get(place.min(new.len().saturating_sub(1))).copied();
        }
        if at(new, self.anchor).is_none() {
            self.anchor = self.focus;
        }
    }

    /// The chosen downloads in shown order.
    pub fn targets(&self, order: &[T]) -> Vec<T> {
        order.iter().copied().filter(|id| self.selected.contains(id)).collect()
    }

    pub fn single(&self) -> Option<T> {
        (self.selected.len() == 1).then(|| *self.selected.iter().next().expect("one is chosen"))
    }
}

/// The downloads whose row looks different after a change: chosen or not, focused or not.
pub fn changed(before: &Selection, after: &Selection) -> BTreeSet<DownloadId> {
    let mut ids: BTreeSet<DownloadId> = before.selected.symmetric_difference(&after.selected).copied().collect();
    if before.focus != after.focus {
        ids.extend(before.focus);
        ids.extend(after.focus);
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::{Move, Pick, Selection, changed};
    use saganak_domain::download::DownloadId;

    fn order(ids: &[i64]) -> Vec<DownloadId> {
        ids.iter().copied().map(DownloadId).collect()
    }

    fn chosen(s: &Selection) -> Vec<i64> {
        s.selected.iter().map(|d| d.0).collect()
    }

    #[test]
    fn clicks_with_ctrl_and_shift() {
        let o = order(&[5, 1, 4, 2, 3]);
        let mut s = Selection::<DownloadId>::default();
        s.pick(&o, DownloadId(1), Pick::Only);
        s.pick(&o, DownloadId(2), Pick::Range);
        assert_eq!(chosen(&s), [1, 2, 4]);
        assert_eq!((s.anchor, s.focus), (Some(DownloadId(1)), Some(DownloadId(2))));
        s.pick(&o, DownloadId(5), Pick::Range);
        assert_eq!(chosen(&s), [1, 5], "a new range replaces the old one and can go up");
        s.pick(&o, DownloadId(3), Pick::Toggle);
        assert_eq!((chosen(&s), s.anchor), (vec![1, 3, 5], Some(DownloadId(3))));
        s.pick(&o, DownloadId(4), Pick::AddRange);
        assert_eq!(chosen(&s), [1, 2, 3, 4, 5]);
        s.pick(&o, DownloadId(4), Pick::Toggle);
        assert_eq!(chosen(&s), [1, 2, 3, 5]);
        s.pick(&o, DownloadId(2), Pick::Only);
        assert_eq!(chosen(&s), [2]);
    }

    #[test]
    fn shift_with_a_hidden_anchor_starts_from_the_click() {
        let o = order(&[1, 2, 3]);
        let mut s = Selection {
            anchor: Some(DownloadId(9)),
            ..Selection::default()
        };
        s.pick(&o, DownloadId(3), Pick::Range);
        assert_eq!((chosen(&s), s.anchor), (vec![3], Some(DownloadId(3))));
    }

    #[test]
    fn keys_move_the_focus_and_extend() {
        let o = order(&[1, 2, 3, 4, 5, 6]);
        let mut s = Selection::<DownloadId>::default();
        assert_eq!(s.step(&o, Move::Down, false, false), Some(DownloadId(1)));
        s.step(&o, Move::Down, false, false);
        s.step(&o, Move::Down, true, false);
        assert_eq!(chosen(&s), [2, 3]);
        s.step(&o, Move::Down, false, true);
        s.step(&o, Move::Down, false, true);
        s.toggle_focus();
        assert_eq!(chosen(&s), [2, 3, 5], "Ctrl moves only the focus, Ctrl+Space adds it");
        s.step(&o, Move::PageDown(10), false, false);
        assert_eq!((chosen(&s), s.focus), (vec![6], Some(DownloadId(6))));
        s.step(&o, Move::PageUp(2), true, false);
        assert_eq!(chosen(&s), [4, 5, 6]);
        s.step(&o, Move::Home, false, false);
        assert_eq!(chosen(&s), [1]);
        assert_eq!(
            Selection::<DownloadId>::default().step(&[], Move::End, false, false),
            None
        );
    }

    #[test]
    fn prune_moves_the_focus_to_the_row_in_its_place() {
        let mut s = Selection::<DownloadId>::default();
        let old = order(&[1, 2, 3, 4]);
        s.pick(&old, DownloadId(2), Pick::Only);
        s.pick(&old, DownloadId(3), Pick::Toggle);
        s.prune(&old, &order(&[1, 3, 4]));
        assert_eq!((chosen(&s), s.focus), (vec![3], Some(DownloadId(3))));
        s.pick(&old, DownloadId(4), Pick::Only);
        s.prune(&order(&[1, 3, 4]), &order(&[1, 3]));
        assert_eq!(
            (chosen(&s), s.focus, s.anchor),
            (vec![], Some(DownloadId(3)), Some(DownloadId(3)))
        );
        s.prune(&order(&[1, 3]), &[]);
        assert_eq!(s.focus, None);
    }

    #[test]
    fn only_rows_that_look_different_are_redrawn() {
        let o = order(&[1, 2, 3, 4]);
        let mut a = Selection::default();
        a.pick(&o, DownloadId(1), Pick::Only);
        let mut b = a.clone();
        b.pick(&o, DownloadId(3), Pick::Toggle);
        assert_eq!(changed(&a, &b).into_iter().map(|d| d.0).collect::<Vec<_>>(), [1, 3]);
        assert!(changed(&b, &b).is_empty());
    }

    #[test]
    fn targets_follow_the_shown_order() {
        let o = order(&[3, 1, 2]);
        let mut s = Selection::<DownloadId>::default();
        s.all(&o);
        assert_eq!(s.targets(&o), o);
        assert_eq!((s.focus, s.single()), (Some(DownloadId(3)), None));
        s.clear();
        s.pick(&o, DownloadId(2), Pick::Toggle);
        assert_eq!(s.single(), Some(DownloadId(2)));
    }
}
