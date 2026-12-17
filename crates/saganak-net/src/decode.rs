//! Undoing `Content-Encoding` (gzip, deflate, Brotli, Zstandard) on a body read piece by piece.

use std::io::{self, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Gzip,
    Deflate,
    Brotli,
    Zstd,
}

impl Encoding {
    /// The encoding a `Content-Encoding` value names; `None` for identity, a chain or one this can't undo.
    pub fn from_header(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "gzip" | "x-gzip" => Some(Self::Gzip),
            "deflate" => Some(Self::Deflate),
            "br" => Some(Self::Brotli),
            "zstd" => Some(Self::Zstd),
            _ => None,
        }
    }

    /// Whether a file with this name is already the compressed file itself, as a `.tar.gz` sent with
    /// `Content-Encoding: gzip` is; browsers keep such files as they come.
    pub fn is_file_format(self, file_name: &str) -> bool {
        let lower = file_name.to_ascii_lowercase();
        let exts: &[&str] = match self {
            Self::Gzip => &[".gz", ".tgz", ".svgz"],
            Self::Deflate => &[".zz"],
            Self::Brotli => &[".br"],
            Self::Zstd => &[".zst", ".zstd", ".tzst"],
        };
        exts.iter().any(|e| lower.ends_with(e))
    }

    /// What a request accepts when it is going to decode the reply itself.
    pub const ACCEPTED: &'static str = "gzip, deflate, br, zstd";
}

enum Inner {
    Gzip(flate2::write::MultiGzDecoder<Vec<u8>>),
    Deflate(flate2::write::ZlibDecoder<Vec<u8>>),
    RawDeflate(flate2::write::DeflateDecoder<Vec<u8>>),
    Brotli(Box<brotli_decompressor::DecompressorWriter<Vec<u8>>>),
    Zstd(zstd::stream::write::Decoder<'static, Vec<u8>>),
}

/// Takes compressed pieces and gives back what they decode to so far.
pub struct Decoder {
    inner: Inner,
    /// `deflate` is meant to be zlib-wrapped, but some servers send raw deflate; the first bytes tell.
    deflate_checked: bool,
}

impl Decoder {
    pub fn new(encoding: Encoding) -> io::Result<Self> {
        let inner = match encoding {
            Encoding::Gzip => Inner::Gzip(flate2::write::MultiGzDecoder::new(Vec::new())),
            Encoding::Deflate => Inner::Deflate(flate2::write::ZlibDecoder::new(Vec::new())),
            Encoding::Brotli => Inner::Brotli(Box::new(brotli_decompressor::DecompressorWriter::new(
                Vec::new(),
                64 * 1024,
            ))),
            Encoding::Zstd => Inner::Zstd(zstd::stream::write::Decoder::new(Vec::new())?),
        };
        Ok(Self {
            inner,
            deflate_checked: encoding != Encoding::Deflate,
        })
    }

    /// Feeds `data` and returns the bytes it decoded to.
    pub fn push(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        if !self.deflate_checked && !data.is_empty() {
            self.deflate_checked = true;
            let zlib =
                data.len() >= 2 && data[0] & 0x0f == 8 && u16::from_be_bytes([data[0], data[1]]).is_multiple_of(31);
            if !zlib {
                self.inner = Inner::RawDeflate(flate2::write::DeflateDecoder::new(Vec::new()));
            }
        }
        match &mut self.inner {
            Inner::Gzip(d) => {
                d.write_all(data)?;
                Ok(std::mem::take(d.get_mut()))
            }
            Inner::Deflate(d) => {
                d.write_all(data)?;
                Ok(std::mem::take(d.get_mut()))
            }
            Inner::RawDeflate(d) => {
                d.write_all(data)?;
                Ok(std::mem::take(d.get_mut()))
            }
            Inner::Brotli(d) => {
                d.write_all(data)?;
                Ok(std::mem::take(d.get_mut()))
            }
            Inner::Zstd(d) => {
                d.write_all(data)?;
                d.flush()?;
                Ok(std::mem::take(d.get_mut()))
            }
        }
    }

    /// Ends the body: returns what was still held back, or an error if it was cut short.
    pub fn finish(self) -> io::Result<Vec<u8>> {
        match self.inner {
            Inner::Gzip(d) => d.finish(),
            Inner::Deflate(d) => d.finish(),
            Inner::RawDeflate(d) => d.finish(),
            Inner::Brotli(d) => d
                .into_inner()
                .map_err(|_| io::Error::new(io::ErrorKind::UnexpectedEof, "Brotli body cut short")),
            Inner::Zstd(mut d) => {
                d.flush()?;
                Ok(d.into_inner())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::io::Write;

    use super::{Decoder, Encoding};

    fn roundtrip(encoding: Encoding, packed: &[u8], plain: &[u8]) {
        let mut d = Decoder::new(encoding).unwrap();
        let mut out = Vec::new();
        for piece in packed.chunks(7) {
            out.extend(d.push(piece).unwrap());
        }
        out.extend(d.finish().unwrap());
        assert_eq!(out, plain, "{encoding:?}");
    }

    #[test]
    fn decodes_every_encoding_piece_by_piece() {
        let plain: Vec<u8> = (0..20_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&plain).unwrap();
        roundtrip(Encoding::Gzip, &gz.finish().unwrap(), &plain);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&plain).unwrap();
        roundtrip(Encoding::Deflate, &z.finish().unwrap(), &plain);
        let mut raw = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        raw.write_all(&plain).unwrap();
        roundtrip(Encoding::Deflate, &raw.finish().unwrap(), &plain);
        roundtrip(Encoding::Zstd, &zstd::encode_all(plain.as_slice(), 3).unwrap(), &plain);
        let mut br = Vec::new();
        brotli_decompressor_test_encode(&plain, &mut br);
        if !br.is_empty() {
            roundtrip(Encoding::Brotli, &br, &plain);
        }
    }

    /// A stored (uncompressed) Brotli stream, so the test needs no encoder: one meta-block per 64 KiB.
    fn brotli_decompressor_test_encode(plain: &[u8], out: &mut Vec<u8>) {
        // WBITS = 16: bit 0 = 0.
        let mut bits: Vec<bool> = vec![false];
        let push = |bits: &mut Vec<bool>, value: u64, n: u32| {
            for i in 0..n {
                bits.push(value >> i & 1 == 1);
            }
        };
        for chunk in plain.chunks(65_536) {
            push(&mut bits, 0, 1); // ISLAST = 0
            push(&mut bits, 0, 2); // MNIBBLES = 4
            push(&mut bits, (chunk.len() - 1) as u64, 16);
            push(&mut bits, 1, 1); // ISUNCOMPRESSED
            while !bits.len().is_multiple_of(8) {
                bits.push(false);
            }
            for &b in chunk {
                push(&mut bits, u64::from(b), 8);
            }
        }
        push(&mut bits, 1, 1); // ISLAST
        push(&mut bits, 1, 1); // ISLASTEMPTY
        while !bits.len().is_multiple_of(8) {
            bits.push(false);
        }
        for byte in bits.chunks(8) {
            out.push(
                byte.iter()
                    .enumerate()
                    .fold(0u8, |acc, (i, &b)| acc | (u8::from(b) << i)),
            );
        }
    }

    #[test]
    fn keeps_files_that_are_the_archive_itself() {
        assert!(Encoding::Gzip.is_file_format("linux-6.0.tar.gz"));
        assert!(!Encoding::Gzip.is_file_format("data.json"));
        assert_eq!(Encoding::from_header(" X-GZIP "), Some(Encoding::Gzip));
        assert_eq!(Encoding::from_header("gzip, br"), None);
    }
}
