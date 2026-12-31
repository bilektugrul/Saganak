//! Turns what Windows Installer reports into steps and a percentage that never goes back.

use crate::Step;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Install,
    Update,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    /// The script is being written.
    Planned,
    CarriedOut,
    /// The nested removal of the version before names the same actions again.
    RemovingOld,
    /// Everything is in place, and stopping would only leave the rest undone.
    Settled,
}

/// Follows the reports of one run. Every action is named twice: while the script is written, which takes no time, and
/// while it is carried out; only the second one is shown.
#[derive(Debug)]
pub struct Steps {
    job: Job,
    phase: Phase,
    in_files: bool,
    percent: u8,
}

fn names(report: &str, action: &str) -> bool {
    report.split(|c: char| !c.is_alphanumeric()).any(|word| word == action)
}

impl Steps {
    pub const fn new(job: Job) -> Self {
        Self {
            job,
            phase: Phase::Planned,
            in_files: false,
            percent: 0,
        }
    }

    /// The step an action begins, from a line like `Action 12:00:00: InstallFiles. Copying new files`.
    pub fn action(&mut self, report: &str) -> Option<(Step, u8)> {
        let is = |action| names(report, action);
        if self.phase >= Phase::RemovingOld {
            if is("FollowMove") {
                self.phase = Phase::Settled;
            }
            return self.settled().then(|| self.at(Step::Moving, 94));
        }
        if self.phase == Phase::Planned {
            if is("InstallExecute") || is("InstallFinalize") {
                self.phase = Phase::CarriedOut;
                return None;
            }
            return if self.job == Job::Remove {
                is("ForgetLinks").then(|| self.at(Step::Browsers, 20))
            } else {
                is("CostFinalize").then(|| self.at(Step::CheckingSpace, 8))
            };
        }
        self.in_files = is("InstallFiles") || is("RemoveFiles");
        if self.job == Job::Remove {
            return if is("RemoveRegistryValues") {
                Some(self.at(Step::Unregistering, 40))
            } else if is("RemoveShortcuts") {
                Some(self.at(Step::RemovingShortcuts, 55))
            } else if is("RemoveFiles") {
                Some(self.at(Step::RemovingApp, 70))
            } else {
                None
            };
        }
        if is("RemoveExistingProducts") {
            if self.job != Job::Update {
                return None;
            }
            self.phase = Phase::RemovingOld;
            return Some(self.at(Step::RemovingOld, 85));
        }
        if is("InstallFiles") {
            Some(self.at(Step::CopyingApp, 25))
        } else if is("CreateShortcuts") {
            Some(self.at(Step::Shortcuts, 70))
        } else if is("WriteRegistryValues") {
            Some(self.at(Step::Registering, 77))
        } else {
            None
        }
    }

    /// The step the details of the present action begin, like `File: saganak-nmhost.exe, Directory: …`.
    pub fn detail(&mut self, report: &str) -> Option<(Step, u8)> {
        if !self.in_files || self.phase >= Phase::RemovingOld || !report.contains("saganak-nmhost.exe") {
            return None;
        }
        Some(if self.job == Job::Remove {
            self.at(Step::RemovingHelper, 85)
        } else {
            self.at(Step::CopyingHelper, 60)
        })
    }

    /// Too late to stop.
    pub fn settled(&self) -> bool {
        self.phase == Phase::Settled
    }

    fn at(&mut self, step: Step, percent: u8) -> (Step, u8) {
        self.percent = self.percent.max(percent);
        (step, self.percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(job: Job, actions: &[&str]) -> Vec<(Step, u8)> {
        let mut steps = Steps::new(job);
        actions
            .iter()
            .filter_map(|line| match line.strip_prefix("File: ") {
                Some(file) => steps.detail(file),
                None => steps.action(&format!("Action 12:00:00: {line}. What it does")),
            })
            .collect()
    }

    const WRITTEN: [&str; 7] = [
        "AppSearch",
        "CostFinalize",
        "InstallFiles",
        "CreateShortcuts",
        "WriteRegistryValues",
        "InstallExecute",
        "File: Saganak.exe",
    ];

    #[test]
    fn a_new_install_names_what_is_carried_out() {
        let mut actions = WRITTEN.to_vec();
        actions.extend([
            "InstallFiles",
            "File: Saganak.exe",
            "File: saganak-nmhost.exe",
            "CreateShortcuts",
            "WriteRegistryValues",
            "File: C:\\Saganak\\saganak-nmhost.exe",
            "RemoveExistingProducts",
            "InstallFinalize",
        ]);
        assert_eq!(
            run(Job::Install, &actions),
            [
                (Step::CheckingSpace, 8),
                (Step::CopyingApp, 25),
                (Step::CopyingHelper, 60),
                (Step::Shortcuts, 70),
                (Step::Registering, 77),
            ]
        );
    }

    #[test]
    fn removing_the_old_version_is_one_step() {
        let actions = [
            "InstallExecute",
            "InstallFiles",
            "RemoveExistingProducts",
            "AppSearch",
            "InstallFinalize",
            "RemoveFiles",
            "File: saganak-nmhost.exe",
            "InstallFinalize",
            "FollowMove",
        ];
        assert_eq!(
            run(Job::Update, &actions),
            [(Step::CopyingApp, 25), (Step::RemovingOld, 85), (Step::Moving, 94)]
        );
    }

    #[test]
    fn an_update_is_settled_once_the_move_is_followed() {
        let mut steps = Steps::new(Job::Update);
        let mut settled = |action: &str| {
            steps.action(&format!("Action 12:00:00: {action}. "));
            steps.settled()
        };
        assert!(!settled("InstallExecute"));
        assert!(!settled("RemoveExistingProducts"));
        assert!(!settled("InstallFinalize"));
        assert!(settled("FollowMove"));
    }

    #[test]
    fn an_uninstall_has_its_own_steps() {
        let actions = [
            "CostFinalize",
            "ForgetLinks",
            "RemoveFiles",
            "InstallFinalize",
            "RemoveRegistryValues",
            "RemoveShortcuts",
            "RemoveFiles",
            "File: Saganak.exe",
            "File: saganak-nmhost.exe",
        ];
        assert_eq!(
            run(Job::Remove, &actions),
            [
                (Step::Browsers, 20),
                (Step::Unregistering, 40),
                (Step::RemovingShortcuts, 55),
                (Step::RemovingApp, 70),
                (Step::RemovingHelper, 85),
            ]
        );
    }

    #[test]
    fn the_percentage_never_goes_back() {
        let shown = run(
            Job::Install,
            &["InstallExecute", "WriteRegistryValues", "CreateShortcuts"],
        );
        assert_eq!(shown, [(Step::Registering, 77), (Step::Shortcuts, 77)]);
    }
}
