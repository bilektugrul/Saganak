//! Draws which pieces a torrent has as one picture, a cell for one piece or for a few neighbours.

use saganak_torrent::details::PieceMap;
use slint::{Rgb8Pixel, SharedPixelBuffer};

const MOST_CELLS: usize = 2048;
const COLUMNS: usize = 64;
const CELL: usize = 10;

/// The colours of a cell whose pieces are all there, and of one with none.
#[derive(Clone, Copy)]
pub struct Colors {
    pub have: Rgb8Pixel,
    pub none: Rgb8Pixel,
    pub gap: Rgb8Pixel,
}

fn has(map: &PieceMap, piece: usize) -> bool {
    map.have.get(piece / 8).is_some_and(|b| b & (0x80 >> (piece % 8)) != 0)
}

pub fn count(map: &PieceMap) -> usize {
    (0..map.total as usize).filter(|p| has(map, *p)).count()
}

/// For each cell the pieces it stands for and how many of them are there.
fn cells(map: &PieceMap) -> Vec<(usize, usize)> {
    let total = map.total as usize;
    let count = total.clamp(1, MOST_CELLS);
    let mut cells = vec![(0, 0); count];
    for piece in 0..total {
        let cell = &mut cells[piece * count / total];
        cell.0 += 1;
        cell.1 += usize::from(has(map, piece));
    }
    cells
}

fn blend(c: Colors, (all, there): (usize, usize)) -> Rgb8Pixel {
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
    let cells = cells(map);
    let columns = cells.len().min(COLUMNS);
    let width = columns * CELL;
    let height = cells.len().div_ceil(columns) * CELL;
    let size = |n: usize| u32::try_from(n).unwrap_or(1);
    let mut buffer = SharedPixelBuffer::new(size(width), size(height));
    let pixels = buffer.make_mut_slice();
    pixels.fill(colors.gap);
    for (i, cell) in cells.into_iter().enumerate() {
        let color = blend(colors, cell);
        let (x, y) = (i % columns * CELL, i / columns * CELL);
        for row in y..y + CELL - 1 {
            let start = row * width + x;
            pixels[start..start + CELL - 1].fill(color);
        }
    }
    buffer
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLORS: Colors = Colors {
        have: Rgb8Pixel { r: 200, g: 0, b: 0 },
        none: Rgb8Pixel { r: 0, g: 0, b: 0 },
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
