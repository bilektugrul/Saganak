//! Draws which pieces a torrent has as one picture, a cell for one piece or for a few neighbours.

use saganak_torrent::details::PieceMap;
use slint::{Rgb8Pixel, SharedPixelBuffer};

const MOST_CELLS: usize = 8192;
/// The least and the most a cell measures with the gap after it, before the screen's scale.
const CELL: (f32, f32) = (8.0, 14.0);
const BAR: usize = 512;

/// The pixels there are for the picture; a taller one is scrolled.
#[derive(Clone, Copy)]
pub struct Room {
    pub width: usize,
    pub height: usize,
    pub scale: f32,
}

impl Room {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn pixels(self, length: f32) -> usize {
        (length * self.scale).round().max(1.0) as usize
    }

    /// The biggest cells that all fit, or the smallest ones.
    fn cell(self, count: usize) -> usize {
        let (least, most) = (self.pixels(CELL.0), self.pixels(CELL.1));
        let fits = |cell: &usize| count.div_ceil((self.width / cell).max(1)) * cell <= self.height;
        (least..=most).rev().find(fits).unwrap_or(least)
    }
}

/// The colours of a cell whose pieces are all there, of one with none, and of one with a piece on its way.
#[derive(Clone, Copy)]
pub struct Colors {
    pub have: Rgb8Pixel,
    pub none: Rgb8Pixel,
    pub arriving: Rgb8Pixel,
    pub gap: Rgb8Pixel,
}

/// How many pieces a cell stands for, how many of them are there, and whether one is on its way.
#[derive(Clone, Copy, Default)]
struct Cell {
    all: usize,
    there: usize,
    arriving: bool,
}

fn has(map: &PieceMap, piece: usize) -> bool {
    map.have.get(piece / 8).is_some_and(|b| b & (0x80 >> (piece % 8)) != 0)
}

pub fn count(map: &PieceMap) -> usize {
    (0..map.total as usize).filter(|p| has(map, *p)).count()
}

fn cells(map: &PieceMap, most: usize) -> Vec<Cell> {
    let total = map.total as usize;
    let count = total.clamp(1, most);
    let mut cells = vec![Cell::default(); count];
    for piece in 0..total {
        let cell = &mut cells[piece * count / total];
        cell.all += 1;
        cell.there += usize::from(has(map, piece));
    }
    for piece in map.arriving.iter().map(|p| *p as usize).filter(|p| *p < total) {
        cells[piece * count / total].arriving = true;
    }
    cells
}

fn color(c: Colors, Cell { all, there, arriving }: Cell) -> Rgb8Pixel {
    if arriving && there < all {
        return c.arriving;
    }
    let mix = |a: u8, b: u8| {
        let sum = usize::from(a) * there + usize::from(b) * (all - there);
        u8::try_from(sum / all.max(1)).unwrap_or(u8::MAX)
    };
    if all == 0 {
        return c.none;
    }
    Rgb8Pixel::new(
        mix(c.have.r, c.none.r),
        mix(c.have.g, c.none.g),
        mix(c.have.b, c.none.b),
    )
}

/// In the pixels of the screen, so nothing has to be stretched.
pub fn draw(map: &PieceMap, colors: Colors, room: Room) -> SharedPixelBuffer<Rgb8Pixel> {
    let cells = cells(map, MOST_CELLS);
    let size = room.cell(cells.len());
    let square = size - room.pixels(1.0).min(size - 1);
    let columns = (room.width / size).clamp(1, cells.len());
    let width = columns * size;
    let height = cells.len().div_ceil(columns) * size;
    let edge = |n: usize| u32::try_from(n).unwrap_or(1);
    let mut buffer = SharedPixelBuffer::new(edge(width), edge(height));
    let pixels = buffer.make_mut_slice();
    pixels.fill(colors.gap);
    for (i, cell) in cells.into_iter().enumerate() {
        let color = color(colors, cell);
        let (x, y) = (i % columns * size, i / columns * size);
        for row in y..y + square {
            let start = row * width + x;
            pixels[start..start + square].fill(color);
        }
    }
    buffer
}

/// The same as one line, a pixel for one piece or for a few neighbours; from right to left when `mirrored`.
pub fn bar(map: &PieceMap, colors: Colors, mirrored: bool) -> SharedPixelBuffer<Rgb8Pixel> {
    let mut line: Vec<Rgb8Pixel> = cells(map, BAR).into_iter().map(|cell| color(colors, cell)).collect();
    if mirrored {
        line.reverse();
    }
    let mut buffer = SharedPixelBuffer::new(u32::try_from(line.len()).unwrap_or(1), 1);
    buffer.make_mut_slice().copy_from_slice(&line);
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: Colors = Colors {
        have: Rgb8Pixel { r: 200, g: 0, b: 0 },
        none: Rgb8Pixel { r: 0, g: 0, b: 0 },
        arriving: Rgb8Pixel { r: 0, g: 200, b: 0 },
        gap: Rgb8Pixel { r: 9, g: 9, b: 9 },
    };

    const fn room(width: usize, height: usize, scale: f32) -> Room {
        Room { width, height, scale }
    }

    #[test]
    fn every_piece_gets_its_cell() {
        let map = PieceMap {
            have: [0b1010_0000, 0].into(),
            total: 10,
            arriving: [].into(),
        };
        assert_eq!(count(&map), 2);
        let image = draw(&map, COLORS, room(1000, 300, 1.0));
        assert_eq!((image.width(), image.height()), (140, 14));
        let reds: Vec<u8> = (0..4).map(|i| image.as_slice()[i * 14].r).collect();
        assert_eq!(reds, [200, 0, 200, 0]);
        let row: Vec<u8> = image.as_slice()[11..15].iter().map(|p| p.r).collect();
        assert_eq!(row, [200, 200, 9, 0], "a gap of one pixel after a cell");
    }

    #[test]
    fn the_cells_follow_the_room_and_the_scale() {
        let map = |total: u32| PieceMap {
            have: vec![0xff; total.div_ceil(8) as usize].into(),
            total,
            arriving: [].into(),
        };
        let size = |total, room| {
            let image = draw(&map(total), COLORS, room);
            (image.width(), image.height())
        };
        assert_eq!(size(1217, room(1690, 300, 1.0)), (1680, 154), "120 in a row");
        assert_eq!(size(1217, room(3380, 600, 2.0)), (3360, 308), "twice as fine");
        assert_eq!(size(1217, room(690, 200, 1.0)), (690, 180), "smaller to fit");
        assert_eq!(size(8000, room(800, 200, 1.0)), (800, 640), "scrolled");
        assert_eq!(size(3, room(5, 0, 1.0)), (8, 24), "hardly any room");
    }

    #[test]
    fn arriving_pieces_stand_out_until_they_are_here() {
        let red = Rgb8Pixel::new(200, 0, 0);
        let green = Rgb8Pixel::new(0, 200, 0);
        let black = Rgb8Pixel::new(0, 0, 0);
        let map = PieceMap {
            have: [0b1000_0000].into(),
            total: 4,
            arriving: [0, 2].into(),
        };
        let image = draw(&map, COLORS, room(1000, 300, 1.0));
        let drawn: Vec<_> = (0..4).map(|i| image.as_slice()[i * 14]).collect();
        assert_eq!(drawn, [red, black, green, black]);
        assert_eq!(bar(&map, COLORS, false).as_slice(), [red, black, green, black]);
        assert_eq!(bar(&map, COLORS, true).as_slice(), [black, green, black, red]);
    }

    #[test]
    fn one_arriving_piece_shows_in_a_long_bar() {
        let map = PieceMap {
            have: vec![0; 125].into(),
            total: 1000,
            arriving: [999].into(),
        };
        let bar = bar(&map, COLORS, false);
        assert_eq!((bar.width(), bar.height()), (512, 1));
        let green: Vec<_> = (0..512).filter(|i| bar.as_slice()[*i].g > 0).collect();
        assert_eq!(green, [511]);
    }

    #[test]
    fn many_pieces_share_cells_and_draw_fast() {
        let map = PieceMap {
            have: vec![0b1010_1010; 12_500].into(),
            total: 100_000,
            arriving: [].into(),
        };
        let started = std::time::Instant::now();
        let image = draw(&map, COLORS, room(1024, 300, 1.0));
        let took = started.elapsed();
        assert_eq!((image.width(), image.height()), (1024, 512));
        let red = image.as_slice()[0].r;
        assert!((90..=110).contains(&red), "{red}");
        assert!(took.as_millis() < 1000, "{took:?} unoptimised");
    }
}
