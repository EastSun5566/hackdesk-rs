//! OpenCode, Gemini CLI and GitHub Copilot, through the [Agent Client Protocol]. Ported from
//! HackDesk's `acp-agent.ts` and `acp-agents.ts`.
//!
//! One process and one session for each answer. The agents start with their tools off: text in a note
//! could otherwise have one run commands that the user's own settings allow. An agent without such a
//! switch is not offered.
//!
//! [Agent Client Protocol]: https://agentclientprotocol.com

use crate::process::{Launch, Process, json_object, text_at};
use crate::rpc::{Message, Peer, Refusal, message_of};
use crate::{Cancel, Error, Model, Phase, Status, Turn};
use hackdesk_settings::AiProvider;
use serde_json::{Map, Value, json};
use std::cmp::Ordering;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

const VERSION: u64 = 1;
const SIGN_IN_REQUIRED: i64 = -32000;
const CHECK_PATIENCE: Duration = Duration::from_secs(60);
/// How long an agent may take to forget what it was asked.
const FORGET_LIMIT: Duration = Duration::from_secs(3);

/// How an agent starts without tools.
struct Start {
    args: Vec<String>,
    /// The mode of a session that has no tools. A session in another mode is refused.
    mode: Option<&'static str>,
    /// The first version that can go without tools.
    min_version: Option<&'static str>,
}

/// An agent of our own in OpenCode, which may use no tool.
const OPENCODE_AGENT: &str = "hackdesk";

/// Gemini CLI puts these above the user's own rules, so nothing they allow comes back.
const GEMINI_POLICY: &str = "[[rule]]\ntoolName = \"*\"\ndecision = \"deny\"\npriority = 999\n";
/// Where an administrator puts Gemini CLI's rules for everyone on this computer.
const GEMINI_SYSTEM_POLICIES: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/GeminiCli/policies"
} else {
    "/etc/gemini-cli/policies"
};

fn start_args(provider: AiProvider, launch: &mut Launch) -> Result<Start, String> {
    match provider {
        AiProvider::OpenCode => {
            // An agent's own rules come after the user's, and the last that matches wins.
            let name = "OPENCODE_CONFIG_CONTENT";
            let theirs = launch.var(name).and_then(|content| json_object(content.to_str()?));
            let mut config = theirs.unwrap_or_default();
            let agent = json!({ "mode": "primary", "permission": { "*": "deny" } });
            config.insert("default_agent".into(), OPENCODE_AGENT.into());
            config.insert("agent".into(), Map::from_iter([(OPENCODE_AGENT.into(), agent)]).into());
            launch.set_var(name, Value::Object(config).to_string());
            Ok(Start { args: vec!["acp".into()], mode: Some(OPENCODE_AGENT), min_version: None })
        }
        AiProvider::Gemini => gemini_start(&launch.folder, Path::new(GEMINI_SYSTEM_POLICIES)),
        // The tools the model may have: none. Earlier versions took this for every tool, or began the
        // answer with a list of those that are off.
        _ => {
            let args = vec!["--acp".into(), "--available-tools=".into()];
            Ok(Start { args, mode: None, min_version: Some("1.0.123") })
        }
    }
}

/// Gemini CLI ignores `--admin-policy` where there are system policies, so there it does not start.
fn gemini_start(folder: &Path, system: &Path) -> Result<Start, String> {
    let mut policies = fs::read_dir(system).into_iter().flatten().flatten();
    if policies.any(|file| file.path().extension().is_some_and(|extension| extension == "toml")) {
        return Err(format!(
            "HackDesk could not turn off Gemini CLI's tools, because this computer has policies in {}.",
            system.display()
        ));
    }
    let policy = folder.join("no-tools.toml");
    if fs::read_to_string(&policy).is_ok_and(|content| content == GEMINI_POLICY) {
        return Ok(gemini_args(&policy));
    }
    // Replaced whole: an agent that starts at the same time must not read half a policy.
    let whole = folder.join(format!("no-tools.toml.{}", std::process::id()));
    fs::write(&whole, GEMINI_POLICY).and_then(|()| fs::rename(&whole, &policy)).map_err(|e| e.to_string())?;
    Ok(gemini_args(&policy))
}

fn gemini_args(policy: &Path) -> Start {
    let args = vec!["--acp".into(), "--admin-policy".into(), policy.to_string_lossy().into()];
    Start { args, mode: None, min_version: None }
}

/// What an agent said of itself and of the session it opened.
struct Session {
    peer: Peer,
    name: &'static str,
    id: String,
    agent: Value,
    options: Value,
}

fn sign_in_command(provider: AiProvider) -> &'static str {
    match provider {
        AiProvider::OpenCode => "opencode auth login",
        AiProvider::Gemini => "gemini",
        _ => "copilot",
    }
}

/// An agent's setting, such as its model, with the values it can have.
fn option<'a>(options: &'a Value, category: &str) -> Option<&'a Value> {
    options.as_array()?.iter().find(|option| {
        text_at(option, "/category") == Some(category) && text_at(option, "/type") == Some("select")
    })
}

fn read_models(options: &Value) -> Vec<Model> {
    let Some(option) = option(options, "model") else { return Vec::new() };
    let current = text_at(option, "/currentValue");
    let values = option.get("options").and_then(Value::as_array).into_iter().flatten();
    // Values may come in groups.
    let values = values.flat_map(|value| match value.get("options").and_then(Value::as_array) {
        Some(group) => group.iter().collect(),
        None => vec![value],
    });
    values
        .filter_map(|value| {
            let id = text_at(value, "/value")?;
            let label = text_at(value, "/name").unwrap_or(id).into();
            Some(Model { id: id.into(), label, is_default: Some(id) == current })
        })
        .collect()
}

fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |version: &str| -> Vec<u64> {
        let numbers = version.split(['.', '-']).map_while(|part| part.parse().ok());
        numbers.collect()
    };
    parts(a).cmp(&parts(b))
}

/// Why a session did not open.
enum Closed {
    SignIn(String),
    Failed(Error),
}

impl From<Error> for Closed {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

fn why_refused(refusal: Refusal, provider: AiProvider) -> Closed {
    let error = match refusal {
        Refusal::Broken(error) => return Closed::Failed(error),
        Refusal::Error(error) => error,
    };
    if error.get("code").and_then(Value::as_i64) == Some(SIGN_IN_REQUIRED) {
        let command = sign_in_command(provider);
        return Closed::SignIn(format!("Run `{command}` in a terminal to sign in, then try again."));
    }
    // "Internal error" alone explains nothing; agents put the reason beside it.
    let reason = text_at(&error, "/data/details").or(text_at(&error, "/data/message"));
    let reason = reason.or(message_of(&error)).unwrap_or("The agent refused the request.");
    Closed::Failed(Error::Failed(reason.into()))
}

/// Waits for the answer to a request. Time an agent spends writing does not count as silence.
fn wait(
    peer: &mut Peer,
    name: &str,
    asked: u64,
    patience: Duration,
    cancel: &Cancel,
    on_update: &mut dyn FnMut(&Value),
) -> Result<Value, Refusal> {
    let used_tool =
        || Error::Failed(format!("{name} tried to use a tool, so HackDesk discarded its answer. Try again."));
    loop {
        let silent = || {
            let message = format!("{name} stopped responding. Try again, or check it in a terminal.");
            Error::Failed(message)
        };
        match peer.next(Some(Instant::now() + patience), cancel)?.ok_or_else(silent)? {
            Message::Answer(id, result) if id == asked => return result.map_err(Refusal::Error),
            Message::Answer(..) => {}
            // What it says around a tool is not the answer, and a tool that is turned down can end the
            // turn as if it were complete.
            Message::Request { id, method, params } if method == "session/request_permission" => {
                peer.answer(&id, Ok(turn_down(&params)));
                return Err(used_tool().into());
            }
            Message::Request { id, .. } => {
                peer.answer(&id, Err(json!({ "code": -32601, "message": "Method not found" })));
            }
            Message::Notice { method, params } if method == "session/update" => {
                let kind = text_at(&params, "/update/sessionUpdate");
                if matches!(kind, Some("tool_call" | "tool_call_update")) {
                    return Err(used_tool().into());
                }
                on_update(&params);
            }
            Message::Notice { .. } => {}
        }
    }
}

/// The answer to a question for permission: no.
fn turn_down(params: &Value) -> Value {
    let options = params.get("options").and_then(Value::as_array).into_iter().flatten();
    let no = options.filter(|option| text_at(option, "/kind") == Some("reject_once"));
    match no.filter_map(|option| text_at(option, "/optionId")).next() {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

/// The agent's own way to take instructions for a session, if it has one.
fn system_prompt(agent: &Value, system: &str) -> Option<Value> {
    let can = agent.pointer("/agentCapabilities/sessionCapabilities/systemPrompt")?;
    let whole = can.pointer("/mode/override").is_some_and(|mode| !mode.is_null());
    let mode = if whole { "override" } else { "append" };
    (!can.is_null()).then(|| json!({ "mode": mode, "content": [{ "type": "text", "text": system }] }))
}

impl Session {
    fn open(
        provider: AiProvider,
        launch: &Launch,
        app_version: &str,
        system: &str,
        patience: Duration,
        cancel: &Cancel,
    ) -> Result<Self, Closed> {
        let name = provider.title();
        let mut launch = launch.clone();
        let Start { args, mode, min_version } = start_args(provider, &mut launch).map_err(Error::Failed)?;
        let process = Process::start(&launch, args)
            .map_err(|error| Error::Failed(format!("{name} could not start: {error}")))?;
        let mut peer = Peer::new(process, name, true);
        let mut ask = |method, params| {
            let asked = peer.ask(method, params);
            wait(&mut peer, name, asked, patience, cancel, &mut |_| {})
                .map_err(|refusal| why_refused(refusal, provider))
        };
        let client = json!({ "name": "hackdesk", "title": "HackDesk", "version": app_version });
        // No files, terminal or forms: an agent has only what it brings itself.
        let hello = json!({ "protocolVersion": VERSION, "clientInfo": client, "clientCapabilities": {} });
        let agent = ask("initialize", hello)?;
        if agent.get("protocolVersion").and_then(Value::as_u64) != Some(VERSION) {
            let message = "uses a version of the Agent Client Protocol that HackDesk does not support.";
            return Err(Error::Failed(format!("{name} {message}")).into());
        }
        let version = text_at(&agent, "/agentInfo/version").unwrap_or_default();
        if let Some(min) = min_version.filter(|min| compare_versions(version, min).is_lt()) {
            let message = format!("HackDesk needs {name} {min} or later. Update {name}, then try again.");
            return Err(Error::Failed(message).into());
        }
        let mut request = json!({ "cwd": launch.folder, "mcpServers": [] });
        if let Some(prompt) = system_prompt(&agent, system).filter(|_| !system.is_empty()) {
            request["systemPrompt"] = prompt;
        }
        let opened = ask("session/new", request)?;
        let options = opened.get("configOptions").cloned().unwrap_or_default();
        let current = option(&options, "mode").and_then(|option| text_at(option, "/currentValue"));
        if mode.is_some() && current != mode {
            let message =
                format!("HackDesk could not turn off {name}'s tools. Update {name}, then try again.");
            return Err(Error::Failed(message).into());
        }
        let id = text_at(&opened, "/sessionId").unwrap_or_default().to_owned();
        Ok(Self { peer, name, id, agent, options })
    }

    /// Stops a turn that still runs, and has the agent forget the note's text if it can. Nobody waits
    /// for this.
    fn close(mut self, finished: bool) {
        if !finished {
            self.peer.notify("session/cancel", json!({ "sessionId": self.id }));
        }
        let can = self.agent.pointer("/agentCapabilities/sessionCapabilities/delete");
        if can.is_some_and(|can| !can.is_null()) {
            thread::spawn(move || {
                let session = json!({ "sessionId": self.id });
                let cancel = Cancel::default();
                let _ =
                    self.peer.request("session/delete", session, FORGET_LIMIT, &cancel, &mut |_, _| Ok(()));
                self.peer.finish();
            });
        }
    }
}

pub(crate) fn check(provider: AiProvider, launch: &Launch, app_version: &str) -> Status {
    let cancel = Cancel::default();
    match Session::open(provider, launch, app_version, "", CHECK_PATIENCE, &cancel) {
        Ok(session) => {
            let version = text_at(&session.agent, "/agentInfo/version").map(str::to_owned);
            let models = read_models(&session.options);
            session.close(true);
            Status { phase: Phase::Ready, version, models, ..Status::default() }
        }
        Err(Closed::SignIn(message)) => {
            Status { phase: Phase::SignInRequired, message: Some(message), ..Status::default() }
        }
        Err(Closed::Failed(error)) => Status::failed(error.to_string(), ""),
    }
}

pub(crate) fn answer(
    provider: AiProvider,
    launch: &Launch,
    app_version: &str,
    turn: &mut Turn,
) -> Result<(), Error> {
    let opened = Session::open(provider, launch, app_version, &turn.system, turn.patience, turn.cancel);
    let mut session = opened.map_err(|closed| match closed {
        Closed::SignIn(message) => Error::Failed(message),
        Closed::Failed(error) => error,
    })?;
    let result = session.answer(provider, turn);
    session.close(result.is_ok());
    result
}

impl Session {
    fn answer(&mut self, provider: AiProvider, turn: &mut Turn) -> Result<(), Error> {
        let (name, id, patience, cancel) = (self.name, &self.id, turn.patience, turn.cancel);
        let refused = |refusal| match why_refused(refusal, provider) {
            Closed::SignIn(message) => Error::Failed(message),
            Closed::Failed(error) => error,
        };
        let peer = &mut self.peer;
        if let (Some(model), Some(option)) = (turn.model, option(&self.options, "model"))
            && text_at(option, "/currentValue") != Some(model)
        {
            let change = json!({ "sessionId": id, "configId": option.get("id"), "value": model });
            let asked = peer.ask("session/set_config_option", change);
            wait(peer, name, asked, patience, cancel, &mut |_| {}).map_err(refused)?;
        }
        let text = match system_prompt(&self.agent, &turn.system) {
            Some(_) => turn.prompt.to_owned(),
            None => format!("{}\n\n{}", turn.system, turn.prompt),
        };
        let prompt = json!({ "sessionId": id, "prompt": [{ "type": "text", "text": text }] });
        let asked = peer.ask("session/prompt", prompt);
        let on_text = &mut *turn.on_text;
        let mut on_update = |params: &Value| {
            let is_answer = text_at(params, "/update/sessionUpdate") == Some("agent_message_chunk")
                && text_at(params, "/update/content/type") == Some("text")
                && text_at(params, "/sessionId") == Some(id);
            let text = params.pointer("/update/content/text").and_then(Value::as_str);
            if let Some(text) = text.filter(|_| is_answer) {
                on_text(text);
            }
        };
        let done = wait(peer, name, asked, patience, cancel, &mut on_update).map_err(refused)?;
        let why = match text_at(&done, "/stopReason") {
            Some("end_turn") => return Ok(()),
            Some("max_tokens") => {
                "stopped before the answer was complete because it reached its length limit."
            }
            Some("max_turn_requests") => {
                "stopped before the answer was complete because it reached its request limit."
            }
            Some("refusal") => "declined to answer.",
            _ => "could not finish the response.",
        };
        Err(Error::Failed(format!("{name} {why}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(folder: &Path) -> Launch {
        Launch { program: "agent".into(), env: Vec::new(), folder: folder.into() }
    }

    // "gives OpenCode an agent of its own that denies every tool, and keeps other inline settings"
    #[test]
    fn opencode_gets_an_agent_without_tools() {
        let mut launch = launch(Path::new("/"));
        launch.set_var("OPENCODE_CONFIG_CONTENT", r#"{"model":"a/one","default_agent":"build"}"#);
        let start = start_args(AiProvider::OpenCode, &mut launch).unwrap();
        assert_eq!((start.args, start.mode), (vec!["acp".into()], Some("hackdesk")));
        let config = launch.var("OPENCODE_CONFIG_CONTENT").unwrap().to_str().unwrap();
        assert_eq!(
            Value::Object(json_object(config).unwrap()),
            json!({
                "model": "a/one",
                "default_agent": "hackdesk",
                "agent": { "hackdesk": { "mode": "primary", "permission": { "*": "deny" } } },
            })
        );
    }

    // "gives Gemini CLI an admin policy that denies every tool, and repairs a changed one" and "does
    // not start Gemini CLI where system policies would replace that one"
    #[test]
    fn gemini_gets_a_policy_against_every_tool() {
        let folder = tempfile::tempdir().unwrap();
        let system = tempfile::tempdir().unwrap();
        let policy = folder.path().join("no-tools.toml");
        fs::write(&policy, "changed").unwrap();
        let start = gemini_start(folder.path(), system.path()).ok().unwrap();
        assert_eq!(start.args, ["--acp", "--admin-policy", policy.to_str().unwrap()]);
        assert_eq!(fs::read_to_string(&policy).unwrap(), GEMINI_POLICY);

        fs::write(system.path().join("company.toml"), "").unwrap();
        let refused = gemini_start(folder.path(), system.path()).err().unwrap();
        assert!(refused.starts_with("HackDesk could not turn off Gemini CLI's tools"), "{refused}");
    }

    // "gives Copilot an empty list of tools"
    #[test]
    fn copilot_gets_an_empty_list_of_tools() {
        let start = start_args(AiProvider::Copilot, &mut launch(Path::new("/"))).ok().unwrap();
        assert_eq!(start.args, ["--acp", "--available-tools="]);
        assert!(compare_versions("1.0.99", start.min_version.unwrap()).is_lt());
        assert!(compare_versions("1.0.123", "1.0.123").is_eq());
        assert!(compare_versions("1.1.0", "1.0.123").is_gt());
    }

    #[test]
    fn a_question_for_permission_is_turned_down() {
        let options = json!([
            { "optionId": "once", "kind": "allow_once" },
            { "optionId": "no", "kind": "reject_once" },
        ]);
        assert_eq!(
            turn_down(&json!({ "options": options })),
            json!({ "outcome": { "outcome": "selected", "optionId": "no" } })
        );
        assert_eq!(turn_down(&json!({})), json!({ "outcome": { "outcome": "cancelled" } }));
    }
}
