//! This device's key and the devices it is paired with, in a file of their own that no backup includes.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::net::SocketAddrV4;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", from = "String")]
pub enum DeviceKind {
    /// One that doesn't say which system it has.
    #[default]
    Computer,
    Phone,
    Windows,
    Linux,
    Mac,
}

impl DeviceKind {
    /// The kind of computer this was built for.
    pub fn computer() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Computer
        }
    }
}

impl From<String> for DeviceKind {
    fn from(name: String) -> Self {
        match name.as_str() {
            "phone" => Self::Phone,
            "windows" => Self::Windows,
            "linux" => Self::Linux,
            "mac" => Self::Mac,
            _ => Self::Computer,
        }
    }
}

/// A paired device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// What its key is known by.
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    /// Where it was last reached.
    pub address: Option<SocketAddrV4>,
    /// Epoch milliseconds.
    pub seen_at: i64,
    /// The person named it here, so its own name no longer replaces it.
    #[serde(default)]
    pub renamed: bool,
    /// Whether it can receive files; `None` until it said so.
    #[serde(default)]
    pub files: Option<bool>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    key: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    devices: Vec<Device>,
}

#[derive(Clone)]
pub struct Book {
    file: PathBuf,
    key: Vec<u8>,
    /// What the person calls this device.
    pub name: Option<String>,
    pub devices: Vec<Device>,
}

impl fmt::Debug for Book {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Book")
            .field("name", &self.name)
            .field("devices", &self.devices)
            .finish_non_exhaustive()
    }
}

impl Book {
    /// `None` when there is none yet. A file that can't be understood is put aside and reported.
    pub fn open(file: &Path) -> io::Result<Option<Self>> {
        let text = match fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let read = serde_json::from_str::<Saved>(&text)
            .ok()
            .and_then(|s| Some((STANDARD.decode(&s.key).ok()?, s)));
        let Some((key, saved)) = read else {
            fs::rename(file, file.with_extension("json.bad"))?;
            return Err(io::Error::new(io::ErrorKind::InvalidData, "devices.json is damaged"));
        };
        Ok(Some(Self {
            file: file.to_owned(),
            key,
            name: saved.name,
            devices: saved.devices,
        }))
    }

    pub fn create(file: &Path, key: Vec<u8>) -> io::Result<Self> {
        let book = Self {
            file: file.to_owned(),
            key,
            name: None,
            devices: Vec::new(),
        };
        book.save()?;
        Ok(book)
    }

    /// The private key as PKCS#8.
    pub(super) fn key(&self) -> &[u8] {
        &self.key
    }

    pub fn device(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Changes and saves it; when it can't be saved it stays as it was.
    pub fn change(&mut self, f: impl FnOnce(&mut Self)) -> io::Result<()> {
        let mut new = self.clone();
        f(&mut new);
        new.save()?;
        *self = new;
        Ok(())
    }

    /// Adds a device, or renews what is known of it.
    pub fn put(&mut self, device: Device) {
        match self.devices.iter_mut().find(|d| d.id == device.id) {
            Some(old) if old.renamed => {
                let name = std::mem::take(&mut old.name);
                *old = Device {
                    name,
                    renamed: true,
                    ..device
                };
            }
            Some(old) => *old = device,
            None => self.devices.push(device),
        }
    }

    fn save(&self) -> io::Result<()> {
        let saved = Saved {
            key: STANDARD.encode(&self.key),
            name: self.name.clone(),
            devices: self.devices.clone(),
        };
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let new = self.file.with_extension("json.new");
        match fs::remove_file(&new) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut out = options.open(&new)?;
        out.write_all(&serde_json::to_vec_pretty(&saved)?)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&new, &self.file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> Device {
        Device {
            id: id.into(),
            name: name.into(),
            kind: DeviceKind::Phone,
            address: Some("192.168.1.5:48733".parse().unwrap()),
            seen_at: 7,
            renamed: false,
            files: None,
        }
    }

    #[test]
    fn devices_are_kept_and_the_key_is_never_shown() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = dir.path().join("devices.json");
        assert!(Book::open(&file).unwrap().is_none());
        let mut book = Book::create(&file, b"a private key".to_vec()).unwrap();
        book.change(|b| {
            b.name = Some("Desk".into());
            b.put(device("aa", "Pixel"));
        })
        .unwrap();
        let read = Book::open(&file).unwrap().unwrap();
        assert_eq!((read.key(), read.name.as_deref()), (book.key(), Some("Desk")));
        assert_eq!(read.devices, [device("aa", "Pixel")]);
        let shown = format!("{read:?}");
        assert!(shown.contains("Pixel") && !shown.contains("key") && !shown.contains(&format!("{:?}", read.key())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn a_name_given_here_outlasts_a_new_pairing() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let mut book = Book::create(&dir.path().join("devices.json"), vec![1]).unwrap();
        book.put(Device {
            renamed: true,
            ..device("aa", "My phone")
        });
        book.put(device("aa", "Pixel 9"));
        assert_eq!(book.devices.len(), 1);
        assert_eq!(book.devices[0].name, "My phone");
    }

    #[test]
    fn a_damaged_file_is_put_aside() {
        let dir = saganak_tempdir::tempdir().unwrap();
        let file = dir.path().join("devices.json");
        fs::write(&file, "{").unwrap();
        assert_eq!(Book::open(&file).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!file.exists() && file.with_extension("json.bad").exists());
        assert!(Book::open(&file).unwrap().is_none());
    }

    #[test]
    fn a_device_from_an_older_file_has_not_said_whether_it_takes_files() {
        let mut saved = serde_json::to_value(device("aa", "Pixel")).unwrap();
        assert!(saved.as_object_mut().unwrap().remove("files").is_some());
        assert_eq!(serde_json::from_value::<Device>(saved).unwrap(), device("aa", "Pixel"));
        let mut asked = device("aa", "Pixel");
        asked.files = Some(true);
        let saved = serde_json::to_string(&asked).unwrap();
        assert_eq!(serde_json::from_str::<Device>(&saved).unwrap(), asked);
    }
}
