//! The order a click on a table's titles asks for.

use std::cmp::Ordering;

/// The column of a table that keeps its own order.
pub const OWN: i32 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Order {
    pub column: i32,
    pub descending: bool,
}

impl Order {
    /// A click on a title: the same one turns the order around.
    pub fn flipped(self, column: i32, largest_first: bool) -> Self {
        Self {
            column,
            descending: if self.column == column {
                !self.descending
            } else {
                largest_first
            },
        }
    }

    /// The same for a table whose own order no title stands for: a third click brings that back.
    pub fn clicked(self, column: i32, largest_first: bool) -> Self {
        if self.column == column && self.descending != largest_first {
            Self {
                column: OWN,
                descending: false,
            }
        } else {
            self.flipped(column, largest_first)
        }
    }
}

/// Compares two figures; one that isn't known comes last in both directions.
pub fn compare<T: Ord>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if descending => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (a, b) => a.is_none().cmp(&b.is_none()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_turn_the_order_around_and_then_back_to_the_tables_own() {
        let order = |column, descending| Order { column, descending };
        let own = order(OWN, false);
        assert_eq!(own.clicked(3, true), order(3, true));
        assert_eq!(order(3, true).clicked(3, true), order(3, false));
        assert_eq!(order(3, false).clicked(3, true), own);
        assert_eq!(order(3, false).clicked(0, false), order(0, false));
        assert_eq!(order(0, false).clicked(0, false), order(0, true));
        assert_eq!(order(0, true).clicked(0, false), own);
        assert_eq!(order(0, true).flipped(0, false), order(0, false));
    }

    #[test]
    fn unknown_figures_come_last_in_both_directions() {
        for (descending, sorted) in [(false, [Some(1), Some(2), None]), (true, [Some(2), Some(1), None])] {
            let mut list = [None, Some(2), Some(1)];
            list.sort_by(|a, b| compare(*a, *b, descending));
            assert_eq!(list, sorted);
        }
    }
}
