//! A borrowing bencode reader with depth and token limits, keeping where each dictionary value sits in the input.

use std::ops::Range;

/// What is wrong with the data.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Damaged(pub String);

#[derive(Debug)]
pub enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    Dict(Vec<Entry<'a>>),
}

#[derive(Debug)]
pub struct Entry<'a> {
    pub key: &'a [u8],
    pub value: Value<'a>,
    /// The value's bytes in the input, from its first byte to its last.
    pub span: Range<usize>,
}

impl<'a> Value<'a> {
    pub fn get(&self, key: &str) -> Option<&Value<'a>> {
        self.entry(key).map(|e| &e.value)
    }

    pub fn entry(&self, key: &str) -> Option<&Entry<'a>> {
        match self {
            Value::Dict(entries) => entries.iter().find(|e| e.key == key.as_bytes()),
            _ => None,
        }
    }

    pub const fn int(&self) -> Option<i64> {
        match self {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub const fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Value::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<String> {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned())
    }

    pub fn list(&self) -> Option<&[Value<'a>]> {
        match self {
            Value::List(items) => Some(items),
            _ => None,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    tokens: u32,
    max_tokens: u32,
    max_depth: u32,
}

fn damaged(what: &str) -> Damaged {
    Damaged(what.to_owned())
}

impl<'a> Reader<'a> {
    fn value(&mut self, depth: u32) -> Result<Value<'a>, Damaged> {
        self.tokens += 1;
        if self.tokens > self.max_tokens {
            return Err(damaged("too many bencode items"));
        }
        if depth > self.max_depth {
            return Err(damaged("nested too deeply"));
        }
        match self.data.get(self.pos) {
            Some(b'i') => {
                self.pos += 1;
                let end = self.find(b'e')?;
                let text = std::str::from_utf8(&self.data[self.pos..end]).map_err(|_| damaged("bad number"))?;
                let n: i64 = text.parse().map_err(|_| damaged("bad number"))?;
                self.pos = end + 1;
                Ok(Value::Int(n))
            }
            Some(b'l') => {
                self.pos += 1;
                let mut items = Vec::new();
                while self.data.get(self.pos) != Some(&b'e') {
                    items.push(self.value(depth + 1)?);
                }
                self.pos += 1;
                Ok(Value::List(items))
            }
            Some(b'd') => {
                self.pos += 1;
                let mut entries = Vec::new();
                while self.data.get(self.pos) != Some(&b'e') {
                    let key = self.string()?;
                    let start = self.pos;
                    let value = self.value(depth + 1)?;
                    entries.push(Entry {
                        key,
                        value,
                        span: start..self.pos,
                    });
                }
                self.pos += 1;
                Ok(Value::Dict(entries))
            }
            Some(b'0'..=b'9') => self.string().map(Value::Bytes),
            _ => Err(damaged("not bencode")),
        }
    }

    fn string(&mut self) -> Result<&'a [u8], Damaged> {
        let colon = self.find(b':')?;
        let len: usize = std::str::from_utf8(&self.data[self.pos..colon])
            .ok()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| damaged("bad string length"))?;
        let start = colon + 1;
        let end = start
            .checked_add(len)
            .filter(|e| *e <= self.data.len())
            .ok_or_else(|| damaged("cut short"))?;
        self.pos = end;
        Ok(&self.data[start..end])
    }

    fn find(&self, byte: u8) -> Result<usize, Damaged> {
        self.data[self.pos..]
            .iter()
            .take(24)
            .position(|b| *b == byte)
            .map(|i| self.pos + i)
            .ok_or_else(|| damaged("cut short"))
    }
}

/// Reads one value that must fill `data` exactly.
pub fn parse(data: &[u8], max_depth: u32, max_tokens: u32) -> Result<Value<'_>, Damaged> {
    let mut reader = Reader {
        data,
        pos: 0,
        tokens: 0,
        max_tokens,
        max_depth,
    };
    let value = reader.value(0)?;
    if reader.pos != data.len() {
        return Err(damaged("trailing bytes"));
    }
    Ok(value)
}

pub fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(bytes.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(bytes);
}

pub fn put_strings(out: &mut Vec<u8>, items: &[String]) {
    out.push(b'l');
    for item in items {
        put_bytes(out, item.as_bytes());
    }
    out.push(b'e');
}
