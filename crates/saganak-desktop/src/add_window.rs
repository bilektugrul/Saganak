//! How large the add window opens and where: a size for each kind of form, over the main window. The settings are placed
//! the same way.

use serde::{Deserialize, Serialize};

const LEAST: (f32, f32) = (520.0, 420.0);
/// What is left free of the screen around a window that would fill it.
const EDGE: f32 = 48.0;

/// What the window shows, by the number the interface knows it by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    File,
    Video,
    Page,
    Zip,
    List,
    Torrent,
}

impl Shape {
    pub const fn of(number: i32) -> Self {
        match number {
            1 => Self::Video,
            2 => Self::Page,
            3 => Self::Zip,
            4 => Self::List,
            5 => Self::Torrent,
            _ => Self::File,
        }
    }

    const fn first_size(self) -> (f32, f32) {
        match self {
            Self::File => (640.0, 500.0),
            Self::Video => (640.0, 736.0),
            Self::Page => (640.0, 800.0),
            Self::Zip => (640.0, 700.0),
            Self::List => (800.0, 800.0),
            Self::Torrent => (960.0, 620.0),
        }
    }
}

/// The sizes somebody gave the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    form: Option<(f32, f32)>,
    list: Option<(f32, f32)>,
    torrent: Option<(f32, f32)>,
}

impl Sizes {
    const fn slot(&mut self, shape: Shape) -> &mut Option<(f32, f32)> {
        match shape {
            Shape::List => &mut self.list,
            Shape::Torrent => &mut self.torrent,
            Shape::File | Shape::Video | Shape::Page | Shape::Zip => &mut self.form,
        }
    }

    pub const fn keep(&mut self, shape: Shape, size: (f32, f32)) {
        *self.slot(shape) = Some(size);
    }

    /// The size for `shape` on a screen with this much `room`.
    pub fn of(mut self, shape: Shape, room: Option<(f32, f32)>) -> (f32, f32) {
        fit(self.slot(shape).unwrap_or_else(|| shape.first_size()), LEAST, room)
    }
}

/// The wanted size, or what a screen with this much `room` leaves of it.
pub fn fit(wanted: (f32, f32), least: (f32, f32), room: Option<(f32, f32)>) -> (f32, f32) {
    let along = |wanted: f32, least: f32, room: Option<f32>| room.map_or(wanted, |r| wanted.min(r - EDGE)).max(least);
    (
        along(wanted.0, least.0, room.map(|r| r.0)),
        along(wanted.1, least.1, room.map(|r| r.1)),
    )
}

/// The larger of the two in each direction: the window never shrinks by itself.
pub fn grown(now: (f32, f32), wanted: (f32, f32)) -> (f32, f32) {
    (now.0.max(wanted.0), now.1.max(wanted.1))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub const fn middle(self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    /// Where something of this size goes to lie over the middle of `over`, kept inside this screen.
    pub fn place(self, over: Self, (width, height): (i32, i32)) -> (i32, i32) {
        let along = |start: i32, length: i32, from: i32, room: i32, size: i32| {
            let middle = start + (length - size) / 2;
            middle.min(from + room - size).max(from)
        };
        (
            along(over.x, over.width, self.x, self.width, width),
            along(over.y, over.height, self.y, self.height, height),
        )
    }

    /// Where something of this size at `(x, y)` goes when it has to stay inside this screen.
    pub fn hold(self, (x, y): (i32, i32), (width, height): (i32, i32)) -> (i32, i32) {
        (
            x.min(self.x + self.width - width).max(self.x),
            y.min(self.y + self.height - height).max(self.y),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    #[test]
    fn a_size_fits_the_screen_and_is_never_too_small() {
        let sizes = Sizes::default();
        assert_eq!(sizes.of(Shape::File, Some((1920.0, 1040.0))), (640.0, 500.0));
        assert_eq!(sizes.of(Shape::Page, Some((1366.0, 728.0))), (640.0, 680.0));
        assert_eq!(sizes.of(Shape::Torrent, Some((800.0, 400.0))), (752.0, 420.0));
        assert_eq!(sizes.of(Shape::List, None), (800.0, 800.0));
    }

    #[test]
    fn each_kind_keeps_a_size_of_its_own() {
        let mut sizes = Sizes::default();
        sizes.keep(Shape::Video, (700.0, 900.0));
        sizes.keep(Shape::Torrent, (1200.0, 700.0));
        let text = serde_json::to_string(&sizes).unwrap();
        let read: Sizes = serde_json::from_str(&text).unwrap();
        assert_eq!(read.of(Shape::File, None), (700.0, 900.0));
        assert_eq!(read.of(Shape::Torrent, None), (1200.0, 700.0));
        assert_eq!(read.of(Shape::List, None), (800.0, 800.0));
        let partly: Sizes = serde_json::from_str(r#"{"list":[900.0,640.0]}"#).unwrap();
        assert_eq!(partly.of(Shape::List, None), (900.0, 640.0));
        assert_eq!(partly.of(Shape::Zip, None), (640.0, 700.0));
    }

    #[test]
    fn it_only_grows() {
        assert_eq!(grown((640.0, 500.0), (640.0, 736.0)), (640.0, 736.0));
        assert_eq!(grown((700.0, 800.0), (800.0, 620.0)), (800.0, 800.0));
    }

    #[test]
    fn it_lies_over_the_main_window_inside_the_screen() {
        let main = Rect {
            x: 200,
            y: 100,
            width: 1180,
            height: 760,
        };
        assert_eq!(SCREEN.place(main, (640, 500)), (470, 230));
        let corner = Rect {
            x: 1700,
            y: 900,
            ..main
        };
        assert_eq!(SCREEN.place(corner, (640, 500)), (1280, 540));
        assert_eq!(SCREEN.place(SCREEN, (640, 500)), (640, 270));
        let left = Rect { x: -1920, ..SCREEN };
        assert_eq!(left.place(left, (640, 500)), (-1280, 270));
        assert_eq!(SCREEN.hold((470, 230), (640, 1000)), (470, 40));
        assert_eq!(SCREEN.hold((470, 230), (640, 700)), (470, 230));
    }
}
