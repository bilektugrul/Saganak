//! Checking a downloaded helper: its SHA-256 against a checksum list, and the list's `OpenPGP` signature.

use std::io::Read;
use std::path::Path;

use pgp::composed::{CleartextSignedMessage, Deserializable, DetachedSignature, SignedPublicKey};
use sha2::{Digest, Sha256};

#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    #[error("the checksum list doesn't name {0}")]
    NotListed(String),
    #[error("the file's checksum doesn't match the list")]
    Mismatch,
    #[error("the checksum list's signature is not valid")]
    BadSignature,
    #[error("the signing key could not be read: {0}")]
    Key(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// The SHA-256 the list (`sha256sum` format: `<hex>  <name>` or `<hex> *<name>`) gives for `name`.
pub fn listed_sha256(list: &str, name: &str) -> Option<String> {
    list.lines().find_map(|line| {
        let (hash, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hash.to_ascii_lowercase())
    })
}

/// The file's SHA-256 as lowercase hex.
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().fold(String::with_capacity(64), |mut hex, b| {
        let _ = std::fmt::Write::write_fmt(&mut hex, format_args!("{b:02x}"));
        hex
    }))
}

/// Whether `file` is the one `list` names as `name`.
pub fn check_listed(file: &Path, list: &str, name: &str) -> Result<(), VerifyError> {
    let want = listed_sha256(list, name).ok_or_else(|| VerifyError::NotListed(name.to_owned()))?;
    if sha256_file(file)? == want {
        Ok(())
    } else {
        Err(VerifyError::Mismatch)
    }
}

/// Whether `signature` (binary or armored, detached) is a valid signature of `data` by the armored `key` or one
/// of its subkeys.
pub fn check_signature(data: &[u8], signature: &[u8], key: &str) -> Result<(), VerifyError> {
    let (key, _) = SignedPublicKey::from_string(key).map_err(|e| VerifyError::Key(e.to_string()))?;
    let sig = if signature.starts_with(b"-----BEGIN") {
        let text = std::str::from_utf8(signature).map_err(|_| VerifyError::BadSignature)?;
        DetachedSignature::from_string(text).map(|(s, _)| s)
    } else {
        DetachedSignature::from_bytes(signature)
    }
    .map_err(|_| VerifyError::BadSignature)?;
    if sig.verify(&key.primary_key, data).is_ok()
        || key.public_subkeys.iter().any(|sub| sig.verify(&sub.key, data).is_ok())
    {
        Ok(())
    } else {
        Err(VerifyError::BadSignature)
    }
}

/// The text of a clear-signed message (`SHASUMS256.txt.asc`) when one of the armored `keys` signed it.
pub fn check_clearsigned(message: &str, keys: &[&str]) -> Result<String, VerifyError> {
    let (msg, _) = CleartextSignedMessage::from_string(message).map_err(|_| VerifyError::BadSignature)?;
    for key in keys {
        let (key, _) = SignedPublicKey::from_string(key).map_err(|e| VerifyError::Key(e.to_string()))?;
        if msg.verify(&key.primary_key).is_ok() || key.public_subkeys.iter().any(|sub| msg.verify(&sub.key).is_ok()) {
            return Ok(msg.signed_text());
        }
    }
    Err(VerifyError::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = include_str!("../keys/yt-dlp.asc");
    const SUMS: &[u8] = include_bytes!("../tests/data/SHA2-256SUMS");
    const SIG: &[u8] = include_bytes!("../tests/data/SHA2-256SUMS.sig");

    #[test]
    fn a_real_ytdlp_checksum_list_is_signed_by_its_key() {
        check_signature(SUMS, SIG, KEY).unwrap();
        let mut changed = SUMS.to_vec();
        changed[0] ^= 1;
        assert!(matches!(
            check_signature(&changed, SIG, KEY),
            Err(VerifyError::BadSignature)
        ));
    }

    #[test]
    fn a_real_node_checksum_list_is_signed_by_a_releaser() {
        let message = include_str!("../tests/data/SHASUMS256.txt.asc");
        let text = check_clearsigned(message, crate::NODE_KEYS).unwrap();
        assert_eq!(
            listed_sha256(&text, "node-v26.15.1-win-x64.zip").as_deref(),
            Some("d2547f11d5f9b9d227c73ae32ce7c47ea9acfdf1fe77421268909c5e0c37de1e")
        );
        let changed = message.replacen("d2547f11", "d2547f12", 1);
        assert!(matches!(
            check_clearsigned(&changed, crate::NODE_KEYS),
            Err(VerifyError::BadSignature)
        ));
        assert!(matches!(
            check_clearsigned(message, &[KEY]),
            Err(VerifyError::BadSignature)
        ));
    }

    #[test]
    fn finds_a_files_checksum_in_the_list() {
        let list = String::from_utf8_lossy(SUMS);
        assert_eq!(
            listed_sha256(&list, "yt-dlp.exe").as_deref(),
            Some("4ecf269cf8d492df9a1e5c8b52658a2b531bb18cb7739045229707fa3d8c76b6")
        );
        assert_eq!(listed_sha256(&list, "yt-dlp.ex"), None);
        assert_eq!(listed_sha256("abc *x\n", "x"), None);
    }

    #[test]
    fn checks_a_file_against_the_list() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = dir.path().join("tool");
        std::fs::write(&file, b"hello").unwrap();
        let list = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824 *tool\n";
        check_listed(&file, list, "tool").unwrap();
        std::fs::write(&file, b"hellO").unwrap();
        assert!(matches!(check_listed(&file, list, "tool"), Err(VerifyError::Mismatch)));
        assert!(matches!(
            check_listed(&file, list, "other"),
            Err(VerifyError::NotListed(_))
        ));
    }
}
