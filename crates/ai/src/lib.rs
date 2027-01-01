//! Asks the AI tools the user has on this computer, with the accounts they signed in to there.
//! Ported from HackDesk's `plugins/hackdesk.ai`.
//!
//! - [`Service`] finds a tool, says how it is, and asks it. Its methods wait for the tool, so call
//!   them from a thread of their own.
//! - [`prompts`] has the words of each request.
//! - `claude`, `codex` and `acp` each know how to talk to a kind of tool, over the lines that
//!   `process` reads and writes. `locate` finds the programs.
//!
//! Every tool runs with its own tools off, in a private empty folder: text in a note must not be able
//! to have it read files or run commands. Nothing runs until the user turns a provider on.

mod acp;
mod claude;
mod codex;
mod locate;
mod process;
pub mod prompts;
mod rpc;
mod service;

pub use service::{Assistant, Question, Service};

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Stops a request from another thread.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    /// Why, in words for the user.
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("The AI request was cancelled."),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

/// One request to a tool.
struct Turn<'a> {
    model: Option<&'a str>,
    /// What the model is to be.
    system: String,
    prompt: &'a str,
    cancel: &'a Cancel,
    /// Gets the answer as it is written.
    on_text: &'a mut dyn FnMut(&str),
    /// How long a tool may say nothing at all.
    patience: Duration,
}

/// How a provider is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// It is off, and was only looked for.
    #[default]
    Off,
    NotInstalled,
    SignInRequired,
    Ready,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub phase: Phase,
    /// What is wrong, and what to do about it.
    pub message: Option<String>,
    pub version: Option<String>,
    /// The program that was found.
    pub command: Option<PathBuf>,
    /// The name of the plan, such as "ChatGPT Plus". Never the account.
    pub plan: Option<String>,
    pub models: Vec<Model>,
    /// How much of the plan is used, the shortest time first.
    pub usage: Vec<UsageWindow>,
    /// Claude only: a key in the environment pays instead of the claude.ai plan.
    pub api_key_in_environment: bool,
}

impl Status {
    /// `message`, or `otherwise` if the tool said nothing.
    fn failed(message: String, otherwise: &str) -> Self {
        let message = if message.is_empty() { otherwise.into() } else { message };
        Self { phase: Phase::Failed, message: Some(message), ..Self::default() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub label: String,
    /// The one used if the user chose none.
    pub is_default: bool,
}

/// What a plan allows in some time.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageWindow {
    pub used_percent: f64,
    pub minutes: Option<u64>,
    /// In seconds since 1970.
    pub resets_at: Option<i64>,
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Reads an ISO 8601 time, such as `2026-10-17T20:20:00.000Z`.
fn unix_seconds(time: &str) -> Option<i64> {
    time.parse::<jiff::Timestamp>().ok().map(|time| time.as_second())
}
