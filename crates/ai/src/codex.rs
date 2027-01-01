//! Codex, through its app server. Ported from HackDesk's `codex-app-server.ts`.
//!
//! The server takes about a second to start, so it stays for the next answer, for ten quiet
//! minutes. An answer has the server to itself; one asked for meanwhile gets its own.

use crate::process::{Launch, Process, run, text_at, version};
use crate::rpc::{Message, Peer, Refusal, message_of};
use crate::{Cancel, Error, Model, Phase, Status, Turn, UsageWindow};
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const NAME: &str = "Codex";
const LIMIT: Duration = Duration::from_secs(15);
const TURN_START_LIMIT: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(10 * 60);
/// What Codex can do besides writing text.
const OFF: [&str; 14] = [
    "apps",
    "plugins",
    "remote_plugin",
    "plugin_sharing",
    "shell_tool",
    "unified_exec",
    "browser_use",
    "in_app_browser",
    "computer_use",
    "image_generation",
    "multi_agent",
    "hooks",
    "workspace_dependencies",
    "memories",
];

/// Settings for this process only: the user's `~/.codex/config.toml` stays as it is.
fn config_args() -> Vec<String> {
    let mut args = vec!["-c".into(), "check_for_update_on_startup=false".into()];
    args.extend(OFF.iter().flat_map(|feature| ["-c".into(), format!("features.{feature}=false")]));
    args
}

fn server_args(mcp_servers: &[String]) -> Vec<String> {
    let mut args = config_args();
    args.extend(
        mcp_servers.iter().flat_map(|name| ["-c".into(), format!("mcp_servers.{name}.enabled=false")]),
    );
    args.push("app-server".into());
    args
}

/// The names in what `codex mcp list --json` prints. `None` if any cannot be read: that server would
/// run.
fn mcp_servers(listing: &str) -> Option<Vec<String>> {
    let listing: Value = serde_json::from_str(listing).ok()?;
    listing.as_array()?.iter().map(|server| text_at(server, "/name").map(str::to_owned)).collect()
}

struct Server {
    peer: Peer,
    /// What it was started with.
    launch: Launch,
}

/// The server that waits for the next answer, and how many times one was put there.
#[derive(Default)]
struct Waiting {
    server: Option<Server>,
    turn: u64,
}

pub(crate) struct Codex {
    app_version: String,
    waiting: Arc<Mutex<Waiting>>,
}

/// Codex gets no tools, so whatever it asks for is turned down.
fn turn_down(peer: &Peer, id: &Value, method: &str) {
    let answer = match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({ "decision": "cancel" })
        }
        "item/permissions/requestApproval" => {
            json!({ "permissions": { "fileSystem": { "entries": [] }, "network": { "enabled": false } } })
        }
        "item/tool/requestUserInput" => json!({ "answers": {} }),
        "mcpServer/elicitation/request" => json!({ "action": "decline" }),
        _ => {
            let message = "HackDesk does not expose Codex tools.";
            return peer.answer(id, Err(json!({ "code": -32601, "message": message })));
        }
    };
    peer.answer(id, Ok(answer));
}

fn meanwhile(peer: &Peer, message: Message) -> Result<(), Error> {
    if let Message::Request { id, method, .. } = message {
        turn_down(peer, &id, &method);
    }
    Ok(())
}

impl From<Refusal> for Error {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Broken(error) => error,
            Refusal::Error(error) => {
                Error::Failed(message_of(&error).unwrap_or("Codex rejected the request.").into())
            }
        }
    }
}

impl Codex {
    pub fn new(app_version: &str) -> Self {
        Self { app_version: app_version.into(), waiting: Arc::default() }
    }

    pub fn stop(&self) {
        self.waiting.lock().unwrap().server = None;
    }

    /// The server that waits, or a new one.
    fn take(&self, launch: &Launch, cancel: &Cancel) -> Result<Server, Error> {
        let waiting = self.waiting.lock().unwrap().server.take();
        match waiting.filter(|server| server.launch == *launch) {
            Some(server) if !server.peer.is_gone() => Ok(server),
            _ => self.start(launch, cancel),
        }
    }

    /// Keeps `server` for the next answer.
    fn keep(&self, server: Server) {
        let mut waiting = self.waiting.lock().unwrap();
        waiting.turn += 1;
        waiting.server = Some(server);
        let turn = waiting.turn;
        let shared = Arc::downgrade(&self.waiting);
        thread::spawn(move || {
            thread::sleep(IDLE);
            if let Some(waiting) = shared.upgrade() {
                let mut waiting = waiting.lock().unwrap();
                if waiting.turn == turn {
                    waiting.server = None;
                }
            }
        });
    }

    fn start(&self, launch: &Launch, cancel: &Cancel) -> Result<Server, Error> {
        let mut args = config_args();
        args.extend(["mcp", "list", "--json"].map(String::from));
        let listing = run(launch, args, "", LIMIT, cancel);
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let Some(servers) = mcp_servers(&listing.text).filter(|_| listing.ok()) else {
            return Err(Error::Failed("HackDesk could not read which MCP servers your Codex configuration runs, so it did not start Codex. Run `codex mcp list` in a terminal to see why.".into()));
        };
        if let Some(name) = servers.iter().find(|name| name.contains(['.', '='])) {
            return Err(Error::Failed(format!(
                "Your Codex MCP server \"{name}\" cannot be switched off for HackDesk because its name contains \".\" or \"=\". Rename it in your Codex configuration."
            )));
        }
        let process = Process::start(launch, server_args(&servers))
            .map_err(|error| Error::Failed(format!("{NAME} could not start: {error}")))?;
        let mut peer = Peer::new(process, NAME, false);
        let client = json!({ "name": "hackdesk", "title": "HackDesk", "version": self.app_version });
        let hello = json!({ "clientInfo": client, "capabilities": null });
        peer.request("initialize", hello, LIMIT, cancel, &mut meanwhile)?;
        peer.notify("initialized", json!({}));
        Ok(Server { peer, launch: launch.clone() })
    }

    /// Starts a server ahead of an answer.
    pub fn prepare(&self, launch: &Launch) {
        if let Ok(server) = self.take(launch, &Cancel::default()) {
            self.keep(server);
        }
    }

    pub fn check(&self, launch: &Launch) -> Status {
        let cancel = Cancel::default();
        let told = run(launch, ["--version"], "", LIMIT, &cancel);
        if !told.ok() {
            return Status::failed(told.errors, "Codex did not report its version.");
        }
        let version = version(&told.text);
        match self.ask_about(launch, &cancel) {
            Ok(status) => Status { version, ..status },
            Err(error) => Status { version, ..Status::failed(error.to_string(), "") },
        }
    }

    fn ask_about(&self, launch: &Launch, cancel: &Cancel) -> Result<Status, Error> {
        let mut server = self.take(launch, cancel)?;
        let mut ask = |method, params| server.peer.request(method, params, LIMIT, cancel, &mut meanwhile);
        let account = ask("account/read", json!({ "refreshToken": false }))?;
        let Some(account) = account.get("account").filter(|account| account.is_object()) else {
            self.keep(server);
            let message = Some("Run `codex login` in a terminal, then refresh.".into());
            return Ok(Status { phase: Phase::SignInRequired, message, ..Status::default() });
        };
        let models = read_models(&ask("model/list", json!({ "includeHidden": false, "limit": 100 }))?);
        // An account with an API key has no such limits.
        let limits = ask("account/rateLimits/read", json!({})).unwrap_or_default();
        self.keep(server);
        if models.is_empty() {
            return Ok(Status::failed(String::new(), "Codex listed no models. Update Codex, then refresh."));
        }
        let window = |name: &str| read_window(limits.get("rateLimits")?.get(name)?);
        let usage = [window("primary"), window("secondary")].into_iter().flatten().collect();
        Ok(Status { phase: Phase::Ready, plan: Some(plan(account)), models, usage, ..Status::default() })
    }

    pub fn answer(&self, launch: &Launch, turn: &mut Turn) -> Result<(), Error> {
        let mut server = self.take(launch, turn.cancel)?;
        let mut running = None;
        let result = run_turn(&mut server.peer, launch, turn, &mut running);
        if let (Err(_), Some((thread, turn))) = (&result, &running) {
            server.peer.ask("turn/interrupt", json!({ "threadId": thread, "turnId": turn }));
        }
        // What it still says about a turn that was stopped names that turn's thread, so the next one
        // does not hear it. A turn without a name cannot be stopped, so the server goes.
        if (result.is_ok() || running.is_some()) && !server.peer.is_gone() {
            self.keep(server);
        }
        result
    }
}

/// Asks in a thread of its own. `running` becomes the thread and the turn once both have a name.
fn run_turn(
    peer: &mut Peer,
    launch: &Launch,
    turn: &mut Turn,
    running: &mut Option<(String, String)>,
) -> Result<(), Error> {
    let mut thread = json!({
        "cwd": launch.folder,
        "approvalPolicy": "never",
        "sandbox": "read-only",
        "ephemeral": true,
        "config": { "web_search": "disabled" },
        "developerInstructions": turn.system,
    });
    if let Some(model) = turn.model {
        thread["model"] = model.into();
    }
    let started = peer.request("thread/start", thread, LIMIT, turn.cancel, &mut meanwhile)?;
    let Some(thread) = text_at(&started, "/thread/id").map(str::to_owned) else {
        return Err(Error::Failed("Codex returned no conversation thread.".into()));
    };
    let request = json!({
        "threadId": thread,
        "input": [{ "type": "text", "text": turn.prompt, "text_elements": [] }],
        "approvalPolicy": "never",
        "sandboxPolicy": { "type": "readOnly", "networkAccess": false },
    });
    let finished = Cell::new(false);
    let (on_text, cancel) = (&mut *turn.on_text, turn.cancel);
    let mut hear = |peer: &Peer, message: Message| -> Result<(), Error> {
        let Message::Notice { method, params } = message else { return meanwhile(peer, message) };
        if text_at(&params, "/threadId") != Some(&thread) {
            return Ok(());
        }
        let failed = |reason: Option<&str>| {
            Err(Error::Failed(reason.unwrap_or("Codex could not finish the response.").into()))
        };
        match method.as_str() {
            "item/agentMessage/delta" => {
                if let Some(text) = params.get("delta").and_then(Value::as_str) {
                    on_text(text);
                }
            }
            "error" if params.get("willRetry") != Some(&Value::Bool(true)) => {
                return failed(text_at(&params, "/error/message"));
            }
            "turn/completed" if text_at(&params, "/turn/status") == Some("completed") => finished.set(true),
            "turn/completed" => return failed(text_at(&params, "/turn/error/message")),
            _ => {}
        }
        Ok(())
    };
    let turn = peer.request("turn/start", request, TURN_START_LIMIT, cancel, &mut hear)?;
    *running = text_at(&turn, "/turn/id").map(|turn| (thread.clone(), turn.to_owned()));
    loop {
        if finished.get() {
            return Ok(());
        }
        if let Some(message) = peer.next(None, cancel)? {
            hear(peer, message)?;
        }
    }
}

fn plan(account: &Value) -> String {
    match text_at(account, "/type") {
        Some("apiKey") => "API key".into(),
        Some("amazonBedrock") => "Amazon Bedrock".into(),
        _ => match text_at(account, "/planType") {
            Some(plan) => format!("ChatGPT {}", crate::capitalized(plan)),
            None => "ChatGPT".into(),
        },
    }
}

fn read_window(window: &Value) -> Option<UsageWindow> {
    Some(UsageWindow {
        used_percent: window.get("usedPercent")?.as_f64()?.clamp(0., 100.),
        minutes: window.get("windowDurationMins").and_then(Value::as_u64),
        resets_at: window.get("resetsAt").and_then(Value::as_i64),
    })
}

fn read_models(answer: &Value) -> Vec<Model> {
    let listed = answer.get("data").and_then(Value::as_array).into_iter().flatten();
    listed
        .filter(|model| model.get("hidden") != Some(&Value::Bool(true)))
        .filter_map(|model| {
            let id = text_at(model, "/model").or(text_at(model, "/id"))?;
            Some(Model {
                id: id.into(),
                label: text_at(model, "/displayName").unwrap_or(id).into(),
                is_default: model.get("isDefault") == Some(&Value::Bool(true)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // "switches off features and every MCP server of the user before starting"
    #[test]
    fn everything_but_text_is_off() {
        let args = server_args(&["mine".into(), "other".into()]);
        for setting in [
            "features.shell_tool=false",
            "features.hooks=false",
            "mcp_servers.mine.enabled=false",
            "mcp_servers.other.enabled=false",
        ] {
            assert!(args.windows(2).any(|w| w == ["-c", setting]), "{setting}");
        }
        assert_eq!(args.last().unwrap(), "app-server");
    }

    // "parses MCP listings, models and usage windows defensively"
    #[test]
    fn what_cannot_be_read_is_not_guessed() {
        assert_eq!(mcp_servers(r#"[{"name":"a"},{"name":"b"}]"#), Some(vec!["a".into(), "b".into()]));
        for listing in [r#"[{"name":"a"},{}]"#, "{}", "No servers"] {
            assert_eq!(mcp_servers(listing), None, "{listing}");
        }
        assert!(read_models(&json!({ "data": [{}, null, { "id": "x", "hidden": true }] })).is_empty());
        assert_eq!(read_window(&json!({ "windowDurationMins": 300 })), None);
        assert_eq!(read_window(&json!({ "usedPercent": 140 })).unwrap().used_percent, 100.);
    }
}
