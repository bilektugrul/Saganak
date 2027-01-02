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
