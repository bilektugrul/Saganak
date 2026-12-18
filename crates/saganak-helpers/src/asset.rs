//! Which release file of a helper fits this computer.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Helper {
    YtDlp,
    Node,
}

impl Helper {
    pub const ALL: [Self; 2] = [Self::YtDlp, Self::Node];

    /// The folder and settings name.
    pub const fn id(self) -> &'static str {
        match self {
            Self::YtDlp => "yt-dlp",
            Self::Node => "node",
        }
    }

    /// The program's file name once installed.
    pub fn program(self) -> String {
        let base = match self {
            Self::YtDlp => "yt-dlp",
            Self::Node => "node",
        };
        if cfg!(windows) {
            format!("{base}.exe")
        } else {
            base.to_owned()
        }
    }
}

/// The yt-dlp release file for an operating system and processor (`std::env::consts` names); `musl` for a Linux
/// built against musl.
pub fn ytdlp_asset(os: &str, arch: &str, musl: bool) -> Option<&'static str> {
    Some(match (os, arch) {
        ("windows", "x86_64") => "yt-dlp.exe",
        ("windows", "x86") => "yt-dlp_x86.exe",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        ("macos", _) => "yt-dlp_macos",
        ("linux", "x86_64") if musl => "yt-dlp_musllinux",
        ("linux", "aarch64") if musl => "yt-dlp_musllinux_aarch64",
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        _ => return None,
    })
}

/// This computer's yt-dlp release file.
pub fn own_ytdlp_asset() -> Option<&'static str> {
    ytdlp_asset(std::env::consts::OS, std::env::consts::ARCH, cfg!(target_env = "musl"))
}

/// Node.js's archive name for a version (`v24.12.0`), and the program's path inside it.
pub fn node_asset(version: &str, os: &str, arch: &str) -> Option<(String, String)> {
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" if os == "windows" => "x86",
        _ => return None,
    };
    match os {
        "windows" => {
            let dir = format!("node-{version}-win-{arch}");
            Some((format!("{dir}.zip"), format!("{dir}/node.exe")))
        }
        "macos" => {
            let dir = format!("node-{version}-darwin-{arch}");
            Some((format!("{dir}.tar.gz"), format!("{dir}/bin/node")))
        }
        "linux" => {
            let dir = format!("node-{version}-linux-{arch}");
            Some((format!("{dir}.tar.gz"), format!("{dir}/bin/node")))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_release_file_for_each_platform() {
        assert_eq!(ytdlp_asset("windows", "x86_64", false), Some("yt-dlp.exe"));
        assert_eq!(ytdlp_asset("windows", "aarch64", false), Some("yt-dlp_arm64.exe"));
        assert_eq!(ytdlp_asset("macos", "aarch64", false), Some("yt-dlp_macos"));
        assert_eq!(ytdlp_asset("linux", "x86_64", true), Some("yt-dlp_musllinux"));
        assert_eq!(ytdlp_asset("linux", "riscv64", false), None);
        assert_eq!(
            node_asset("v24.12.0", "windows", "x86_64"),
            Some((
                "node-v24.12.0-win-x64.zip".into(),
                "node-v24.12.0-win-x64/node.exe".into()
            ))
        );
        assert_eq!(node_asset("v24.12.0", "linux", "x86"), None);
    }
}
