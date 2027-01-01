//! Claude Code, one process for each answer. Ported from HackDesk's `claude-cli.ts`.
//!
//! Both sides write one JSON object on each line (`stream-json`). Everything but text is off: tools,
//! skills, hooks, MCP servers and the browser. Nothing is kept afterwards.

use crate::process::{Event, Launch, Output, Process, json_object, run, text_at, version};
use crate::{Cancel, Error, Model, Phase, Status, Turn, UsageWindow};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

const NAME: &str = "Claude Code";
const CHECK_LIMIT: Duration = Duration::from_secs(10);
const CATALOG_LIMIT: Duration = Duration::from_secs(30);
const MODELS: &str = "hackdesk-models";
const USAGE: &str = "hackdesk-usage";
/// With a company's own list of MCP servers, Claude Code refuses to be given another.
const MANAGED_MCP: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode/managed-mcp.json"
} else {
    "/etc/claude-code/managed-mcp.json"
};

/// Talks in JSON, keeps nothing, and runs none of the user's hooks or MCP servers.
fn session_args(managed_mcp: bool) -> Vec<&'static str> {
    let mut args = vec![
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ];
    if !managed_mcp {
        args.extend(["--strict-mcp-config", "--mcp-config", r#"{"mcpServers":{}}"#]);
    }
    args
}

/// Only writes text, in one request. `--bare` is left out on purpose: it refuses the sign-in with a
/// claude.ai plan.
fn turn_args<'a>(model: Option<&'a str>, system: &'a str, managed_mcp: bool) -> Vec<&'a str> {
    let mut args: Vec<&str> = session_args(managed_mcp);
    if let Some(model) = model {
        args.extend(["--model", model]);
    }
    args.extend(["--include-partial-messages", "--disable-slash-commands", "--no-chrome"]);
    args.extend(["--tools", "", "--disallowedTools", "*", "--max-turns", "1", "--system-prompt", system]);
    args
}

pub(crate) fn check(launch: &Launch) -> Status {
    let cancel = Cancel::default();
    let told = run(launch, ["--version"], "", CHECK_LIMIT, &cancel);
    if !told.ok() {
        return Status::failed(told.errors, "Claude Code did not report its version.");
    }
    let version = version(&told.text);
    let auth = run(launch, ["auth", "status", "--json"], "", CHECK_LIMIT, &cancel);
    if signed_in(&auth) == Some(false) {
        let message = Some("Run `claude auth login` in a terminal, then refresh.".into());
        return Status { phase: Phase::SignInRequired, message, version, ..Status::default() };
    }
    // No prompt follows these, so it answers them and ends without calling a model.
    let requests: String = [(MODELS, "initialize"), (USAGE, "get_usage")]
        .map(|(id, kind)| {
            let request = json!({ "subtype": kind });
            format!("{}\n", json!({ "type": "control_request", "request_id": id, "request": request }))
        })
        .concat();
    let args = session_args(Path::new(MANAGED_MCP).exists());
    let catalog = run(launch, args, &requests, CATALOG_LIMIT, &cancel);
    let (models, plan) = read_catalog(&catalog.text).unwrap_or_default();
    if models.is_empty() {
        let failed =
            Status::failed(catalog.errors, "Claude Code listed no models. Update Claude Code, then refresh.");
        return Status { version, ..failed };
    }
    // A key in the environment wins over the sign-in, so say what pays.
    let key = launch.var("ANTHROPIC_API_KEY").is_some_and(|key| !key.is_empty());
    let plan = plan.or(key.then(|| "API key (ANTHROPIC_API_KEY)".into()));
    Status {
        phase: Phase::Ready,
        version,
        models,
        plan,
        usage: read_usage(&catalog.text),
        ..Status::default()
    }
}

fn signed_in(auth: &Output) -> Option<bool> {
    let status = json_object(auth.text.trim())?;
    Some(["loggedIn", "authenticated"].iter().any(|key| status.get(*key) == Some(&Value::Bool(true))))
}

/// The answer to one of our requests, among the lines printed.
fn response(output: &str, id: &str) -> Option<Value> {
    output.lines().filter_map(json_object).map(Value::Object).find_map(|line| {
        let ours = text_at(&line, "/type") == Some("control_response")
            && text_at(&line, "/response/request_id") == Some(id);
        ours.then(|| line.pointer("/response/response").cloned()).flatten()
    })
}

/// The models, each once, and the plan the user is signed in with.
fn read_catalog(output: &str) -> Option<(Vec<Model>, Option<String>)> {
    let answer = response(output, MODELS)?;
    let listed = answer.get("models")?.as_array()?;
    let is_default = |model: &&Value| text_at(model, "/value") == Some("default");
    let default = listed.iter().find(is_default).and_then(|model| text_at(model, "/resolvedModel"));
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for model in listed {
        let Some(id) = text_at(model, "/value").filter(|id| *id != "default") else { continue };
        let target = text_at(model, "/resolvedModel").unwrap_or(id);
        if seen.insert(target) {
            models.push(Model {
                id: id.into(),
                label: label(model).unwrap_or(id).into(),
                is_default: Some(target) == default,
            });
        }
    }
    Some((models, answer.get("account").and_then(plan)))
}

/// With an API key the name is only the family ("Sonnet"), and the description starts with the
/// whole name ("Sonnet 5.5 · Efficient for routine tasks").
fn label(model: &Value) -> Option<&str> {
    let whole = text_at(model, "/description").and_then(|d| d.split_once(" · ")).map(|(name, _)| name.trim());
    whole.filter(|name| !name.is_empty()).or(text_at(model, "/displayName"))
}

fn plan(account: &Value) -> Option<String> {
    if let Some(provider) = text_at(account, "/apiProvider").filter(|p| *p != "firstParty") {
        return Some(provider.into());
    }
    // "pro", "claude_max" or "Claude Pro", depending on the version.
    let plan = text_at(account, "/subscriptionType")?.replace(['_', '-'], " ");
    let plan = match plan.get(..6) {
        Some(start) if start.eq_ignore_ascii_case("claude") => plan[6..].trim(),
        _ => plan.trim(),
    };
    (!plan.is_empty()).then(|| format!("Claude {}", crate::capitalized(plan)))
}

/// How much of the plan's 5 hours and 7 days is used. None with an API key.
fn read_usage(output: &str) -> Vec<UsageWindow> {
    let Some(answer) = response(output, USAGE) else { return Vec::new() };
    if answer.get("rate_limits_available") == Some(&Value::Bool(false)) {
        return Vec::new();
    }
    let window = |name: &str, minutes: u64| {
        let window = answer.get("rate_limits")?.get(name)?;
        Some(UsageWindow {
            used_percent: window.get("utilization")?.as_f64()?.clamp(0., 100.),
            minutes: Some(minutes),
            resets_at: text_at(window, "/resets_at").and_then(crate::unix_seconds),
        })
    };
    [window("five_hour", 5 * 60), window("seven_day", 7 * 24 * 60)].into_iter().flatten().collect()
}

pub(crate) fn answer(launch: &Launch, turn: &mut Turn) -> Result<(), Error> {
    let args = turn_args(turn.model, &turn.system, Path::new(MANAGED_MCP).exists());
    let mut process = Process::start(launch, args)
        .map_err(|error| Error::Failed(format!("{NAME} could not start: {error}")))?;
    process.write_json(&json!({ "type": "user", "message": { "role": "user", "content": turn.prompt } }));
    let mut told = false;
    loop {
        // Thinking writes lines too, so a long silence means it is stuck.
        let line = match process.next(Some(Instant::now() + turn.patience), turn.cancel)? {
            Some(Event::Line(line)) => line,
            Some(Event::TooLong) => {
                return Err(Error::Failed(format!("{NAME} returned an oversized response.")));
            }
            Some(Event::Gone(status)) => return Err(process.why_gone(NAME, status)),
            None => {
                let message = format!("{NAME} stopped responding. Try again, or check it in a terminal.");
                return Err(Error::Failed(message));
            }
        };
        let Some(line) = json_object(&line).map(Value::Object) else { continue };
        match text_at(&line, "/type") {
            Some("stream_event") => {
                let is_text = text_at(&line, "/event/type") == Some("content_block_delta")
                    && text_at(&line, "/event/delta/type") == Some("text_delta");
                let text = line.pointer("/event/delta/text").and_then(Value::as_str);
                if let Some(text) = text.filter(|_| is_text) {
                    told = true;
                    (turn.on_text)(text);
                }
            }
            // No tool is offered, so whatever it asks for is turned down.
            Some("control_request") => {
                if let Some(id) = text_at(&line, "/request_id") {
                    let error = "HackDesk does not allow tools.";
                    let response = json!({ "subtype": "error", "request_id": id, "error": error });
                    process.write_json(&json!({ "type": "control_response", "response": response }));
                }
            }
            Some("result") => {
                let failed = line.get("is_error") == Some(&Value::Bool(true))
                    || text_at(&line, "/subtype") != Some("success");
                if failed {
                    return Err(Error::Failed(why_failed(&line)));
                }
                if let Some(whole) = line.get("result").and_then(Value::as_str).filter(|_| !told) {
                    (turn.on_text)(whole);
                }
                process.finish();
                return Ok(());
            }
            _ => {}
        }
    }
}

fn why_failed(result: &Value) -> String {
    if let Some(reason) = text_at(result, "/result") {
        return reason.into();
    }
    let errors: Vec<&str> = result
        .get("errors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if errors.is_empty() { format!("{NAME} could not finish the response.") } else { errors.join("\n") }
}

#[cfg(test)]
mod tests {
    use super::*;

    // "turns off every tool, hook, skill and MCP server for a text turn"
    #[test]
    fn everything_but_text_is_off() {
        let args = turn_args(Some("haiku"), "Be brief.", false);
        for pair in [
            ["--tools", ""],
            ["--disallowedTools", "*"],
            ["--max-turns", "1"],
            ["--mcp-config", r#"{"mcpServers":{}}"#],
            ["--settings", r#"{"disableAllHooks":true}"#],
            ["--model", "haiku"],
            ["--system-prompt", "Be brief."],
        ] {
            assert!(args.windows(2).any(|w| w == pair), "{pair:?}");
        }
        for flag in
            ["--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands", "--no-chrome"]
        {
            assert!(args.contains(&flag), "{flag}");
        }
        assert!(!args.contains(&"--bare"));
        // A company's list stands, and Claude Code does not take another beside it.
        assert!(!turn_args(None, "", true).contains(&"--mcp-config"));
    }

    // "takes the versioned name from the description an API-key sign-in sends"
    #[test]
    fn a_model_has_its_whole_name() {
        let model =
            json!({ "value": "sonnet", "displayName": "Sonnet", "description": "Sonnet 5.5 · Efficient" });
        assert_eq!(label(&model), Some("Sonnet 5.5"));
        assert_eq!(label(&json!({ "displayName": "Sonnet", "description": "Efficient" })), Some("Sonnet"));
    }

    #[test]
    fn a_plan_has_one_name_in_every_version() {
        for tier in ["max", "claude_max", "Claude Max"] {
            assert_eq!(plan(&json!({ "subscriptionType": tier })).as_deref(), Some("Claude Max"));
        }
        assert_eq!(plan(&json!({ "apiProvider": "bedrock" })).as_deref(), Some("bedrock"));
        assert_eq!(plan(&json!({ "apiProvider": "firstParty" })), None);
    }
}
