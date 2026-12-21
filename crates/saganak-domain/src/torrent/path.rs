use serde::{Deserialize, Serialize};

/// A file's place inside a torrent, its parts joined with `/`; one allocation per file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RelPath(Box<str>);

impl RelPath {
    pub fn from_parts(parts: &[impl AsRef<str>]) -> Self {
        let mut text = String::new();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                text.push('/');
            }
            text.push_str(part.as_ref());
        }
        Self(text.into_boxed_str())
    }

    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn parent(&self) -> Option<&str> {
        self.0.rsplit_once('/').map(|(parent, _)| parent)
    }

    pub fn file_name(&self) -> &str {
        self.0.rsplit_once('/').map_or(&self.0, |(_, name)| name)
    }
}
