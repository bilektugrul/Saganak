//! The remote control server on the local network, started and stopped with its setting.

use std::cell::RefCell;

use saganak_ipc::{Message, Reply, lan};
use slint::ComponentHandle;

use super::{Presenter, later};
use crate::SettingsState;

struct Running {
    code: String,
    port: Option<u16>,
    task: Option<tokio::task::JoinHandle<()>>,
}

thread_local! {
    static SERVER: RefCell<Option<Running>> = const { RefCell::new(None) };
}

impl Presenter {
    /// Starts, restarts (for a new code) or stops the server to follow the settings.
    pub(super) fn apply_remote(&self) {
        let (on, code) = {
            let s = self.settings.borrow();
            (s.remote_control && !s.remote_code.is_empty(), s.remote_code.clone())
        };
        let same = SERVER.with_borrow(|r| r.as_ref().is_some_and(|r| r.code == code));
        if on && same {
            self.show_remote_address();
            return;
        }
        if let Some(task) = SERVER.with_borrow_mut(|r| r.take().and_then(|r| r.task)) {
            task.abort();
        }
        if !on {
            return;
        }
        SERVER.with_borrow_mut(|r| {
            *r = Some(Running {
                code: code.clone(),
                port: None,
                task: None,
            });
        });
        let service = self.service.clone();
        let rt = self.rt.clone();
        let receiver = lan::Receiver {
            code: code.clone(),
            name: hostname(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            on_message: Box::new(move |message| {
                if let Some(reply) = saganak_service::remote::answer(&service, &message, &rt) {
                    return reply;
                }
                let Message::Add(add) = message else {
                    return Reply::error("message");
                };
                let Some(request) = add.request() else {
                    return Reply::error("items");
                };
                let direct = add.direct;
                later(move |p| {
                    if direct {
                        p.adding.add_now(&request.into());
                    } else {
                        p.show_window();
                        p.adding.open(request.into(), p.decimal());
                    }
                });
                Reply::ok()
            }),
        };
        self.rt.spawn(async move {
            let Ok((port, task)) = lan::start(receiver, lan::DEFAULT_PORT).await else {
                return;
            };
            later(move |p| {
                let current = SERVER.with_borrow_mut(|r| match r.as_mut() {
                    Some(r) if r.code == code => {
                        r.port = Some(port);
                        r.task = Some(task);
                        None
                    }
                    _ => Some(task),
                });
                if let Some(stale) = current {
                    stale.abort();
                }
                p.show_remote_address();
            });
        });
    }

    pub(super) fn remote_new_code(&self) {
        self.service.update_settings(|s| s.remote_code = lan::new_code());
    }

    fn show_remote_address(&self) {
        let Some(w) = self.window() else { return };
        let port = SERVER.with_borrow(|r| r.as_ref().and_then(|r| r.port));
        let address = match (lan::local_address(), port) {
            (Some(ip), Some(port)) => format!("http://{ip}:{port}"),
            (None, Some(port)) => format!("http://localhost:{port}"),
            _ => String::new(),
        };
        w.global::<SettingsState>().set_remote_address(address.into());
    }
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Sağanak".to_owned())
}
