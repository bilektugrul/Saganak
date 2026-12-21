//! Just enough bencode to write torrents and tracker replies.

pub fn bytes(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(value);
}

pub fn int(out: &mut Vec<u8>, value: i64) {
    out.push(b'i');
    out.extend_from_slice(value.to_string().as_bytes());
    out.push(b'e');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_strings_and_numbers() {
        let mut out = Vec::new();
        bytes(&mut out, b"spam");
        int(&mut out, -3);
        assert_eq!(out, b"4:spami-3e");
    }
}
