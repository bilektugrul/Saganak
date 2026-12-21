//! Reading values a newer version may have written: names this version doesn't know are skipped or replaced by the
//! default instead of failing the whole read.

use std::borrow::Cow;
use std::str::FromStr;

use serde::{Deserialize, Deserializer};

/// Reads a list of text enums, skipping names this version doesn't know.
///
/// # Errors
/// When the value isn't a list of strings.
pub fn list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
{
    let names = Vec::<Cow<'de, str>>::deserialize(d)?;
    Ok(names.iter().filter_map(|n| n.parse().ok()).collect())
}

/// Reads a text enum, falling back to `T::default()` for an unknown name.
///
/// # Errors
/// When the value isn't a string.
pub fn or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr + Default,
{
    let name = Cow::<'de, str>::deserialize(d)?;
    Ok(name.parse().unwrap_or_default())
}

/// Reads a list of text enums where positions matter (one value per file), so an unknown name becomes
/// `T::default()` instead of being dropped.
///
/// # Errors
/// When the value isn't a list of strings.
pub fn list_or_default<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr + Default,
{
    let names = Vec::<Cow<'de, str>>::deserialize(d)?;
    Ok(names.iter().map(|n| n.parse().unwrap_or_default()).collect())
}

/// Reads any value, falling back to `T::default()` when it doesn't fit (an enum variant this version doesn't know).
///
/// # Errors
/// Only when the input itself is broken.
pub fn value_or_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Or<T> {
        Known(T),
        Unknown(serde::de::IgnoredAny),
    }
    Ok(match Or::<T>::deserialize(d)? {
        Or::Known(value) => value,
        Or::Unknown(_) => T::default(),
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use crate::settings::{ListColumn, ThemeMode};

    #[derive(Deserialize)]
    struct Probe {
        #[serde(deserialize_with = "super::list")]
        columns: Vec<ListColumn>,
        #[serde(deserialize_with = "super::or_default")]
        theme: ThemeMode,
    }

    #[test]
    fn unknown_names_are_skipped_or_defaulted() {
        let p: Probe = serde_json::from_str(r#"{"columns":["SIZE","GLOW"],"theme":"NEON"}"#).expect("it reads");
        assert_eq!(p.columns, vec![ListColumn::Size]);
        assert_eq!(p.theme, ThemeMode::System);
    }

    #[test]
    fn known_names_still_read() {
        let p: Probe = serde_json::from_str(r#"{"columns":["SPEED","SITE"],"theme":"DARK"}"#).expect("it reads");
        assert_eq!(p.columns, vec![ListColumn::Speed, ListColumn::Site]);
        assert_eq!(p.theme, ThemeMode::Dark);
    }
}
