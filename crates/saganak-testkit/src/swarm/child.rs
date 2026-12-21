//! Runs one test of the current test binary in a child process, for tests that kill the engine mid-way.

use std::process::{Child, Command, Stdio};

const VAR: &str = "SAGANAK_CHILD";

/// Starts this test binary again running only `test_name`, with `SAGANAK_CHILD` set to it.
pub fn run_child(test_name: &str, env: &[(&str, &str)]) -> Child {
    let exe = std::env::current_exe().expect("the test binary");
    Command::new(exe)
        .args([test_name, "--exact", "--nocapture", "--include-ignored"])
        .env(VAR, test_name)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .spawn()
        .expect("start the child test")
}

/// Whether this process is the child started for `test_name`.
pub fn is_child(test_name: &str) -> bool {
    std::env::var(VAR).is_ok_and(|v| v == test_name)
}
