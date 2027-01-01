//! Asks stand-ins for the command line tools, as the app asks the real ones. Ported from the tests
//! of HackDesk's `plugins/hackdesk.ai`, named in each comment.

use hackdesk_ai::{Assistant, Cancel, Error, Phase, Question, Service, Status};
use hackdesk_settings::{Ai, AiProvider};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Fake {
    provider: AiProvider,
    service: Service,
    settings: Ai,
    home: TempDir,
}

/// A computer with only this provider's tool, which is on.
fn with(provider: AiProvider, how: Value) -> Fake {
    with_env(provider, how, &[])
}

fn with_env(provider: AiProvider, how: Value, env: &[(&str, &str)]) -> Fake {
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    symlink(env!("CARGO_BIN_EXE_fake-ai-cli"), bin.join(provider.id())).unwrap();
    fs::write(bin.join("fake.json"), how.to_string()).unwrap();
    let usual = [("HOME", home.path().to_str().unwrap()), ("PATH", "/usr/bin:/bin")];
    let env = usual.iter().chain(env).map(|(key, value)| (key.into(), value.into())).collect();
    // Only the crash itself may end the wait for one that crashed.
    let patience = Duration::from_secs(if how["mode"] == "orphan" { 15 } else { 1 });
    let service = Service::new("1.2.3", home.path().join("ai")).in_environment(env, patience);
    let mut settings = Ai::default();
    settings.providers[provider].enabled = true;
    Fake { provider, service, settings, home }
}

impl Fake {
    fn path(&self, name: &str) -> PathBuf {
        self.home.path().join(".local/bin").join(name)
    }

    fn lines(&self, name: &str) -> Vec<Value> {
        let text = fs::read_to_string(self.path(name)).unwrap_or_default();
        text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// What the tool was told of `method`, in a protocol with methods.
    fn told(&self, method: &str) -> Option<Value> {
        self.lines("received.ndjson").into_iter().find(|m| m["method"] == method).map(|m| m["params"].clone())
    }

    fn check(&self) -> Status {
        self.service.check(&self.settings, self.provider)
    }

    fn ask_with(&self, cancel: &Cancel) -> (Result<String, Error>, Vec<String>) {
        let question = Question {
            provider: self.provider,
            instructions: "Be brief.".into(),
            prompt: "Say hello".into(),
        };
        let mut parts = Vec::new();
        let answer =
            self.service.ask(&self.settings, &question, cancel, &mut |text| parts.push(text.to_owned()));
        (answer, parts)
    }

    fn ask(&self) -> Result<String, Error> {
        self.ask_with(&Cancel::default()).0
    }

    fn failure(&self) -> String {
        self.ask().unwrap_err().to_string()
    }

    /// Cancels once the tool was asked, and returns what comes of it.
    fn cancel_midway(&self, asked: impl Fn(&Value) -> bool + Sync) -> Error {
        let cancel = Cancel::default();
        thread::scope(|scope| {
            scope.spawn(|| {
                wait_until(|| self.lines("received.ndjson").iter().any(&asked));
                cancel.cancel();
            });
            self.ask_with(&cancel).0.unwrap_err()
        })
    }
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "nothing happened");
        thread::sleep(Duration::from_millis(5));
    }
}

// "locates a provider that is off without running it" and "probes an enabled provider inside a
// private workspace"
#[test]
fn a_tool_runs_only_once_it_is_on() {
    let mut fake = with(AiProvider::Claude, json!({}));
    fake.settings = Ai::default();
    let off = fake.check();
    assert_eq!((off.phase, off.command), (Phase::Off, Some(fake.path("claude"))));
    assert!(fake.lines("args.ndjson").is_empty());
    assert_eq!(fake.failure(), "Turn on Claude in Settings › AI before using it.");

    let missing = fake.service.check(&fake.settings, AiProvider::Codex);
    assert_eq!(missing.phase, Phase::NotInstalled);
    assert_eq!(missing.message.unwrap(), "The codex command was not found on this computer.");

    fake.settings.providers[AiProvider::Claude].enabled = true;
    assert_eq!(fake.check().phase, Phase::Ready);
    let folder = fake.home.path().join("ai/claude/workspace");
    assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::read_dir(folder).unwrap().count(), 0);
}

// "probes version, sign-in and models without sending a prompt"
#[test]
fn claude_says_its_version_plan_models_and_usage() {
    let fake = with(AiProvider::Claude, json!({}));
    let status = fake.check();
    assert_eq!((status.phase, status.version.as_deref()), (Phase::Ready, Some("2.1.0")));
    assert_eq!(status.plan.as_deref(), Some("Claude Max"));
    let models: Vec<_> = status.models.iter().map(|m| (m.id.as_str(), m.is_default)).collect();
    assert_eq!(models, [("opus", true), ("haiku", false)]);
    let usage: Vec<_> = status.usage.iter().map(|w| (w.used_percent, w.minutes, w.resets_at)).collect();
    assert_eq!(usage, [(74., Some(300), Some(1_792_268_400)), (46., Some(10_080), Some(1_792_677_600))]);
    assert!(fake.lines("received.ndjson").iter().all(|message| message["type"] == "control_request"));

    let signed_out = with(AiProvider::Claude, json!({ "signedOut": true })).check();
    assert_eq!(signed_out.phase, Phase::SignInRequired);
}

// "streams text deltas and resolves on a successful result"
#[test]
fn claude_answers_as_it_writes() {
    let mut fake = with(AiProvider::Claude, json!({}));
    fake.settings.providers[AiProvider::Claude].model = Some("haiku".into());
    let (answer, parts) = fake.ask_with(&Cancel::default());
    assert_eq!((answer.as_deref(), parts), (Ok("Hello"), vec!["Hel".into(), "lo".into()]));
    let args = &fake.lines("args.ndjson")[0];
    let after = |flag: &str| {
        let args = args.as_array().unwrap();
        args[args.iter().position(|arg| arg == flag).unwrap() + 1].clone()
    };
    assert_eq!(after("--model"), "haiku");
    // "tells the model to use no tools, whatever else it is told"
    let system = after("--system-prompt");
    assert!(system.as_str().unwrap().starts_with("Be brief. Do not use tools, read files"), "{system}");
    assert_eq!(fake.lines("received.ndjson")[0]["message"]["content"], "Say hello");
}

// "rejects with the CLI explanation when the result is an error", "declines a tool permission request
// instead of leaving the CLI waiting" and "fails a turn whose CLI stops printing anything"
#[test]
fn claude_says_why_it_has_no_answer() {
    let claude = |mode| with(AiProvider::Claude, json!({ "mode": mode }));
    assert_eq!(claude("error").failure(), "Not logged in");
    assert_eq!(claude("ask").ask().as_deref(), Ok("answered:error"));
    assert_eq!(
        claude("hang").failure(),
        "Claude Code stopped responding. Try again, or check it in a terminal."
    );
}

// The tool's own child may hold its output open after it crashed.
#[test]
fn a_crash_is_noticed_although_a_child_lives_on() {
    for provider in [AiProvider::Claude, AiProvider::Codex] {
        let fake = with(provider, json!({ "mode": "orphan" }));
        assert_eq!(fake.failure(), "crashed mid-turn");
        let orphan = fs::read_to_string(fake.path("orphan")).unwrap();
        std::process::Command::new("kill").arg(orphan).status().unwrap();
    }
}

// "stops the CLI when the turn is cancelled"
#[test]
fn cancelling_stops_the_tool() {
    let claude = with(AiProvider::Claude, json!({ "mode": "hang" }));
    assert_eq!(claude.cancel_midway(|message| message["type"] == "user"), Error::Cancelled);

    let agent = with(AiProvider::OpenCode, json!({ "mode": "hang" }));
    assert_eq!(agent.cancel_midway(|message| message["method"] == "session/prompt"), Error::Cancelled);
    wait_until(|| agent.told("session/cancel").is_some() && agent.told("session/delete").is_some());
}

// "can run Claude without an exported API key so the claude.ai sign-in is used" and "names an
// exported API key as the plan when the account has none"
#[test]
fn a_key_in_the_environment_can_be_left_out() {
    let mut fake =
        with_env(AiProvider::Claude, json!({ "noAccount": true }), &[("ANTHROPIC_API_KEY", "key-for-test")]);
    let status = fake.check();
    assert!(status.api_key_in_environment && status.usage.is_empty());
    assert_eq!(status.plan.as_deref(), Some("API key (ANTHROPIC_API_KEY)"));
    fake.settings.providers[AiProvider::Claude].ignore_api_key = true;
    let status = fake.check();
    assert_eq!((status.api_key_in_environment, status.plan), (true, None));
}

// "reports plan, visible models and usage from the signed-in account"
#[test]
fn codex_says_its_plan_models_and_usage() {
    let fake = with(AiProvider::Codex, json!({}));
    let status = fake.check();
    assert_eq!((status.phase, status.version.as_deref()), (Phase::Ready, Some("0.200.0")));
    assert_eq!(status.plan.as_deref(), Some("ChatGPT Plus"));
    assert_eq!(status.models.iter().map(|m| m.label.as_str()).collect::<Vec<_>>(), ["GPT Test"]);
    assert_eq!(status.usage[0].resets_at, Some(2_000_000_000));

    let signed_out = with(AiProvider::Codex, json!({ "signedOut": true })).check();
    assert_eq!(signed_out.phase, Phase::SignInRequired);
    // "refuses to start when a user MCP server cannot be switched off"
    let refused = with(AiProvider::Codex, json!({ "mcp": [{ "name": "a.b" }] })).check();
    assert!(refused.message.unwrap().starts_with("Your Codex MCP server \"a.b\" cannot be switched off"));
}

// "streams a read-only, ephemeral turn and declines command approvals"
#[test]
fn codex_answers_without_tools_and_stays_for_the_next_answer() {
    let fake = with(AiProvider::Codex, json!({}));
    fake.service.prepare(&fake.settings, fake.provider);
    let (answer, parts) = fake.ask_with(&Cancel::default());
    assert_eq!((answer.as_deref(), parts), (Ok("Bonjour"), vec!["Bon".into(), "jour".into()]));
    let thread = fake.told("thread/start").unwrap();
    assert_eq!((&thread["sandbox"], &thread["ephemeral"]), (&json!("read-only"), &json!(true)));
    assert_eq!(fake.told("turn/start").unwrap()["sandboxPolicy"]["networkAccess"], false);
    let approval = fake.lines("received.ndjson").into_iter().find(|m| m["id"] == "srv-1").unwrap();
    assert_eq!(approval["result"]["decision"], "cancel");

    assert_eq!(fake.ask().as_deref(), Ok("Bonjour"));
    let starts =
        fake.lines("args.ndjson").iter().filter(|args| args.to_string().contains("app-server")).count();
    assert_eq!(starts, 1, "one server for all of them");

    // "stops a provider process when the provider is switched off"
    fake.service.stop_unused(&Ai::default());
    assert_eq!(fake.ask().as_deref(), Ok("Bonjour"));
    let starts =
        fake.lines("args.ndjson").iter().filter(|args| args.to_string().contains("app-server")).count();
    assert_eq!(starts, 2, "it was stopped");
}

// "rejects with the turn error when Codex does not complete"
#[test]
fn codex_says_why_it_has_no_answer() {
    assert_eq!(with(AiProvider::Codex, json!({ "mode": "limit" })).failure(), "Usage limit reached");
    let fake = with(AiProvider::Codex, json!({ "mode": "hang" }));
    assert_eq!(fake.cancel_midway(|message| message["method"] == "turn/start"), Error::Cancelled);
}

// "reports the version and the models from every group"
#[test]
fn an_agent_says_its_version_and_models() {
    let agent = |how| with(AiProvider::OpenCode, how).check();
    let status = agent(json!({}));
    assert_eq!((status.phase, status.version.as_deref()), (Phase::Ready, Some("2.6.7")));
    let models: Vec<_> = status.models.iter().map(|m| (m.label.as_str(), m.is_default)).collect();
    assert_eq!(models, [("A / One", true), ("B / Two", false)]);

    // "asks for a sign-in when the agent needs one"
    let signed_out = agent(json!({ "signedOut": true }));
    assert_eq!(signed_out.phase, Phase::SignInRequired);
    assert!(signed_out.message.unwrap().contains("`opencode auth login`"));
    // "refuses an agent that speaks another protocol version"
    assert!(agent(json!({ "protocol": 2 })).message.unwrap().contains("does not support"));
}

// "streams only the answer, offers no tools, and deletes the session" and "switches to the chosen
// model first"
#[test]
fn an_agent_answers_and_forgets_the_question() {
    let mut fake = with(AiProvider::OpenCode, json!({}));
    fake.settings.providers[AiProvider::OpenCode].model = Some("b/two".into());
    let (answer, parts) = fake.ask_with(&Cancel::default());
    assert_eq!((answer.as_deref(), parts), (Ok("Hello"), vec!["Hel".into(), "lo".into()]));
    assert_eq!(fake.told("initialize").unwrap()["clientCapabilities"], json!({}));
    assert_eq!(fake.told("session/new").unwrap()["mcpServers"], json!([]));
    let model = fake.told("session/set_config_option").unwrap();
    assert_eq!((&model["configId"], &model["value"]), (&json!("model"), &json!("b/two")));
    // Without a way to take instructions, they go before the question.
    let prompt = fake.told("session/prompt").unwrap()["prompt"][0]["text"].clone();
    let prompt = prompt.as_str().unwrap();
    assert!(prompt.starts_with("Be brief. Do not") && prompt.ends_with("\n\nSay hello"), "{prompt}");
    wait_until(|| fake.told("session/delete").is_some());
    assert!(fake.told("session/cancel").is_none());

    let fake = with(AiProvider::OpenCode, json!({ "systemPrompt": { "mode": { "override": {} } } }));
    fake.ask().unwrap();
    assert_eq!(fake.told("session/new").unwrap()["systemPrompt"]["mode"], "override");
    assert_eq!(fake.told("session/prompt").unwrap()["prompt"][0]["text"], "Say hello");
}

// "fails a turn that used a tool instead of returning what was said around it", "declines what the
// agent asks permission for", "sends nothing to an agent that kept its tools" and "gives up on an
// agent that stops responding"
#[test]
fn an_agent_with_tools_gets_no_answer_through() {
    let agent = |how| with(AiProvider::OpenCode, how);
    let used = "OpenCode tried to use a tool, so HackDesk discarded its answer. Try again.";
    assert_eq!(agent(json!({ "mode": "tool" })).failure(), used);
    let asking = agent(json!({ "mode": "ask" }));
    assert_eq!(asking.failure(), used);
    wait_until(|| asking.lines("received.ndjson").iter().any(|m| m["id"] == "ask-1"));
    let told = asking.lines("received.ndjson").into_iter().find(|m| m["id"] == "ask-1").unwrap();
    assert_eq!(told["result"]["outcome"]["optionId"], "no");

    let keeps = agent(json!({ "keepsTools": true }));
    assert!(keeps.failure().starts_with("HackDesk could not turn off OpenCode's tools."));
    assert!(keeps.told("session/prompt").is_none());

    let failures = [
        ("error", "Usage limit reached"),
        ("crash", "crashed mid-turn"),
        ("silent", "OpenCode returned no answer. Try again."),
        ("hang", "OpenCode stopped responding. Try again, or check it in a terminal."),
    ];
    for (mode, why) in failures {
        assert_eq!(agent(json!({ "mode": mode })).failure(), why);
    }
    let long = agent(json!({ "stopReason": "max_tokens" })).failure();
    assert_eq!(long, "OpenCode stopped before the answer was complete because it reached its length limit.");
}
