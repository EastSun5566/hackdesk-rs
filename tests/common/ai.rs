//! Stands in for the AI tools.

use super::workbench::{read, update};
use super::{HeadlessAppContext, WindowHandle, Workbench, redraw};
use hackdesk_rs::ai::{Assistant, Error, Phase, Question, Status};
use hackdesk_rs::settings::{Ai, AiProvider};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Settings with Claude on, and `more` after it in `ai`.
pub fn settings(more: &str) -> String {
    let on = r#"{"enabled":true,"model":null,"commandPath":null}"#;
    format!(r#""ai":{{"providers":{{"claude":{on},"codex":{on}}},"defaultProvider":"claude"{more}}}"#)
}

pub const TO_DOS: &str = r#","customCommands":[{"id":"0b6a8f4e-2d64-4f0e-9a6c-3f1f2a1c9d10","name":"List the to-dos","prompt":"List the to-dos as a checklist","delivery":"insert-below"}]"#;

#[derive(Default)]
pub struct State {
    /// What is answered next. `None`: it says "Hel" and then waits until it is cancelled.
    pub answer: Option<Result<String, String>>,
    /// The provider and the prompt of each request.
    pub asked: Vec<(AiProvider, String)>,
    pub cancelled: usize,
}

#[derive(Clone, Default)]
pub struct FakeAi(Arc<Mutex<State>>);

impl FakeAi {
    /// One that answers "Hello" in `window`.
    pub fn in_window(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) -> Self {
        let ai = Self::default();
        ai.answers("Hello");
        let assistant = Arc::new(ai.clone());
        update(cx, window, |w, _, cx| w.set_assistant(assistant, cx));
        ai
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    pub fn answers(&self, text: &str) {
        self.state().answer = Some(Ok(text.into()));
    }
}

impl Assistant for FakeAi {
    fn check(&self, _: &Ai, _: AiProvider) -> Status {
        Status { phase: Phase::Ready, ..Status::default() }
    }

    fn ask(
        &self,
        _: &Ai,
        question: &Question,
        cancel: &hackdesk_ai::Cancel,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, Error> {
        let answer = {
            let mut state = self.state();
            state.asked.push((question.provider, question.prompt.clone()));
            state.answer.clone()
        };
        on_text("Hel");
        if let Some(answer) = answer {
            return answer.map_err(Error::Failed);
        }
        while !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.state().cancelled += 1;
        Err(Error::Cancelled)
    }

    fn prepare(&self, _: &Ai, _: AiProvider) {}

    fn stop_unused(&self, _: &Ai) {}
}

/// Waits for what the fake says from its thread.
pub fn until(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<Workbench>,
    what: &str,
    done: impl Fn(&Workbench, &gpui::App) -> bool,
) {
    for _ in 0..500 {
        redraw(cx, window);
        if read(cx, window, &done) {
            return;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    panic!("waited in vain until {what}");
}

/// Waits for the whole answer.
pub fn until_answered(cx: &mut HeadlessAppContext, window: WindowHandle<Workbench>) {
    until(cx, window, "there is an answer", |w, app| {
        w.active_editor().is_some_and(|editor| editor.read(app).ai_result().is_some())
    });
}
