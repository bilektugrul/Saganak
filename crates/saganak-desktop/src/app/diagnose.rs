//! The connection check window: why a server can't be reached, step by step.

use std::cell::RefCell;

use saganak_domain::request::RequestOptions;
use saganak_i18n::texts;
use saganak_net::diagnose::{Advice, Diagnosis, StepKind};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{Presenter, later};
use crate::{DiagnoseState, DiagnoseStep};

thread_local! {
    static TARGET: RefCell<Option<(String, RequestOptions)>> = const { RefCell::new(None) };
}

impl Presenter {
    pub(super) fn open_diagnose(&self, url: String, options: RequestOptions) {
        TARGET.with_borrow_mut(|t| *t = Some((url, options)));
        if let Some(w) = self.window() {
            w.global::<DiagnoseState>().set_open(true);
        }
        self.run_diagnose();
    }

    pub(super) fn run_diagnose(&self) {
        let Some(w) = self.window() else { return };
        let Some((url, options)) = TARGET.with_borrow(Clone::clone) else {
            return;
        };
        let st = w.global::<DiagnoseState>();
        st.set_url(url.as_str().into());
        st.set_running(true);
        st.set_steps(ModelRc::default());
        st.set_advice_title(SharedString::new());
        let service = self.service.clone();
        self.rt.spawn(async move {
            let d = service.diagnose(&url, &options).await;
            later(move |p| p.show_diagnosis(&d));
        });
    }

    fn show_diagnosis(&self, d: &Diagnosis) {
        let Some(w) = self.window() else { return };
        let st = w.global::<DiagnoseState>();
        let t = &texts();
        let steps: Vec<DiagnoseStep> = d
            .steps
            .iter()
            .map(|s| {
                let key = match (s.kind, s.ok) {
                    (StepKind::Name, true) => "diag_name_ok",
                    (StepKind::Name, false) => "diag_name_failed",
                    (StepKind::Connect, true) => "diag_connect_ok",
                    (StepKind::Connect, false) => "diag_connect_failed",
                    (StepKind::Request, true) => "diag_request_ok",
                    (StepKind::Request, false) => "diag_request_failed",
                };
                DiagnoseStep {
                    title: t.get(key, &[]).into(),
                    detail: s.detail.as_str().into(),
                    ok: s.ok,
                    time: format!("{} ms", s.millis).into(),
                }
            })
            .collect();
        let advice = match d.advice {
            Advice::Fine => "fine",
            Advice::CheckAddress => "address",
            Advice::UseDoh => "doh",
            Advice::Unreachable => "unreachable",
            Advice::CheckProxy => "proxy",
            Advice::Secure => "secure",
            Advice::Forbidden => "forbidden",
            Advice::Gone => "gone",
            Advice::TooMany => "too_many",
            Advice::ServerError => "server",
            Advice::BotCheck => "bot",
            Advice::Slow => "slow",
        };
        st.set_steps(ModelRc::new(VecModel::from(steps)));
        st.set_fine(d.advice == Advice::Fine);
        st.set_advice_title(t.get(&format!("diag_{advice}_title"), &[]).into());
        st.set_advice(t.get(&format!("diag_{advice}"), &[]).into());
        st.set_running(false);
    }
}
