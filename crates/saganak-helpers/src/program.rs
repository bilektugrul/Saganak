//! How a helper is started: as a program of its own, or by an interpreter where the system runs only the app's
//! own programs (Android).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tokio::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runner {
    pub exe: PathBuf,
    /// What comes before the helper's file.
    pub args: Vec<OsString>,
    /// Added to the app's own environment.
    pub env: Vec<(OsString, OsString)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    file: PathBuf,
    runner: Option<Runner>,
}

impl Program {
    pub fn run_by(runner: Runner, file: impl Into<PathBuf>) -> Self {
        Self {
            file: file.into(),
            runner: Some(runner),
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    pub const fn is_run_by(&self) -> bool {
        self.runner.is_some()
    }

    pub(crate) fn name(&self) -> String {
        self.file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    pub(crate) fn command(&self) -> Command {
        let Some(runner) = &self.runner else {
            return Command::new(&self.file);
        };
        let mut command = Command::new(&runner.exe);
        command
            .args(&runner.args)
            .arg(&self.file)
            .envs(runner.env.iter().map(|(k, v)| (k, v)));
        command
    }
}

impl From<PathBuf> for Program {
    fn from(file: PathBuf) -> Self {
        Self { file, runner: None }
    }
}

impl From<&PathBuf> for Program {
    fn from(file: &PathBuf) -> Self {
        file.clone().into()
    }
}

impl From<&Path> for Program {
    fn from(file: &Path) -> Self {
        file.to_owned().into()
    }
}

impl From<String> for Program {
    fn from(file: String) -> Self {
        PathBuf::from(file).into()
    }
}

impl From<&Program> for Program {
    fn from(program: &Program) -> Self {
        program.clone()
    }
}
