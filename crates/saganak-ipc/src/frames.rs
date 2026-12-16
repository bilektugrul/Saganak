//! Native messaging frames: a 4-byte length in the machine's byte order, then that many bytes of UTF-8 JSON.

use std::io::{self, Read, Write};

const MAX: usize = 64 * 1024 * 1024;

/// One frame's text; `None` when the input ended first.
pub fn read(input: &mut impl Read) -> io::Result<Option<String>> {
    let mut header = [0_u8; 4];
    match input.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let length = usize::try_from(u32::from_ne_bytes(header)).unwrap_or(usize::MAX);
    if length > MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {length}"),
        ));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    String::from_utf8(body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write(output: &mut impl Write, text: &str) -> io::Result<()> {
    let length =
        u32::try_from(text.len()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    output.write_all(&length.to_ne_bytes())?;
    output.write_all(text.as_bytes())?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut buf = Vec::new();
        write(&mut buf, r#"{"type":"ping"}"#).unwrap_or_default();
        assert_eq!(&buf[..4], &15_u32.to_ne_bytes());
        let mut input = buf.as_slice();
        assert_eq!(read(&mut input).ok().flatten().as_deref(), Some(r#"{"type":"ping"}"#));
        assert_eq!(read(&mut input).ok().flatten(), None);
        let mut huge = &u32::MAX.to_ne_bytes()[..];
        assert!(read(&mut huge).is_err());
    }
}
