//! The Windows firewall rule that lets torrent peers and paired devices connect, added once through a UAC question.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

/// One rule for each place the program runs from.
pub fn rule_name(exe: &Path) -> String {
    use std::fmt::Write;
    let digest = Sha256::digest(exe.to_string_lossy().to_lowercase().as_bytes());
    let mut name = String::from("Sağanak (BitTorrent) ");
    for byte in &digest[..4] {
        let _ = write!(name, "{byte:02x}");
    }
    name
}

/// `text` as a PowerShell string that nothing inside can end.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''").replace('’', "’’").replace('‘', "‘‘"))
}

/// Replaces every inbound rule of the program, blocking ones too, with one that allows it.
pub fn script(exe: &Path) -> String {
    use std::fmt::Write;
    let program = quoted(&format!("program={}", exe.display()));
    let name = quoted(&format!("name={}", rule_name(exe)));
    let mut out = format!("netsh advfirewall firewall delete rule name=all dir=in {program} | Out-Null\n");
    for protocol in ["TCP", "UDP"] {
        let _ = write!(
            out,
            "netsh advfirewall firewall add rule {name} dir=in action=allow {program} protocol={protocol} \
             profile=private,public enable=yes | Out-Null\nif ($LASTEXITCODE -ne 0) {{ exit 1 }}\n"
        );
    }
    out.push_str("exit 0\n");
    out
}

fn removal(exe: &Path) -> String {
    let name = quoted(&format!("name={}", rule_name(exe)));
    format!("netsh advfirewall firewall delete rule {name} dir=in | Out-Null\n")
}

pub fn remove_script(exe: &Path) -> String {
    format!("{}exit $LASTEXITCODE\n", removal(exe))
}

/// Has the rule of the program at `old` allow the one at `new` instead.
pub fn move_script(old: &Path, new: &Path) -> String {
    format!("{}{}", removal(old), script(new))
}

/// `script` for PowerShell's `-EncodedCommand`, which no quoting or code page can change.
pub fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(bytes)
}

fn powershell(script: &str) -> Command {
    let mut command = Command::new("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded(script)])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// Runs `script` as administrator and waits for it; `false` when Windows' question was turned down or it failed.
pub fn run_elevated(script: &str) -> io::Result<bool> {
    let outer = format!(
        "try {{ $p = Start-Process powershell -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop \
         -ArgumentList '-NoProfile','-NonInteractive','-EncodedCommand','{}'; exit $p.ExitCode }} catch {{ exit 1 }}",
        encoded(script)
    );
    Ok(powershell(&outer).status()?.success())
}

pub fn rule_present(exe: &Path) -> bool {
    Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule"])
        .arg(format!("name={}", rule_name(exe)))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_drops_blocking_rules_before_allowing() {
        let exe = Path::new(r"C:\Users\Ali's PC\Sağanak\Saganak.exe");
        let s = script(exe);
        let program = r"'program=C:\Users\Ali''s PC\Sağanak\Saganak.exe'";
        assert_eq!(s.matches(program).count(), 3);
        assert!(s.find("delete rule name=all").unwrap() < s.find("add rule").unwrap());
        assert!(s.contains("protocol=TCP") && s.contains("protocol=UDP"));
        assert!(s.contains(&rule_name(exe)));
        assert!(remove_script(exe).contains(&rule_name(exe)));
        assert_ne!(rule_name(exe), rule_name(Path::new(r"D:\Saganak.exe")));
    }

    #[test]
    fn encoding_keeps_every_letter() {
        let text = "Sağanak 'ş' $x";
        let bytes = STANDARD.decode(encoded(text)).unwrap();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), text);
    }

    #[test]
    fn a_rule_nobody_added_is_missing() {
        assert!(!rule_present(Path::new(r"C:\no such place\nothing.exe")));
    }
}
