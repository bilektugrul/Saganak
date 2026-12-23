//! Taking one file out of a downloaded archive (a ZIP on Windows, a `.tar.gz` elsewhere).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use flate2::read::{DeflateDecoder, GzDecoder};

fn bad(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, what.to_owned())
}

fn u16_at(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn u32_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]))
}

/// Writes the ZIP entry named `name` to `out`.
pub fn zip_entry(archive: &Path, name: &str, out: &Path) -> std::io::Result<()> {
    let mut file = File::open(archive)?;
    let len = file.seek(SeekFrom::End(0))?;
    let tail_len = len.min(66_000);
    file.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; usize::try_from(tail_len).map_err(|_| bad("size"))?];
    file.read_exact(&mut tail)?;
    let eocd = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(|| bad("not a ZIP"))?;
    let entries = u16_at(&tail, eocd + 10);
    let dir_size = u32_at(&tail, eocd + 12);
    let dir_at = u32_at(&tail, eocd + 16);
    file.seek(SeekFrom::Start(dir_at))?;
    let mut dir = vec![0; usize::try_from(dir_size).map_err(|_| bad("size"))?];
    file.read_exact(&mut dir)?;
    let mut at = 0;
    for _ in 0..entries {
        if dir.len() < at + 46 || dir[at..at + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err(bad("broken ZIP directory"));
        }
        let method = u16_at(&dir, at + 10);
        let packed = u32_at(&dir, at + 20);
        let name_len = u16_at(&dir, at + 28);
        let extra_len = u16_at(&dir, at + 30);
        let comment_len = u16_at(&dir, at + 32);
        let local = u32_at(&dir, at + 42);
        let entry = String::from_utf8_lossy(&dir[at + 46..at + 46 + name_len]);
        if entry == name {
            file.seek(SeekFrom::Start(local))?;
            let mut header = [0; 30];
            file.read_exact(&mut header)?;
            let skip = u16_at(&header, 26) + u16_at(&header, 28);
            file.seek(SeekFrom::Current(i64::try_from(skip).map_err(|_| bad("size"))?))?;
            let data = file.take(packed);
            let mut target = File::create(out)?;
            match method {
                0 => std::io::copy(&mut { data }, &mut target)?,
                8 => std::io::copy(&mut DeflateDecoder::new(data), &mut target)?,
                _ => return Err(bad("unsupported ZIP compression")),
            };
            return target.flush();
        }
        at += 46 + name_len + extra_len + comment_len;
    }
    Err(bad("the file isn't in the archive"))
}

fn octal(field: &[u8]) -> u64 {
    field.iter().take_while(|&&b| b != 0 && b != b' ').fold(0, |n, &b| {
        if b.is_ascii_digit() {
            n * 8 + u64::from(b - b'0')
        } else {
            n
        }
    })
}

fn text(field: &[u8]) -> String {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

/// The `path` record of a pax extended header.
fn pax_path(data: &[u8]) -> Option<String> {
    String::from_utf8_lossy(data).lines().find_map(|line| {
        line.split_once(' ')
            .and_then(|(_, kv)| kv.strip_prefix("path="))
            .map(str::to_owned)
    })
}

/// Writes the `.tar.gz` entry named `name` to `out`.
pub fn targz_entry(archive: &Path, name: &str, out: &Path) -> std::io::Result<()> {
    let mut tar = GzDecoder::new(File::open(archive)?);
    let mut header = [0u8; 512];
    let mut long_name: Option<String> = None;
    loop {
        tar.read_exact(&mut header)?;
        if header.iter().all(|&b| b == 0) {
            return Err(bad("the file isn't in the archive"));
        }
        let size = octal(&header[124..136]);
        let kind = header[156];
        let padded = size.div_ceil(512) * 512;
        let mut path = text(&header[0..100]);
        let prefix = text(&header[345..500]);
        if !prefix.is_empty() {
            path = format!("{prefix}/{path}");
        }
        if let Some(n) = long_name.take() {
            path = n;
        }
        match kind {
            b'x' | b'L' => {
                let mut data = vec![0; usize::try_from(padded).map_err(|_| bad("size"))?];
                tar.read_exact(&mut data)?;
                let data = &data[..usize::try_from(size).map_err(|_| bad("size"))?];
                long_name = if kind == b'L' { Some(text(data)) } else { pax_path(data) };
            }
            b'0' | 0 if path == name => {
                let mut target = File::create(out)?;
                std::io::copy(&mut (&mut tar).take(size), &mut target)?;
                return target.flush();
            }
            _ => {
                std::io::copy(&mut (&mut tar).take(padded), &mut std::io::sink())?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tar_header(name: &str, size: usize, kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        let s = format!("{size:011o}");
        h[124..135].copy_from_slice(s.as_bytes());
        h[156] = kind;
        h
    }

    #[test]
    fn takes_a_file_out_of_a_tar_gz_with_a_long_name() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let mut tar = Vec::new();
        tar.extend(tar_header("a/readme", 3, b'0'));
        tar.extend(b"hi\n");
        tar.resize(1024, 0);
        let long = format!("node-v26/{}/bin/node", "x".repeat(120));
        let record = format!("{} path={long}\n", long.len() + 12);
        tar.extend(tar_header("pax", record.len(), b'x'));
        let mut rec = record.into_bytes();
        rec.resize(512, 0);
        tar.extend(rec);
        tar.extend(tar_header("short", 4, b'0'));
        tar.extend(b"NODE");
        tar.resize(tar.len() + 508 + 1024, 0);
        let path = dir.path().join("a.tar.gz");
        let mut gz = flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        gz.finish().unwrap();
        let out = dir.path().join("node");
        targz_entry(&path, &long, &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"NODE");
        assert!(targz_entry(&path, "missing", &out).is_err());
    }

    #[test]
    fn takes_a_file_out_of_a_zip() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let body = b"hello zip hello zip hello zip";
        let mut packed = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        packed.write_all(body).unwrap();
        let packed = packed.finish().unwrap();
        let name = b"node-v26-win-x64/node.exe";
        let mut zip = Vec::new();
        let local_at = 0u32;
        zip.extend([0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
        zip.extend([0u8; 4]);
        zip.extend(u32::try_from(packed.len()).unwrap().to_le_bytes());
        zip.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        zip.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        zip.extend([0, 0]);
        zip.extend(name);
        zip.extend(&packed);
        let dir_at = u32::try_from(zip.len()).unwrap();
        let mut central = vec![0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 8, 0, 0, 0, 0, 0];
        central.extend([0u8; 4]);
        central.extend(u32::try_from(packed.len()).unwrap().to_le_bytes());
        central.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
        central.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        central.extend([0u8; 12]);
        central.extend(local_at.to_le_bytes());
        central.extend(name);
        let dir_size = u32::try_from(central.len()).unwrap();
        zip.extend(central);
        zip.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 1, 0, 1, 0]);
        zip.extend(dir_size.to_le_bytes());
        zip.extend(dir_at.to_le_bytes());
        zip.extend([0, 0]);
        let path = dir.path().join("a.zip");
        std::fs::write(&path, zip).unwrap();
        let out = dir.path().join("node.exe");
        zip_entry(&path, "node-v26-win-x64/node.exe", &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), body);
        assert!(zip_entry(&path, "other", &out).is_err());
    }
}
