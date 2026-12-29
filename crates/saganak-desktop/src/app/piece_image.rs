//! Draws which pieces a torrent has as one picture, a cell for one piece or for a few neighbours.

use saganak_torrent::details::PieceMap;
use slint::{Rgb8Pixel, SharedPixelBuffer};

const MOST_CELLS: usize = 2048;
const COLUMNS: usize = 64;
const CELL: usize = 10;
const BAR: usize = 512;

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

pub fn draw(map: &PieceMap, colors: Colors) -> SharedPixelBuffer<Rgb8Pixel> {
    let cells = cells(map, MOST_CELLS);
    let columns = cells.len().min(COLUMNS);
    let width = columns * CELL;
    let height = cells.len().div_ceil(columns) * CELL;
    let size = |n: usize| u32::try_from(n).unwrap_or(1);
    let mut buffer = SharedPixelBuffer::new(size(width), size(height));
    let pixels = buffer.make_mut_slice();
    pixels.fill(colors.gap);
    for (i, cell) in cells.into_iter().enumerate() {
        let color = color(colors, cell);
        let (x, y) = (i % columns * CELL, i / columns * CELL);
        for row in y..y + CELL - 1 {
            let start = row * width + x;
            pixels[start..start + CELL - 1].fill(color);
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

    #[test]
    fn every_piece_gets_its_cell() {
        let map = PieceMap {
            have: [0b1010_0000, 0].into(),
            total: 10,
            arriving: [].into(),
        };
        assert_eq!(count(&map), 2);
        let image = draw(&map, COLORS);
        assert_eq!((image.width(), image.height()), (100, 10));
        let reds: Vec<u8> = (0..4).map(|i| image.as_slice()[i * CELL].r).collect();
        assert_eq!(reds, [200, 0, 200, 0]);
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
        let image = draw(&map, COLORS);
        let drawn: Vec<_> = (0..4).map(|i| image.as_slice()[i * CELL]).collect();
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
            have: vec![0b1111_0000; 12_500].into(),
            total: 100_000,
            arriving: [].into(),
        };
        let started = std::time::Instant::now();
        let image = draw(&map, COLORS);
        let took = started.elapsed();
        assert_eq!((image.width(), image.height()), (640, 320));
        let red = image.as_slice()[0].r;
        assert!((90..=110).contains(&red), "{red}");
        assert!(took.as_millis() < 1000, "{took:?} unoptimised");
    }
}
