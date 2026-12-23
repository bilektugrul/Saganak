//! Reading a ZIP file on a server without downloading it: the list from its central directory, then single entries
//! by range.

use std::io::Write;

use saganak_domain::request::RequestOptions;

use crate::client::{HttpClient, RangeRequest, Response};
use crate::error::{DownloadError, NetCause};

/// One file in the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    /// The path inside the archive, with `/` between folders.
    pub name: String,
    pub compressed: u64,
    pub size: u64,
    /// 0 stored, 8 deflate; others can't be unpacked here.
    pub method: u16,
    pub crc: u32,
    pub encrypted: bool,
    /// Where its local header starts.
    pub offset: u64,
}

impl ZipEntry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }

    pub const fn supported(&self) -> bool {
        !self.encrypted && matches!(self.method, 0 | 8)
    }
}

const EOCD: u32 = 0x0605_4b50;
const LOCATOR: u32 = 0x0706_4b50;
const ZIP64_EOCD: u32 = 0x0606_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

fn bad(message: &str) -> DownloadError {
    DownloadError::Unknown(format!("Not a readable ZIP file: {message}"))
}

async fn range(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    first: u64,
    last: u64,
) -> Result<Vec<u8>, DownloadError> {
    let response = client
        .send(client.get(url, options, Some(&RangeRequest::closed(first, last))))
        .await?;
    match response.status().as_u16() {
        206 => response.bytes().await,
        200 => Err(DownloadError::ResumeUnsupported(
            "The server sends the whole file, so the archive's contents can't be read on their own".into(),
        )),
        _ => Err(crate::headers::error_from_response(response).await),
    }
}

/// The entries of the ZIP file at `url`, which is `total` bytes long and served by range.
pub async fn list(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    total: u64,
) -> Result<Vec<ZipEntry>, DownloadError> {
    if total < 22 {
        return Err(bad("too short"));
    }
    let tail_start = total.saturating_sub(65_557 + 20);
    let tail = range(client, url, options, tail_start, total - 1).await?;
    let at = (0..=tail.len() - 22)
        .rev()
        .find(|&i| u32_at(&tail, i) == Some(EOCD))
        .ok_or_else(|| bad("no end record"))?;
    let mut count = u64::from(u16_at(&tail, at + 10).unwrap_or(0));
    let mut cd_size = u64::from(u32_at(&tail, at + 12).unwrap_or(0));
    let mut cd_offset = u64::from(u32_at(&tail, at + 16).unwrap_or(0));
    if (count == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF)
        && at >= 20
        && u32_at(&tail, at - 20) == Some(LOCATOR)
    {
        let record = u64_at(&tail, at - 12).ok_or_else(|| bad("ZIP64 locator"))?;
        let z = if record >= tail_start {
            tail[usize::try_from(record - tail_start).unwrap_or(usize::MAX)..].to_vec()
        } else {
            range(client, url, options, record, record + 55).await?
        };
        if u32_at(&z, 0) != Some(ZIP64_EOCD) {
            return Err(bad("ZIP64 end record"));
        }
        count = u64_at(&z, 32).ok_or_else(|| bad("ZIP64 end record"))?;
        cd_size = u64_at(&z, 40).ok_or_else(|| bad("ZIP64 end record"))?;
        cd_offset = u64_at(&z, 48).ok_or_else(|| bad("ZIP64 end record"))?;
    }
    if cd_offset.saturating_add(cd_size) > total {
        return Err(bad("the list points past the end"));
    }
    let directory = if cd_offset >= tail_start {
        let from = usize::try_from(cd_offset - tail_start).unwrap_or(usize::MAX);
        tail.get(from..from + usize::try_from(cd_size).unwrap_or(0))
            .ok_or_else(|| bad("list"))?
            .to_vec()
    } else if cd_size == 0 {
        Vec::new()
    } else {
        range(client, url, options, cd_offset, cd_offset + cd_size - 1).await?
    };
    parse_directory(&directory, count)
}

fn parse_directory(d: &[u8], count: u64) -> Result<Vec<ZipEntry>, DownloadError> {
    let mut entries = Vec::with_capacity(usize::try_from(count.min(100_000)).unwrap_or(0));
    let mut i = 0;
    while u32_at(d, i) == Some(CENTRAL) {
        let field = |o| u16_at(d, i + o).map(usize::from).ok_or_else(|| bad("entry"));
        let flags = field(8)?;
        let (name_len, extra_len, comment_len) = (field(28)?, field(30)?, field(32)?);
        let mut compressed = u64::from(u32_at(d, i + 20).ok_or_else(|| bad("entry"))?);
        let mut size = u64::from(u32_at(d, i + 24).ok_or_else(|| bad("entry"))?);
        let mut offset = u64::from(u32_at(d, i + 42).ok_or_else(|| bad("entry"))?);
        let name_bytes = d.get(i + 46..i + 46 + name_len).ok_or_else(|| bad("name"))?;
        let extra = d
            .get(i + 46 + name_len..i + 46 + name_len + extra_len)
            .ok_or_else(|| bad("extra"))?;
        zip64_sizes(extra, &mut size, &mut compressed, &mut offset);
        entries.push(ZipEntry {
            name: String::from_utf8_lossy(name_bytes).replace('\\', "/"),
            compressed,
            size,
            method: u16_at(d, i + 10).unwrap_or(0),
            crc: u32_at(d, i + 16).unwrap_or(0),
            encrypted: flags & 1 == 1,
            offset,
        });
        i += 46 + name_len + extra_len + comment_len;
    }
    Ok(entries)
}

/// Fills in the 64-bit values an entry keeps in its extra field when the 32-bit ones are full.
fn zip64_sizes(extra: &[u8], size: &mut u64, compressed: &mut u64, offset: &mut u64) {
    let mut i = 0;
    while let (Some(id), Some(len)) = (u16_at(extra, i), u16_at(extra, i + 2)) {
        let len = usize::from(len);
        if id == 1 {
            let mut at = i + 4;
            for value in [size, compressed, offset] {
                if *value == 0xFFFF_FFFF
                    && let Some(v) = u64_at(extra, at)
                {
                    *value = v;
                    at += 8;
                }
            }
            return;
        }
        i += 4 + len;
    }
}

/// A reply positioned at the entry's compressed bytes.
pub async fn open_entry(
    client: &HttpClient,
    url: &str,
    options: &RequestOptions,
    entry: &ZipEntry,
) -> Result<Response, DownloadError> {
    let header = range(client, url, options, entry.offset, entry.offset + 29).await?;
    if u32_at(&header, 0) != Some(LOCAL) {
        return Err(bad("entry header"));
    }
    let start =
        entry.offset + 30 + u64::from(u16_at(&header, 26).unwrap_or(0)) + u64::from(u16_at(&header, 28).unwrap_or(0));
    if entry.compressed == 0 {
        return client
            .send(client.get(url, options, Some(&RangeRequest::closed(start, start))))
            .await;
    }
    let response = client
        .send(client.get(
            url,
            options,
            Some(&RangeRequest::closed(start, start + entry.compressed - 1)),
        ))
        .await?;
    if response.status().as_u16() == 206 {
        Ok(response)
    } else {
        Err(crate::headers::error_from_response(response).await)
    }
}

/// Unpacks an entry's bytes as they come and checks them against its CRC at the end.
pub struct Unpacker {
    deflate: Option<flate2::write::DeflateDecoder<Vec<u8>>>,
    crc: crc32fast::Hasher,
    expected: u32,
    size: u64,
    written: u64,
}

impl Unpacker {
    pub fn new(entry: &ZipEntry) -> Result<Self, DownloadError> {
        if !entry.supported() {
            return Err(DownloadError::Unknown(if entry.encrypted {
                format!("{} is encrypted", entry.name)
            } else {
                format!(
                    "{} uses a compression method ({}) Sağanak can't unpack",
                    entry.name, entry.method
                )
            }));
        }
        Ok(Self {
            deflate: (entry.method == 8).then(|| flate2::write::DeflateDecoder::new(Vec::new())),
            crc: crc32fast::Hasher::new(),
            expected: entry.crc,
            size: entry.size,
            written: 0,
        })
    }

    fn take(&mut self, out: Vec<u8>) -> Vec<u8> {
        self.crc.update(&out);
        self.written += out.len() as u64;
        out
    }

    /// The unpacked bytes for this piece of compressed data.
    pub fn push(&mut self, data: &[u8]) -> Result<Vec<u8>, DownloadError> {
        let out = match &mut self.deflate {
            None => data.to_vec(),
            Some(d) => {
                d.write_all(data).map_err(corrupt)?;
                std::mem::take(d.get_mut())
            }
        };
        Ok(self.take(out))
    }

    /// The last bytes; fails if the entry came out the wrong size or with the wrong CRC.
    pub fn finish(mut self) -> Result<Vec<u8>, DownloadError> {
        let rest = match self.deflate.take() {
            Some(d) => d.finish().map_err(corrupt)?,
            None => Vec::new(),
        };
        let rest = self.take(rest);
        if self.written != self.size || self.crc.clone().finalize() != self.expected {
            return Err(DownloadError::network(
                "An unpacked file didn't match its checksum; it will be fetched again",
                NetCause::Closed,
            ));
        }
        Ok(rest)
    }
}

/// The safe relative path for an entry name, or `None` for one that would leave the folder (`..`, a root, a drive).
pub fn safe_path(name: &str) -> Option<std::path::PathBuf> {
    let mut out = std::path::PathBuf::new();
    for part in name.replace('\\', "/").split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains(':') => return None,
            p => out.push(p),
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Unpacks a whole ZIP file held in memory into `dir`; refuses entries that would leave it. Returns the files written.
pub fn unpack_to(bytes: &[u8], dir: &std::path::Path) -> Result<usize, DownloadError> {
    if bytes.len() < 22 {
        return Err(bad("too short"));
    }
    let at = (0..=bytes.len() - 22)
        .rev()
        .find(|&i| u32_at(bytes, i) == Some(EOCD))
        .ok_or_else(|| bad("no end record"))?;
    let count = u64::from(u16_at(bytes, at + 10).unwrap_or(0));
    let cd_size = usize::try_from(u32_at(bytes, at + 12).unwrap_or(0)).unwrap_or(usize::MAX);
    let cd_offset = usize::try_from(u32_at(bytes, at + 16).unwrap_or(0)).unwrap_or(usize::MAX);
    let directory = bytes
        .get(cd_offset..cd_offset.saturating_add(cd_size))
        .ok_or_else(|| bad("list"))?;
    let entries = parse_directory(directory, count)?;
    let store = |e: std::io::Error| DownloadError::Storage(e.to_string());
    let mut written = 0;
    for entry in &entries {
        let path = dir.join(safe_path(&entry.name).ok_or_else(|| bad("an entry points outside the folder"))?);
        if entry.is_dir() {
            std::fs::create_dir_all(&path).map_err(store)?;
            continue;
        }
        let o = usize::try_from(entry.offset).unwrap_or(usize::MAX);
        if u32_at(bytes, o) != Some(LOCAL) {
            return Err(bad("entry header"));
        }
        let start =
            o + 30 + usize::from(u16_at(bytes, o + 26).unwrap_or(0)) + usize::from(u16_at(bytes, o + 28).unwrap_or(0));
        let data = bytes
            .get(start..start.saturating_add(usize::try_from(entry.compressed).unwrap_or(usize::MAX)))
            .ok_or_else(|| bad("entry data"))?;
        let mut unpacker = Unpacker::new(entry)?;
        let mut out = unpacker.push(data)?;
        out.extend(unpacker.finish()?);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(store)?;
        }
        std::fs::write(&path, out).map_err(store)?;
        written += 1;
    }
    Ok(written)
}

#[allow(clippy::needless_pass_by_value)]
fn corrupt(e: std::io::Error) -> DownloadError {
    DownloadError::network(format!("Could not unpack: {e}"), NetCause::Closed)
}

#[cfg(test)]
mod tests {
    use super::{parse_directory, safe_path, unpack_to, zip64_sizes};

    /// A ZIP file with each entry stored uncompressed.
    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in entries {
            let crc = crc32fast::hash(data);
            let offset = u32::try_from(out.len()).unwrap();
            let n = u16::try_from(name.len()).unwrap();
            let len = u32::try_from(data.len()).unwrap();
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend(crc.to_le_bytes());
            out.extend(len.to_le_bytes());
            out.extend(len.to_le_bytes());
            out.extend(n.to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(*data);
            central.extend(0x0201_4b50u32.to_le_bytes());
            central.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend(crc.to_le_bytes());
            central.extend(len.to_le_bytes());
            central.extend(len.to_le_bytes());
            central.extend(n.to_le_bytes());
            central.extend([0; 12]);
            central.extend(offset.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let cd_offset = u32::try_from(out.len()).unwrap();
        let count = u16::try_from(entries.len()).unwrap();
        let cd_size = u32::try_from(central.len()).unwrap();
        out.extend(central);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0; 4]);
        out.extend(count.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(cd_size.to_le_bytes());
        out.extend(cd_offset.to_le_bytes());
        out.extend([0; 2]);
        out
    }

    #[test]
    fn unpacks_a_whole_archive_with_either_slash() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let bytes = zip(&[
            ("manifest.json", b"{}"),
            ("icons\\a.png", b"png"),
            ("_locales/tr/m.json", b"tr"),
        ]);
        assert_eq!(unpack_to(&bytes, dir.path()).unwrap(), 3);
        assert_eq!(std::fs::read(dir.path().join("icons").join("a.png")).unwrap(), b"png");
        assert_eq!(std::fs::read(dir.path().join("_locales/tr/m.json")).unwrap(), b"tr");
    }

    #[test]
    fn refuses_entries_that_leave_the_folder() {
        let dir = saganak_tempdir::tempdir().unwrap();
        assert!(unpack_to(&zip(&[("../evil.txt", b"x")]), dir.path()).is_err());
        assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
        assert_eq!(safe_path("C:/Windows/x"), None);
        assert_eq!(safe_path("/abs/x"), Some(std::path::PathBuf::from("abs").join("x")));
        assert_eq!(safe_path("a/./b"), Some(std::path::PathBuf::from("a").join("b")));
    }

    #[test]
    fn a_damaged_entry_fails() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let mut bytes = zip(&[("a.txt", b"hello")]);
        let at = bytes.windows(5).position(|w| w == b"hello").unwrap();
        bytes[at] = b'j';
        assert!(unpack_to(&bytes, dir.path()).is_err());
    }

    #[test]
    fn reads_64_bit_sizes_from_the_extra_field() {
        let mut extra = vec![1, 0, 16, 0];
        extra.extend(5_000_000_000u64.to_le_bytes());
        extra.extend(4_000_000_000u64.to_le_bytes());
        let (mut size, mut compressed, mut offset) = (0xFFFF_FFFF, 0xFFFF_FFFF, 10);
        zip64_sizes(&extra, &mut size, &mut compressed, &mut offset);
        assert_eq!((size, compressed, offset), (5_000_000_000, 4_000_000_000, 10));
        assert_eq!(parse_directory(&[], 0).unwrap_or_default().len(), 0);
    }
}
