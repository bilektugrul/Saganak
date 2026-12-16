text_enum! {
    pub enum ChecksumType {
        Md5 = "MD5",
        Sha1 = "SHA1",
        Sha256 = "SHA256",
        Sha512 = "SHA512",
    }
}

impl ChecksumType {
    pub const fn hex_len(self) -> usize {
        match self {
            Self::Md5 => 32,
            Self::Sha1 => 40,
            Self::Sha256 => 64,
            Self::Sha512 => 128,
        }
    }

    /// The algorithm a hex digest of this length comes from.
    pub fn guess(hex: &str) -> Option<Self> {
        let len = hex.trim().len();
        Self::ALL.iter().copied().find(|kind| kind.hex_len() == len)
    }
}

/// A checksum to verify a finished file against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checksum {
    pub kind: ChecksumType,
    pub expected: String,
    /// Filled in once the file has been read.
    pub actual: Option<String>,
}

impl Checksum {
    /// `None` until the file has been checked.
    pub fn verified(&self) -> Option<bool> {
        self.actual.as_deref().map(|actual| matches(&self.expected, actual))
    }
}

pub fn matches(expected: &str, actual: &str) -> bool {
    expected.trim().eq_ignore_ascii_case(actual.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_by_length_and_compares_without_case() {
        assert_eq!(ChecksumType::guess(&"a".repeat(64)), Some(ChecksumType::Sha256));
        assert_eq!(ChecksumType::guess("abc"), None);
        let check = Checksum {
            kind: ChecksumType::Md5,
            expected: " ABCD ".into(),
            actual: Some("abcd".into()),
        };
        assert_eq!(check.verified(), Some(true));
    }
}
