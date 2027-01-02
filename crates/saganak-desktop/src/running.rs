//! Whether another program is open.

/// Linux keeps only this many bytes of a program's name.
const KEPT: Option<usize> = if cfg!(target_os = "linux") { Some(15) } else { None };

pub fn any(programs: &[&str]) -> bool {
    !programs.is_empty() && crate::os::running::names().iter().any(|p| named(p, programs, KEPT))
}

fn named(process: &str, programs: &[&str], cut: Option<usize>) -> bool {
    let process = process.trim().to_lowercase();
    let process = process.strip_suffix(".exe").unwrap_or(&process);
    programs.iter().any(|program| {
        let kept = cut.and_then(|n| program.get(..n)).unwrap_or(program);
        process == *program || process == kept
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_known_by_its_name() {
        let programs = ["qbittorrent", "misterdownloadmanager"];
        assert!(named("qBittorrent.exe", &programs, None));
        assert!(named("qbittorrent\n", &programs, Some(15)));
        assert!(!named("qbittorrent-helper", &programs, None));
        assert!(!any(&[]));
    }

    #[test]
    fn a_cut_linux_name_is_known() {
        let programs = ["misterdownloadmanager"];
        assert!(named("misterdownloadm", &programs, Some(15)));
        assert!(!named("misterdownloadm", &programs, None));
        assert!(!named("misterdown", &programs, Some(15)));
    }
}
