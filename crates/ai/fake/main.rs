//! Plays `claude`, `codex` and `opencode` for the tests, by the name it is started with. Ported from
//! HackDesk's `fake-cli-fixtures.ts`. They answer "Hello", or "Bonjour" for Codex.
//!
//! `fake.json` beside the program changes what it does. What it is started with and told goes to
//! `args.ndjson` and `received.ndjson` there.

use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, Write, stdin};
use std::path::PathBuf;
use std::process::{Command, exit};

struct Fake {
    folder: PathBuf,
    /// The settings in `fake.json`.
    how: Value,
}

fn main() {
    let program = PathBuf::from(std::env::args_os().next().unwrap());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = program.parent().unwrap().to_owned();
    let how = fs::read_to_string(folder.join("fake.json")).ok();
    let how = how.and_then(|how| serde_json::from_str(&how).ok()).unwrap_or_default();
    let fake = Fake { folder, how };
    fake.log("args.ndjson", &json!(args));
    match program.file_name().and_then(|name| name.to_str()) {
        Some("claude") => fake.claude(&args),
        Some("codex") => fake.codex(&args),
        _ => fake.agent(&args),
    }
}

fn out(value: Value) {
    println!("{value}");
}

fn received() -> impl Iterator<Item = Value> {
    stdin().lock().lines().map_while(Result::ok).filter_map(|line| serde_json::from_str(&line).ok())
}

impl Fake {
    fn log(&self, name: &str, value: &Value) {
        let mut file = OpenOptions::new().create(true).append(true).open(self.folder.join(name)).unwrap();
        writeln!(file, "{value}").unwrap();
    }

    fn mode(&self) -> &str {
        self.how["mode"].as_str().unwrap_or_default()
    }

    fn is(&self, name: &str) -> bool {
        self.how[name] == true
    }

    /// Ends without an answer, and leaves a process that holds the output open.
    fn crash_with_orphan(&self) -> ! {
        let orphan = Command::new("sleep").arg("20").stdin(std::process::Stdio::null()).spawn().unwrap();
        fs::write(self.folder.join("orphan"), orphan.id().to_string()).unwrap();
        eprintln!("crashed mid-turn");
        exit(1)
    }

    fn claude(&self, args: &[String]) {
        match args[0].as_str() {
            "--version" => return println!("2.1.0 (Claude Code)"),
            "auth" => return out(json!({ "loggedIn": !self.is("signedOut"), "subscriptionType": "max" })),
            _ => {}
        }
        for message in received() {
            self.log("received.ndjson", &message);
            let id = &message["request_id"];
            let answer = |response: Value| {
                let response = json!({ "subtype": "success", "request_id": id, "response": response });
                out(json!({ "type": "control_response", "response": response }));
            };
            match (message["type"].as_str(), message["request"]["subtype"].as_str()) {
                (_, Some("initialize")) => answer(json!({
                    "models": [
                        { "value": "default", "displayName": "Default", "resolvedModel": "model-a" },
                        { "value": "opus", "displayName": "Opus", "resolvedModel": "model-a" },
                        { "value": "model-a", "displayName": "Model A again", "resolvedModel": "model-a" },
                        { "value": "haiku", "displayName": "Haiku", "resolvedModel": "model-b" },
                    ],
                    "account": if self.is("noAccount") {
                        json!({ "apiProvider": "firstParty" })
                    } else {
                        json!({ "subscriptionType": "claude_max", "apiProvider": "firstParty" })
                    },
                })),
                (_, Some("get_usage")) => answer(json!({
                    "rate_limits_available": !self.is("noAccount"),
                    "rate_limits": {
                        "five_hour": { "utilization": 74, "resets_at": "2026-10-17T20:20:00.000Z" },
                        "seven_day": { "utilization": 46, "resets_at": "2026-10-22T14:00:00.000Z" },
                    },
                })),
                (Some("control_response"), _) => {
                    let result = format!("answered:{}", message["response"]["subtype"].as_str().unwrap());
                    out(
                        json!({ "type": "result", "subtype": "success", "is_error": false, "result": result }),
                    );
                }
                (Some("user"), _) => self.claude_turn(),
                _ => {}
            }
        }
    }

    fn claude_turn(&self) {
        match self.mode() {
            "hang" => {}
            "orphan" => self.crash_with_orphan(),
            "error" => {
                out(
                    json!({ "type": "result", "subtype": "success", "is_error": true, "result": "Not logged in" }),
                );
            }
            "ask" => {
                let request = json!({ "subtype": "can_use_tool", "tool_name": "Bash", "input": {} });
                out(json!({ "type": "control_request", "request_id": "ask-1", "request": request }));
            }
            _ => {
                for text in ["Hel", "lo"] {
                    let delta = json!({ "type": "text_delta", "text": text });
                    let event = json!({ "type": "content_block_delta", "delta": delta });
                    out(json!({ "type": "stream_event", "event": event }));
                }
                out(json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Hello" }));
            }
        }
    }

    fn codex(&self, args: &[String]) {
        if args[0] == "--version" {
            return println!("codex-cli 0.200.0");
        }
        if args.iter().any(|arg| arg == "mcp") {
            let servers = self.how.get("mcp").cloned();
            return out(servers.unwrap_or_else(|| json!([{ "name": "mine", "enabled": true }])));
        }
        assert_eq!(args.last().unwrap(), "app-server");
        for message in received() {
            self.log("received.ndjson", &message);
            let reply = |result: Value| out(json!({ "id": message["id"], "result": result }));
            let notice = |method: &str, params: Value| out(json!({ "method": method, "params": params }));
            // Our question for permission was answered.
            if message["id"] == "srv-1" {
                for delta in ["Bon", "jour"] {
                    notice(
                        "item/agentMessage/delta",
                        json!({ "threadId": "t1", "turnId": "u1", "delta": delta }),
                    );
                }
                let turn = match self.mode() {
                    "limit" => {
                        json!({ "id": "u1", "status": "failed", "error": { "message": "Usage limit reached" } })
                    }
                    _ => json!({ "id": "u1", "status": "completed" }),
                };
                notice("turn/completed", json!({ "threadId": "t1", "turn": turn }));
                continue;
            }
            match message["method"].as_str() {
                Some("initialize") => reply(json!({ "userAgent": "fake" })),
                Some("account/read") if self.is("signedOut") => reply(json!({ "account": null })),
                Some("account/read") => {
                    let account = json!({ "type": "chatgpt", "email": "x@example.test", "planType": "plus" });
                    reply(json!({ "account": account }));
                }
                Some("model/list") => reply(json!({ "data": [
                    { "id": "m1", "model": "gpt-test", "displayName": "GPT Test", "isDefault": true },
                    { "id": "m2", "model": "gpt-hidden", "displayName": "Hidden", "hidden": true },
                ] })),
                Some("account/rateLimits/read") => reply(json!({ "rateLimits": {
                    "primary": { "usedPercent": 85, "windowDurationMins": 300, "resetsAt": 2_000_000_000 },
                    "secondary": null,
                } })),
                Some("thread/start") => reply(json!({ "thread": { "id": "t1" } })),
                Some("turn/start") if self.mode() == "orphan" => self.crash_with_orphan(),
                Some("turn/start") => {
                    reply(json!({ "turn": { "id": "u1", "status": "inProgress" } }));
                    if self.mode() != "hang" {
                        let params = json!({ "threadId": "t1", "turnId": "u1" });
                        let method = "item/commandExecution/requestApproval";
                        out(json!({ "id": "srv-1", "method": method, "params": params }));
                    }
                }
                Some("turn/interrupt") => reply(json!({})),
                _ => {}
            }
        }
    }

    fn agent(&self, args: &[String]) {
        assert_eq!(args.last().unwrap(), "acp");
        let out = |mut value: Value| {
            value["jsonrpc"] = "2.0".into();
            out(value);
        };
        let update = |update: Value| {
            out(json!({ "method": "session/update", "params": { "sessionId": "s1", "update": update } }));
        };
        let say = |text: &str| {
            let content = json!({ "type": "text", "text": text });
            update(json!({ "sessionUpdate": "agent_message_chunk", "content": content }));
        };
        let mut prompt = Value::Null;
        let answer = |prompt: &Value| {
            let thought = json!({ "type": "text", "text": "thinking" });
            update(json!({ "sessionUpdate": "agent_thought_chunk", "content": thought }));
            say("Hel");
            say("lo");
            let reason = self.how["stopReason"].as_str().unwrap_or("end_turn");
            out(json!({ "id": prompt, "result": { "stopReason": reason } }));
        };
        for message in received() {
            self.log("received.ndjson", &message);
            let id = message["id"].clone();
            let reply = |result: Value| out(json!({ "id": id, "result": result }));
            if id == "ask-1" {
                answer(&prompt);
                continue;
            }
            match message["method"].as_str() {
                Some("initialize") => {
                    let mut can = json!({ "delete": {} });
                    if let Some(system) = self.how.get("systemPrompt") {
                        can["systemPrompt"] = system.clone();
                    }
                    reply(json!({
                        "protocolVersion": self.how["protocol"].as_u64().unwrap_or(1),
                        "agentInfo": { "name": "fake", "version": "2.6.7" },
                        "agentCapabilities": { "sessionCapabilities": can },
                    }));
                }
                Some("session/new") if self.is("signedOut") => {
                    let error = json!({ "code": -32000, "message": "Authentication required" });
                    out(json!({ "id": id, "error": error }));
                }
                Some("session/new") => {
                    let config = std::env::var("OPENCODE_CONFIG_CONTENT").unwrap_or_default();
                    let config: Value = serde_json::from_str(&config).unwrap_or_default();
                    let mode = match config["default_agent"].as_str() {
                        Some(agent) if !self.is("keepsTools") => agent,
                        _ => "build",
                    };
                    let option = |id: &str, current: &str, options: Value| json!({ "id": id, "category": id, "type": "select", "currentValue": current, "options": options });
                    let models = json!([
                        { "group": "a", "name": "A", "options": [{ "value": "a/one", "name": "A / One" }] },
                        { "group": "b", "name": "B", "options": [{ "value": "b/two", "name": "B / Two" }] },
                    ]);
                    let options = [option("mode", mode, json!([])), option("model", "a/one", models)];
                    reply(json!({ "sessionId": "s1", "configOptions": options }));
                }
                Some("session/set_config_option") => reply(json!({ "configOptions": [] })),
                Some("session/prompt") => {
                    prompt = id.clone();
                    match self.mode() {
                        "hang" => say("partial"),
                        "crash" => {
                            eprintln!("crashed mid-turn");
                            exit(1);
                        }
                        "error" => {
                            let details = json!({ "details": "Usage limit reached" });
                            let error =
                                json!({ "code": -32603, "message": "Internal error", "data": details });
                            out(json!({ "id": id, "error": error }));
                        }
                        "silent" => reply(json!({ "stopReason": "end_turn" })),
                        "tool" => {
                            say("Let me look. ");
                            update(
                                json!({ "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Run" }),
                            );
                            answer(&prompt);
                        }
                        "ask" => {
                            out(json!({ "id": "ask-1", "method": "session/request_permission", "params": {
                            "sessionId": "s1",
                            "toolCall": { "toolCallId": "c1", "title": "Run a command" },
                            "options": [
                                { "optionId": "once", "name": "Allow", "kind": "allow_once" },
                                { "optionId": "no", "name": "Reject", "kind": "reject_once" },
                            ],
                        } }))
                        }
                        _ => answer(&prompt),
                    }
                }
                Some("session/delete") => reply(json!({})),
                _ => {}
            }
        }
    }
}
