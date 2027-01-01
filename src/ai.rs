//! AI as the whole window shares it: which providers are on, which one is asked, and asking it.
//!
//! [`crate::editor`] shows the answers in the text, and [`crate::ai_menu`] what can be asked. The
//! tools themselves are in `hackdesk-ai`, whose calls wait for them, so each runs on its own thread.

pub use hackdesk_ai::prompts::Action;
pub use hackdesk_ai::{Assistant, Error, Model, Phase, Question, Status, UsageWindow};

use crate::settings::{self, AiCommand, AiDelivery, AiProvider};
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use futures::channel::oneshot;
use gpui::Context;
use hackdesk_ai::Cancel;
use std::sync::Arc;
use std::thread;

/// What to do with a passage of a note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub action: Action,
    /// What the user typed or saved, for [`Action::Custom`].
    pub instruction: String,
    pub delivery: AiDelivery,
    /// The name of the command it was saved as.
    pub command: Option<String>,
}

impl Request {
    pub fn new(action: Action) -> Self {
        Self { action, instruction: String::new(), delivery: action.delivery(), command: None }
    }

    /// Asks in the user's own words.
    pub fn typed(instruction: impl Into<String>) -> Self {
        Self { instruction: instruction.into(), ..Self::new(Action::Custom) }
    }

    pub fn saved(command: &AiCommand) -> Self {
        Self {
            delivery: command.delivery,
            command: Some(command.name.clone()),
            ..Self::typed(&command.prompt)
        }
    }

    /// What shows while it runs.
    pub fn progress(&self) -> String {
        self.command.as_ref().map_or(self.action.progress().into(), |name| format!("{name}…"))
    }

    /// Whether it was typed, so that it can be saved as a command.
    pub fn is_typed(&self) -> bool {
        self.action == Action::Custom && self.command.is_none()
    }
}

/// What a provider says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// The next words of its answer.
    Part(String),
    /// The whole answer, or why there is none. Nothing comes after it.
    Done(Result<String, Error>),
}

/// An answer that is coming. Dropping it stops the provider.
pub struct Answer {
    cancel: Cancel,
    pub parts: UnboundedReceiver<Said>,
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Ai {
    settings: settings::Ai,
    service: Arc<dyn Assistant>,
    /// The provider picked in the menu, until the settings change.
    chosen: Option<AiProvider>,
}

impl Ai {
    pub fn new(settings: settings::Ai, service: Arc<dyn Assistant>) -> Self {
        Self { settings, service, chosen: None }
    }

    pub fn settings(&self) -> &settings::Ai {
        &self.settings
    }

    /// Asks `service` from now on.
    pub fn use_service(&mut self, service: Arc<dyn Assistant>) {
        self.service = service;
    }

    /// Follows the settings.
    pub fn apply(&mut self, settings: &settings::Ai, cx: &mut Context<Self>) {
        if self.settings == *settings {
            return;
        }
        self.settings = settings.clone();
        self.chosen = None;
        self.on_a_thread(|service, settings| service.stop_unused(settings));
        cx.notify();
    }

    /// The providers that are on.
    pub fn providers(&self) -> Vec<AiProvider> {
        self.settings.enabled()
    }

    /// The one to ask. `None`: all are off.
    pub fn provider(&self) -> Option<AiProvider> {
        self.chosen.or(self.settings.preferred())
    }

    /// Asks the next one that is on from now on.
    pub fn switch_provider(&mut self, cx: &mut Context<Self>) {
        let providers = self.providers();
        let at = providers.iter().position(|p| Some(*p) == self.provider());
        self.chosen = at.map(|at| providers[(at + 1) % providers.len()]);
        cx.notify();
    }

    /// Starts the provider that the user is about to ask.
    pub fn prepare(&self) {
        if let Some(provider) = self.provider() {
            self.on_a_thread(move |service, settings| service.prepare(settings, provider));
        }
    }

    /// Finds out how a provider is. One that is on is started for it.
    pub fn check(&self, provider: AiProvider) -> oneshot::Receiver<Status> {
        let (say, status) = oneshot::channel();
        // No one may be waiting for it any more.
        self.on_a_thread(move |service, settings| drop(say.send(service.check(settings, provider))));
        status
    }

    pub fn ask(&self, question: Question) -> Answer {
        let (say, parts) = unbounded();
        let cancel = Cancel::default();
        let cancelled = cancel.clone();
        self.on_a_thread(move |service, settings| {
            // No one may be listening any more.
            let mut part = |text: &str| drop(say.unbounded_send(Said::Part(text.to_owned())));
            let answer = service.ask(settings, &question, &cancelled, &mut part);
            say.unbounded_send(Said::Done(answer)).ok();
        });
        Answer { cancel, parts }
    }

    fn on_a_thread(&self, run: impl FnOnce(&dyn Assistant, &settings::Ai) + Send + 'static) {
        let (service, settings) = (self.service.clone(), self.settings.clone());
        thread::spawn(move || run(&*service, &settings));
    }
}
