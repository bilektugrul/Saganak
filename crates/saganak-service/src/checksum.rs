use std::fmt::Write as _;
use std::io::{self, Read};

use md5::Md5;
use saganak_domain::checksum::ChecksumType;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

fn digest<D: Digest>(mut input: impl Read) -> io::Result<String> {
    let mut hasher = D::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

/// The lower-case hex digest of everything `input` gives.
pub fn compute(input: impl Read, kind: ChecksumType) -> io::Result<String> {
    match kind {
        ChecksumType::Md5 => digest::<Md5>(input),
        ChecksumType::Sha1 => digest::<Sha1>(input),
        ChecksumType::Sha256 => digest::<Sha256>(input),
        ChecksumType::Sha512 => digest::<Sha512>(input),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digests() {
        assert_eq!(
            compute(&b"abc"[..], ChecksumType::Md5).unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            compute(&b"abc"[..], ChecksumType::Sha1).unwrap(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            compute(&b"abc"[..], ChecksumType::Sha256).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(compute(&b""[..], ChecksumType::Sha512).unwrap().len(), 128);
    }
}
