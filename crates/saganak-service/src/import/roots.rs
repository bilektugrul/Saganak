use std::env;
use std::path::PathBuf;

use saganak_import::Roots;

fn folder(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Where other apps keep their data here; nowhere on Android, where they can't be read.
pub fn roots() -> Roots {
    if cfg!(target_os = "android") {
        return Roots::default();
    }
    if cfg!(windows) {
        let programs = ["ProgramFiles", "ProgramFiles(x86)"];
        return Roots {
            config: folder("APPDATA").unwrap_or_default(),
            data: folder("LOCALAPPDATA").unwrap_or_default(),
            home: folder("USERPROFILE").unwrap_or_default(),
            programs: programs
                .iter()
                .filter_map(|name| Some(folder(name)?.join("qBittorrent")))
                .collect(),
        };
    }
    let Some(home) = folder("HOME") else {
        return Roots::default();
    };
    let data = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        folder("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"))
    };
    Roots {
        config: folder("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config")),
        data,
        home,
        programs: Vec::new(),
    }
}
