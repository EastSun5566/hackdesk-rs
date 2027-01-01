//! Finds the tool of a provider and asks it. Ported from HackDesk's `service.ts`.

use crate::codex::Codex;
use crate::locate::{self, Env};
use crate::process::Launch;
use crate::{Cancel, Error, Phase, Status, Turn, acp, claude};
use hackdesk_settings::{Ai, AiProvider};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Claude Code pays with these instead of the claude.ai plan.
const ANTHROPIC_KEYS: [&str; 2] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

/// Every tool runs with its own tools off. The model is told so too.
const NO_TOOLS: &str =
    "Do not use tools, read files, run commands, inspect the environment, or access the network.";

/// How long a tool may say nothing before it counts as stuck.
const PATIENCE: Duration = Duration::from_secs(120);

pub struct Question {
    pub provider: AiProvider,
    /// What the model is to be and do.
    pub instructions: String,
    pub prompt: String,
}

/// What the app needs of AI. Tests stand in for it.
pub trait Assistant: Send + Sync {
    /// Finds a provider, and asks it how it is if it is on.
    fn check(&self, settings: &Ai, provider: AiProvider) -> Status;

    /// Gives the whole answer, and each part to `on_text` as it comes.
    fn ask(
        &self,
        settings: &Ai,
        question: &Question,
        cancel: &Cancel,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, Error>;

    /// Starts what is slow to start, for a question the user is about to ask.
    fn prepare(&self, settings: &Ai, provider: AiProvider);

    /// Stops what still runs for providers that are off now.
    fn stop_unused(&self, settings: &Ai);
}

pub struct Service {
    version: String,
    /// Holds a private empty folder for each provider.
    folder: PathBuf,
    env: Env,
    login_path: OnceLock<Option<String>>,
    codex: Codex,
    patience: Duration,
}

impl Service {
    /// `version` is the app's, and `folder` a place of its own for the tools.
    pub fn new(version: &str, folder: PathBuf) -> Self {
        Self {
            version: version.into(),
            folder,
            env: std::env::vars_os().collect(),
            login_path: OnceLock::new(),
            codex: Codex::new(version),
            patience: PATIENCE,
        }
    }

    /// For tests: the environment the tools are looked for and run in, and how long they may be silent.
    pub fn in_environment(mut self, env: Env, patience: Duration) -> Self {
        (self.env, self.patience) = (env, patience);
        self.login_path = OnceLock::from(None);
        self
    }

    fn launch(&self, settings: &Ai, provider: AiProvider) -> Result<(Launch, bool), String> {
        if provider == AiProvider::Apple {
            return Err("This build of HackDesk does not include Apple Intelligence.".into());
        }
        let settings = &settings.providers[provider];
        let login = self.login_path.get_or_init(|| locate::login_path(&self.env));
        let folders = locate::search_path(login.as_deref(), &self.env);
        let program = locate::find(provider.id(), settings.command_path.as_deref(), &folders)?;
        let env = locate::environment(&program, &folders, &self.env);
        let folder = self.folder.join(provider.id()).join("workspace");
        let mut launch = Launch { program, env, folder };
        let has_key = provider == AiProvider::Claude
            && ANTHROPIC_KEYS.iter().any(|key| launch.var(key).is_some_and(|key| !key.is_empty()));
        if has_key && settings.ignore_api_key {
            ANTHROPIC_KEYS.iter().for_each(|key| launch.remove_var(key));
        }
        Ok((launch, has_key))
    }
}

/// Makes the folder a tool runs in, which only the user can read.
fn make_private(folder: &Path) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

impl Assistant for Service {
    fn check(&self, settings: &Ai, provider: AiProvider) -> Status {
        let (launch, api_key_in_environment) = match self.launch(settings, provider) {
            Ok(found) => found,
            Err(message) => {
                return Status { phase: Phase::NotInstalled, message: Some(message), ..Status::default() };
            }
        };
        let command = Some(launch.program.clone());
        // Looking for a tool runs nothing. Only one the user turned on is started.
        let status = if !settings.providers[provider].enabled {
            Status::default()
        } else if let Err(error) = make_private(&launch.folder) {
            Status::failed(error.to_string(), "")
        } else {
            match provider {
                AiProvider::Claude => claude::check(&launch),
                AiProvider::Codex => self.codex.check(&launch),
                _ => acp::check(provider, &launch, &self.version),
            }
        };
        Status { command, api_key_in_environment, ..status }
    }

    fn ask(
        &self,
        settings: &Ai,
        question: &Question,
        cancel: &Cancel,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<String, Error> {
        let provider = question.provider;
        let title = provider.title();
        if !settings.providers[provider].enabled {
            return Err(Error::Failed(format!("Turn on {title} in Settings › AI before using it.")));
        }
        let (launch, _) = self.launch(settings, provider).map_err(Error::Failed)?;
        make_private(&launch.folder).map_err(|error| Error::Failed(error.to_string()))?;
        let mut answer = String::new();
        let mut hear = |text: &str| {
            answer.push_str(text);
            on_text(text);
        };
        let mut turn = Turn {
            model: settings.providers[provider].model.as_deref(),
            system: format!("{} {NO_TOOLS}", question.instructions).trim_start().to_owned(),
            prompt: &question.prompt,
            cancel,
            on_text: &mut hear,
            patience: self.patience,
        };
        match provider {
            AiProvider::Claude => claude::answer(&launch, &mut turn),
            AiProvider::Codex => self.codex.answer(&launch, &mut turn),
            _ => acp::answer(provider, &launch, &self.version, &mut turn),
        }?;
        if answer.trim().is_empty() {
            return Err(Error::Failed(format!("{title} returned no answer. Try again.")));
        }
        Ok(answer)
    }

    fn prepare(&self, settings: &Ai, provider: AiProvider) {
        // The others start anew for each answer.
        if provider == AiProvider::Codex
            && settings.providers[provider].enabled
            && let Ok((launch, _)) = self.launch(settings, provider)
            && make_private(&launch.folder).is_ok()
        {
            self.codex.prepare(&launch);
        }
    }

    fn stop_unused(&self, settings: &Ai) {
        if !settings.providers[AiProvider::Codex].enabled {
            self.codex.stop();
        }
    }
}
