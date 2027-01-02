//! The programs running now.

/// The name of every running program; none when the system doesn't tell.
#[cfg(not(target_os = "macos"))]
pub fn names() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|e| std::fs::read(e.path().join("comm")).ok())
        .map(|name| String::from_utf8_lossy(&name).into_owned())
        .collect()
}

#[cfg(target_os = "macos")]
pub fn names() -> Vec<String> {
    std::process::Command::new("/bin/ps")
        .args(["-axco", "comm="])
        .output()
        .map_or_default(|out| {
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_owned)
                .collect()
        })
}
