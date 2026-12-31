#![allow(unsafe_code)]

use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::ApplicationInstallationAndServicing::{
    INSTALLLEVEL_DEFAULT, INSTALLLOGMODE_ACTIONDATA, INSTALLLOGMODE_ACTIONSTART, INSTALLLOGMODE_ERROR,
    INSTALLLOGMODE_INFO, INSTALLLOGMODE_PROGRESS, INSTALLLOGMODE_PROPERTYDUMP, INSTALLLOGMODE_VERBOSE,
    INSTALLLOGMODE_WARNING, INSTALLPROPERTY_INSTALLEDPRODUCTNAME, INSTALLPROPERTY_VERSIONSTRING, INSTALLSTATE_ABSENT,
    INSTALLUILEVEL_NONE, MsiConfigureProductExW, MsiEnableLogW, MsiEnumRelatedProductsW, MsiGetProductInfoW,
    MsiInstallProductW, MsiSetExternalUIW, MsiSetInternalUI,
};

use crate::{Job, Step, Steps};

const UPGRADE_CODE: &str = "{118c6827-548b-415d-b37f-7cf07d4f5857}";

/// The user stopped it, and everything was put back.
const CANCELLED: u32 = 1602;
const UNKNOWN_PRODUCT: u32 = 1605;
/// Done, but Windows wants to restart.
const RESTART: [u32; 2] = [1641, 3010];

const ERROR: u32 = 1;
const ACTION: u32 = 8;
const DETAIL: u32 = 9;
const PROGRESS: u32 = 10;

const HANDLED: i32 = 1;
const STOP: i32 = 2;
const NOT_HANDLED: i32 = 0;

#[derive(Debug)]
pub struct Outcome {
    pub code: u32,
    /// What Windows Installer said about the failure.
    pub text: String,
}

impl Outcome {
    pub fn done(&self) -> bool {
        self.code == 0 || RESTART.contains(&self.code)
    }

    pub fn cancelled(&self) -> bool {
        self.code == CANCELLED
    }
}

/// Leaves each step on screen long enough to be read.
#[derive(Debug, Default)]
pub struct Pace(Option<(Step, Instant)>);

impl Pace {
    const SHOWN: Duration = Duration::from_millis(250);

    pub fn wait_before(&mut self, step: Step) {
        if let Some((last, since)) = self.0 {
            if last == step {
                return;
            }
            std::thread::sleep(Self::SHOWN.saturating_sub(since.elapsed()));
        }
        self.0 = Some((step, Instant::now()));
    }
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub product: String,
    /// `0.9.0`, or the commit of a development build.
    pub version: String,
}

/// The Sağanak installed by any of its packages.
pub fn installed() -> Option<Installed> {
    let mut product = [0_u16; 39];
    // SAFETY: a product code and its NUL are 39 units, and the upgrade code ends with a NUL.
    let status = unsafe { MsiEnumRelatedProductsW(wide(UPGRADE_CODE).as_ptr(), 0, 0, product.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    let product = String::from_utf16_lossy(&product[..38]);
    let name = info(&product, INSTALLPROPERTY_INSTALLEDPRODUCTNAME).unwrap_or_default();
    let version = commit_in(&name)
        .map(str::to_owned)
        .or_else(|| info(&product, INSTALLPROPERTY_VERSIONSTRING))
        .unwrap_or_default();
    Some(Installed { product, version })
}

fn commit_in(name: &str) -> Option<&str> {
    Some(name.split_once("(development build ")?.1.trim_end_matches(')'))
}

/// `property` is one of the constants of Windows Installer.
fn info(product: &str, property: *const u16) -> Option<String> {
    let mut text = [0_u16; 256];
    let mut len = 256;
    // SAFETY: the buffer is live, `len` is its length, and both strings end with a NUL.
    let status = unsafe { MsiGetProductInfoW(wide(product).as_ptr(), property, text.as_mut_ptr(), &raw mut len) };
    (status == 0).then(|| String::from_utf16_lossy(&text[..len as usize]))
}

struct Run<'a> {
    steps: Steps,
    report: &'a mut dyn FnMut(Step, u8),
    stop: &'a AtomicBool,
    text: String,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// # Safety
/// `context` is the `Run` that `with_reports` holds, and `text` a string that ends with a NUL, or null.
unsafe extern "system" fn hear(context: *mut c_void, kind: u32, text: *const u16) -> i32 {
    let run = unsafe { &mut *context.cast::<Run<'_>>() };
    let kind = kind >> 24;
    let stop = kind != ERROR && run.stop.load(Ordering::Relaxed);
    if text.is_null() {
        return if stop && !run.steps.settled() {
            STOP
        } else {
            NOT_HANDLED
        };
    }
    let len = (0..).take_while(|i| unsafe { *text.add(*i) } != 0).count();
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    let shown = match kind {
        ACTION => run.steps.action(&text),
        DETAIL => run.steps.detail(&text),
        PROGRESS => None,
        ERROR => {
            run.text = text;
            return NOT_HANDLED;
        }
        _ => return NOT_HANDLED,
    };
    if stop && !run.steps.settled() {
        return STOP;
    }
    if let Some((step, percent)) = shown {
        (run.report)(step, percent);
    }
    HANDLED
}

fn with_reports(
    job: Job,
    log: &Path,
    stop: &AtomicBool,
    report: &mut dyn FnMut(Step, u8),
    call: impl FnOnce() -> u32,
) -> Outcome {
    let mut run = Run {
        steps: Steps::new(job),
        report,
        stop,
        text: String::new(),
    };
    let heard = INSTALLLOGMODE_ERROR | INSTALLLOGMODE_ACTIONSTART | INSTALLLOGMODE_ACTIONDATA | INSTALLLOGMODE_PROGRESS;
    let logged = INSTALLLOGMODE_ERROR
        | INSTALLLOGMODE_WARNING
        | INSTALLLOGMODE_INFO
        | INSTALLLOGMODE_ACTIONSTART
        | INSTALLLOGMODE_PROPERTYDUMP
        | INSTALLLOGMODE_VERBOSE;
    // SAFETY: `run` outlives the call, after which nothing is told to it any more; the path ends with a NUL.
    let code = unsafe {
        MsiSetInternalUI(INSTALLUILEVEL_NONE, null_mut());
        MsiEnableLogW(logged.cast_unsigned(), wide(&log.to_string_lossy()).as_ptr(), 0);
        MsiSetExternalUIW(Some(hear), heard.cast_unsigned(), (&raw mut run).cast_const().cast());
        let code = call();
        MsiSetExternalUIW(None, 0, null());
        code
    };
    let mut text = run.text;
    if text.is_empty() {
        text = std::io::Error::from_raw_os_error(code.cast_signed()).to_string();
    }
    Outcome { code, text }
}

/// Installs `package` with `options`, properties like `NAME="value"`. Raising `stop` puts everything back.
pub fn install(
    package: &Path,
    options: &str,
    update: bool,
    log: &Path,
    stop: &AtomicBool,
    mut report: impl FnMut(Step, u8),
) -> Outcome {
    let job = if update { Job::Update } else { Job::Install };
    let package = wide(&package.to_string_lossy());
    let options = wide(&format!("REBOOT=ReallySuppress {options}"));
    with_reports(job, log, stop, &mut report, || {
        // SAFETY: both strings end with a NUL.
        unsafe { MsiInstallProductW(package.as_ptr(), options.as_ptr()) }
    })
}

/// Removes the product with the code `product`; one that isn't there any more counts as removed.
pub fn remove(product: &str, log: &Path, stop: &AtomicBool, mut report: impl FnMut(Step, u8)) -> Outcome {
    let product = wide(product);
    let options = wide("REBOOT=ReallySuppress");
    let mut outcome = with_reports(Job::Remove, log, stop, &mut report, || {
        // SAFETY: both strings end with a NUL.
        unsafe {
            MsiConfigureProductExW(
                product.as_ptr(),
                INSTALLLEVEL_DEFAULT,
                INSTALLSTATE_ABSENT,
                options.as_ptr(),
            )
        }
    });
    if outcome.code == UNKNOWN_PRODUCT {
        outcome.code = 0;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_development_build_is_named_after_its_commit() {
        assert_eq!(commit_in("Sağanak (development build 2621a701)"), Some("2621a701"));
        assert_eq!(commit_in("Sağanak"), None);
    }
}
