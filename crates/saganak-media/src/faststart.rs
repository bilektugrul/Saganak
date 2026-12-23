use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

const CONTAINERS: [&[u8; 4]; 9] = [
    b"moov", b"trak", b"mdia", b"minf", b"stbl", b"edts", b"dinf", b"udta", b"mvex",
];
const COPY_BUFFER: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Faststart {
    Rewritten,
    /// The index already comes first, or the file isn't a plain MP4; nothing was written.
    Unchanged,
}

struct TopBox {
    kind: [u8; 4],
    start: u64,
    size: u64,
}

/// Writes `input` to `output` with its index (the `moov` box) before the media data, like ffmpeg's `+faststart`
/// but as a copy whose progress is reported. Chunk offsets shift by the index size; 32-bit offset tables become
/// 64-bit ones when a shifted offset wouldn't fit. `on_progress` gets the bytes written so far.
pub fn rewrite(input: &Path, output: &Path, on_progress: impl FnMut(u64)) -> io::Result<Faststart> {
    rewrite_with_limit(input, output, on_progress, u64::from(u32::MAX))
}

pub fn rewrite_with_limit(
    input: &Path,
    output: &Path,
    mut on_progress: impl FnMut(u64),
    limit32: u64,
) -> io::Result<Faststart> {
    let mut file = File::open(input)?;
    let boxes = top_level(&mut file)?;
    let Some(moov_at) = boxes.iter().position(|b| &b.kind == b"moov") else {
        return Ok(Faststart::Unchanged);
    };
    let Some(first_media) = boxes.iter().position(|b| &b.kind == b"mdat") else {
        return Ok(Faststart::Unchanged);
    };
    let moov = &boxes[moov_at];
    if moov_at < first_media || moov.size > u64::from(u32::MAX) {
        return Ok(Faststart::Unchanged);
    }
    let mut moov_data = vec![0; usize::try_from(moov.size).map_err(io::Error::other)?];
    file.seek(SeekFrom::Start(moov.start))?;
    file.read_exact(&mut moov_data)?;
    let new_moov = match patch(&moov_data, false, limit32) {
        Some((data, true)) => data,
        Some(_) => match patch(&moov_data, true, limit32) {
            Some((data, _)) => data,
            None => return Ok(Faststart::Unchanged),
        },
        None => return Ok(Faststart::Unchanged),
    };
    let head = boxes.iter().take_while(|b| &b.kind == b"ftyp").count();
    let mut out = BufWriter::with_capacity(COPY_BUFFER, File::create(output)?);
    let mut written = 0u64;
    let mut buffer = vec![0; COPY_BUFFER];
    let mut copy = |b: &TopBox, out: &mut BufWriter<File>, written: &mut u64| -> io::Result<()> {
        file.seek(SeekFrom::Start(b.start))?;
        let mut left = b.size;
        while left > 0 {
            let want = usize::try_from(left.min(COPY_BUFFER as u64)).unwrap_or(COPY_BUFFER);
            file.read_exact(&mut buffer[..want])?;
            out.write_all(&buffer[..want])?;
            left -= want as u64;
            *written += want as u64;
            on_progress(*written);
        }
        Ok(())
    };
    for b in &boxes[..head] {
        copy(b, &mut out, &mut written)?;
    }
    out.write_all(&new_moov)?;
    written += new_moov.len() as u64;
    for (i, b) in boxes.iter().enumerate().skip(head) {
        if i != moov_at {
            copy(b, &mut out, &mut written)?;
        }
    }
    out.flush()?;
    Ok(Faststart::Rewritten)
}

fn broken(kind: &[u8], at: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Broken MP4 box {} at {at}", String::from_utf8_lossy(kind)),
    )
}

fn top_level(file: &mut File) -> io::Result<Vec<TopBox>> {
    let length = file.metadata()?.len();
    let mut boxes = Vec::new();
    let mut pos = 0u64;
    let mut head = [0u8; 16];
    while pos + 8 <= length {
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut head[..8])?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let kind = [head[4], head[5], head[6], head[7]];
        let mut header = 8;
        if size == 1 {
            file.read_exact(&mut head[8..16])?;
            size = u64::from_be_bytes(head[8..16].try_into().map_err(io::Error::other)?);
            header = 16;
        } else if size == 0 {
            size = length - pos;
        }
        if size < header || pos + size > length {
            return Err(broken(&kind, pos));
        }
        boxes.push(TopBox { kind, start: pos, size });
        pos += size;
    }
    Ok(boxes)
}

struct Child {
    kind: [u8; 4],
    start: usize,
    size: usize,
    header: usize,
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

/// The boxes directly inside `data[from..to]`; `None` when they don't add up.
fn children(data: &[u8], from: usize, to: usize) -> Option<Vec<Child>> {
    let mut out = Vec::new();
    let mut pos = from;
    while pos + 8 <= to {
        let mut size = u64::from(u32_at(data, pos)?);
        let kind: [u8; 4] = data[pos + 4..pos + 8].try_into().ok()?;
        let mut header = 8;
        if size == 1 {
            size = u64_at(data, pos + 8)?;
            header = 16;
        } else if size == 0 {
            size = (to - pos) as u64;
        }
        let size = usize::try_from(size).ok()?;
        if size < header || pos + size > to {
            return None;
        }
        out.push(Child {
            kind,
            start: pos,
            size,
            header,
        });
        pos += size;
    }
    Some(out)
}

fn write_box(out: &mut Vec<u8>, kind: [u8; 4], body: &[u8]) -> Option<()> {
    out.extend_from_slice(&u32::try_from(8 + body.len()).ok()?.to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(body);
    Some(())
}

/// Copies the boxes, turning `stco` into `co64` when `convert`; container sizes are recomputed.
fn rebuild(data: &[u8], from: usize, to: usize, convert: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(to - from);
    for c in children(data, from, to)? {
        let body = c.start + c.header;
        if CONTAINERS.contains(&&c.kind) {
            let inner = rebuild(data, body, c.start + c.size, convert)?;
            write_box(&mut out, c.kind, &inner)?;
        } else if &c.kind == b"stco" && convert {
            let entries = u32_at(data, body + 4)? as usize;
            let mut table = Vec::with_capacity(8 + entries * 8);
            table.extend_from_slice(data.get(body..body + 8)?);
            for i in 0..entries {
                table.extend_from_slice(&u64::from(u32_at(data, body + 8 + i * 4)?).to_be_bytes());
            }
            write_box(&mut out, *b"co64", &table)?;
        } else {
            out.extend_from_slice(&data[c.start..c.start + c.size]);
        }
    }
    Some(out)
}

/// Offset tables as (kind, entry count, position of the first entry).
fn tables(data: &[u8], from: usize, to: usize, found: &mut Vec<([u8; 4], usize, usize)>) -> Option<()> {
    for c in children(data, from, to)? {
        let body = c.start + c.header;
        if CONTAINERS.contains(&&c.kind) {
            tables(data, body, c.start + c.size, found)?;
        } else if &c.kind == b"stco" || &c.kind == b"co64" {
            found.push((c.kind, u32_at(data, body + 4)? as usize, body + 8));
        }
    }
    Some(())
}

/// The index with every chunk offset shifted by its own new size, and whether all offsets fit in 32 bits.
fn patch(moov: &[u8], convert: bool, limit32: u64) -> Option<(Vec<u8>, bool)> {
    let mut out = rebuild(moov, 0, moov.len(), convert)?;
    let shift = out.len() as u64;
    let mut found = Vec::new();
    tables(&out, 0, out.len(), &mut found)?;
    let mut fits = true;
    for (kind, entries, at) in found {
        for i in 0..entries {
            if &kind == b"stco" {
                let p = at + i * 4;
                let value = u64::from(u32_at(&out, p)?) + shift;
                fits &= value <= limit32;
                #[allow(clippy::cast_possible_truncation)]
                out[p..p + 4].copy_from_slice(&(value as u32).to_be_bytes());
            } else {
                let p = at + i * 8;
                let value = u64_at(&out, p)? + shift;
                out[p..p + 8].copy_from_slice(&value.to_be_bytes());
            }
        }
    }
    Some((out, fits))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mp4_box(kind: [u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body: Vec<u8> = parts.concat();
        let mut out = Vec::new();
        write_box(&mut out, kind, &body).unwrap();
        out
    }

    fn stco(offsets: &[u64]) -> Vec<u8> {
        let mut body = vec![0, 0, 0, 0];
        body.extend_from_slice(&u32::try_from(offsets.len()).unwrap().to_be_bytes());
        for o in offsets {
            body.extend_from_slice(&u32::try_from(*o).unwrap().to_be_bytes());
        }
        mp4_box(*b"stco", &[&body])
    }

    /// ftyp, an mdat of three chunks, then a moov whose two tracks point at them.
    fn sample(dir: &Path) -> (std::path::PathBuf, Vec<Vec<u8>>) {
        let ftyp = mp4_box(*b"ftyp", &[b"isom\0\0\x02\0isom"]);
        let chunks = vec![vec![1u8; 40], vec![2u8; 25], vec![3u8; 60]];
        let mdat = mp4_box(*b"mdat", &[&chunks[0], &chunks[1], &chunks[2]]);
        let base = ftyp.len() as u64 + 8;
        let offsets = [base, base + 40, base + 65];
        let trak = |o: &[u64]| {
            let stbl = mp4_box(*b"stbl", &[&mp4_box(*b"stsd", &[&[0; 8]]), &stco(o)]);
            let mdia = mp4_box(*b"mdia", &[&mp4_box(*b"minf", &[&stbl])]);
            mp4_box(*b"trak", &[&mp4_box(*b"tkhd", &[&[0; 12]]), &mdia])
        };
        let moov = mp4_box(
            *b"moov",
            &[
                &mp4_box(*b"mvhd", &[&[0; 20]]),
                &trak(&offsets[..2]),
                &trak(&offsets[2..]),
            ],
        );
        let path = dir.join("in.mp4");
        std::fs::write(&path, [ftyp, mdat, moov].concat()).unwrap();
        (path, chunks)
    }

    struct Parsed {
        order: Vec<String>,
        tables: Vec<(String, Vec<u64>)>,
    }

    fn parse(data: &[u8]) -> Parsed {
        fn walk(data: &[u8], from: usize, to: usize, top: bool, p: &mut Parsed) {
            for c in children(data, from, to).unwrap() {
                let kind = String::from_utf8_lossy(&c.kind).into_owned();
                if top {
                    p.order.push(kind.clone());
                }
                let body = c.start + c.header;
                if CONTAINERS.contains(&&c.kind) {
                    walk(data, body, c.start + c.size, false, p);
                } else if kind == "stco" || kind == "co64" {
                    let n = u32_at(data, body + 4).unwrap() as usize;
                    let values = (0..n)
                        .map(|i| {
                            if kind == "stco" {
                                u64::from(u32_at(data, body + 8 + i * 4).unwrap())
                            } else {
                                u64_at(data, body + 8 + i * 8).unwrap()
                            }
                        })
                        .collect();
                    p.tables.push((kind, values));
                }
            }
        }
        let mut p = Parsed {
            order: Vec::new(),
            tables: Vec::new(),
        };
        walk(data, 0, data.len(), true, &mut p);
        p
    }

    fn assert_chunks(out: &[u8], parsed: &Parsed, chunks: &[Vec<u8>]) {
        let offsets: Vec<u64> = parsed.tables.iter().flat_map(|t| t.1.clone()).collect();
        for (o, c) in offsets.iter().zip(chunks) {
            let o = usize::try_from(*o).unwrap();
            assert_eq!(&out[o..o + c.len()], c.as_slice());
        }
    }

    #[test]
    fn moves_the_index_in_front_and_shifts_offsets() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (input, chunks) = sample(dir.path());
        let output = dir.path().join("out.mp4");
        let mut last = 0;
        assert_eq!(rewrite(&input, &output, |n| last = n).unwrap(), Faststart::Rewritten);
        let out = std::fs::read(&output).unwrap();
        let parsed = parse(&out);
        assert_eq!(parsed.order, ["ftyp", "moov", "mdat"]);
        assert_eq!(
            parsed.tables.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(),
            ["stco", "stco"]
        );
        assert_chunks(&out, &parsed, &chunks);
        assert_eq!(out.len() as u64, std::fs::metadata(&input).unwrap().len());
        assert_eq!(last, out.len() as u64);
    }

    #[test]
    fn switches_to_long_offsets_when_short_ones_overflow() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (input, chunks) = sample(dir.path());
        let output = dir.path().join("out64.mp4");
        assert_eq!(
            rewrite_with_limit(&input, &output, |_| {}, 200).unwrap(),
            Faststart::Rewritten
        );
        let out = std::fs::read(&output).unwrap();
        let parsed = parse(&out);
        assert_eq!(parsed.order, ["ftyp", "moov", "mdat"]);
        assert_eq!(
            parsed.tables.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(),
            ["co64", "co64"]
        );
        assert_chunks(&out, &parsed, &chunks);
        assert_eq!(out.len() as u64, std::fs::metadata(&input).unwrap().len() + 3 * 4);
    }

    #[test]
    fn leaves_files_that_already_start_with_the_index() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let (input, _) = sample(dir.path());
        let once = dir.path().join("once.mp4");
        assert_eq!(rewrite(&input, &once, |_| {}).unwrap(), Faststart::Rewritten);
        let twice = dir.path().join("twice.mp4");
        assert_eq!(rewrite(&once, &twice, |_| {}).unwrap(), Faststart::Unchanged);
        assert!(!twice.exists());
    }
}
