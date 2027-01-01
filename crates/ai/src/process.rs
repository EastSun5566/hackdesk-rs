//! Runs command line tools: one that answers and ends ([`run`]), or one to talk to line by line
//! ([`Process`]).
//!
//! Reading, writing and waiting each block, so each has its own thread. What they find comes
//! together in one channel of [`Event`]s, which the thread that asked reads.

use crate::{Cancel, Error};
use serde_json::{Map, Value};
use shared_child::{SharedChild, unix::SharedChildExt};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStderr, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long a process has to end after it is asked to, before it is killed.
const KILL_AFTER: Duration = Duration::from_secs(2);
/// How long a tool that has answered may take to end by itself.
const LEAVE_AFTER: Duration = Duration::from_secs(3);
/// How long output may keep coming after a process ended. Something it started may hold its pipes open.
const DRAIN: Duration = Duration::from_secs(1);
/// A longer line ends the conversation instead of filling the memory.
const MAX_LINE: usize = 8 * 1024 * 1024;
const MAX_OUTPUT: usize = 2 * 1024 * 1024;
/// The end of what a tool prints as errors is where it says why it stopped.
const MAX_ERRORS: usize = 16 * 1024;
/// How often a wait looks whether the user cancelled.
const LOOK: Duration = Duration::from_millis(50);

/// How to start a tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    /// A private, empty folder: never the user's notes or home.
    pub folder: PathBuf,
}

impl Launch {
    pub fn var(&self, name: &str) -> Option<&OsStr> {
        self.env.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_os_str())
    }

    pub fn set_var(&mut self, name: &str, value: impl Into<OsString>) {
        self.remove_var(name);
        self.env.push((name.into(), value.into()));
    }

    pub fn remove_var(&mut self, name: &str) {
        self.env.retain(|(key, _)| key != name);
    }
}

pub(crate) enum Event {
    Line(String),
    /// A line was too long to read.
    TooLong,
    /// It ended, with this status. Nothing comes after it.
    Gone(Option<i32>),
}

/// A running tool. Dropping it stops the tool.
pub(crate) struct Process {
    child: Arc<SharedChild>,
    /// `None` once its input is closed.
    input: Option<Sender<Vec<u8>>>,
    events: Receiver<Event>,
    errors: Arc<Mutex<Vec<u8>>>,
    /// It did what it was asked, so it may end by itself.
    done: bool,
}

impl Process {
    pub fn start<A: AsRef<OsStr>>(
        launch: &Launch,
        args: impl IntoIterator<Item = A>,
    ) -> std::io::Result<Self> {
        let mut command = Command::new(&launch.program);
        command.args(args).env_clear().envs(launch.env.iter().cloned()).current_dir(&launch.folder);
        Self::spawn(&mut command)
    }

    fn spawn(command: &mut Command) -> std::io::Result<Self> {
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = Arc::new(SharedChild::spawn(command)?);
        let (events, receiver) = mpsc::channel();
        let errors = Arc::new(Mutex::new(Vec::new()));
        // Closed once both outputs are read to their end.
        let (reading, read) = mpsc::channel::<()>();

        let mut stdin = child.take_stdin().expect("its input is a pipe");
        let (input, lines) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            // A tool that ended without reading everything is no failure: `Gone` tells why.
            while let Ok(line) = lines.recv()
                && stdin.write_all(&line).and_then(|()| stdin.flush()).is_ok()
            {}
        });
        let stdout = child.take_stdout().expect("its output is a pipe");
        thread::spawn({
            let (events, reading) = (events.clone(), reading.clone());
            move || {
                read_lines(stdout, &events);
                drop(reading);
            }
        });
        let stderr = child.take_stderr().expect("its errors are a pipe");
        thread::spawn({
            let errors = errors.clone();
            move || {
                read_errors(stderr, &errors);
                drop(reading);
            }
        });
        thread::spawn({
            let child = child.clone();
            move || {
                let status = child.wait().ok().and_then(|status| status.code());
                let _ = read.recv_timeout(DRAIN);
                let _ = events.send(Event::Gone(status));
            }
        });
        Ok(Self { child, input: Some(input), events: receiver, errors, done: false })
    }

    pub fn write(&self, text: impl Into<Vec<u8>>) {
        if let Some(input) = &self.input {
            let _ = input.send(text.into());
        }
    }

    pub fn write_json(&self, value: &Value) {
        self.write(format!("{value}\n"));
    }

    pub fn close_input(&mut self) {
        self.input = None;
    }

    pub fn is_gone(&self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    /// It did what it was asked. Dropping it now gives it a moment to end by itself.
    pub fn finish(&mut self) {
        self.done = true;
    }

    /// Waits for what happens next, `None` if nothing does before `until`.
    pub fn next(&self, until: Option<Instant>, cancel: &Cancel) -> Result<Option<Event>, Error> {
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let left = until.map(|until| until.saturating_duration_since(Instant::now()));
            match self.events.recv_timeout(left.map_or(LOOK, |left| left.min(LOOK))) {
                Ok(event) => return Ok(Some(event)),
                Err(RecvTimeoutError::Disconnected) => return Ok(Some(Event::Gone(None))),
                Err(RecvTimeoutError::Timeout) if left.is_some_and(|left| left <= LOOK) => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// The end of what it printed as errors.
    pub fn errors(&self) -> String {
        clean(&String::from_utf8_lossy(&self.errors.lock().unwrap()))
    }

    /// Why it ended, in its own words if it said any.
    pub fn why_gone(&self, name: &str, status: Option<i32>) -> Error {
        let errors = self.errors();
        if !errors.is_empty() {
            return Error::Failed(errors);
        }
        let status = status.map_or("unknown".into(), |status| status.to_string());
        Error::Failed(format!("{name} exited with status {status}."))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.input = None;
        if self.is_gone() {
            return;
        }
        let (child, done) = (self.child.clone(), self.done);
        thread::spawn(move || {
            if done {
                let _ = child.wait_timeout(LEAVE_AFTER);
            }
            // Neither does anything to a process that ended.
            let _ = child.send_signal(libc::SIGTERM);
            if let Ok(None) = child.wait_timeout(KILL_AFTER) {
                let _ = child.kill();
            }
        });
    }
}

fn read_lines(stdout: ChildStdout, events: &Sender<Event>) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        match reader.by_ref().take(MAX_LINE as u64 + 1).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line.len() > MAX_LINE => {
                let _ = events.send(Event::TooLong);
                return;
            }
            Ok(_) => {
                let line = String::from_utf8_lossy(&line);
                let line = line.trim();
                if !line.is_empty() && events.send(Event::Line(line.into())).is_err() {
                    return;
                }
            }
        }
    }
}

fn read_errors(mut stderr: ChildStderr, errors: &Mutex<Vec<u8>>) {
    let mut chunk = [0; 4096];
    while let Ok(read @ 1..) = stderr.read(&mut chunk) {
        let mut errors = errors.lock().unwrap();
        errors.extend_from_slice(&chunk[..read]);
        let extra = errors.len().saturating_sub(MAX_ERRORS);
        errors.drain(..extra);
    }
}

/// What a tool that answers and ends said.
#[derive(Debug, Default)]
pub(crate) struct Output {
    /// `None` if it did not start or was stopped.
    pub status: Option<i32>,
    pub text: String,
    pub errors: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.status == Some(0)
    }
}

/// Runs a tool that answers `input` and ends, and stops it after `limit`.
pub(crate) fn run<A: AsRef<OsStr>>(
    launch: &Launch,
    args: impl IntoIterator<Item = A>,
    input: &str,
    limit: Duration,
    cancel: &Cancel,
) -> Output {
    match Process::start(launch, args) {
        Ok(process) => collect(process, input, limit, cancel),
        Err(error) => Output { errors: error.to_string(), ..Output::default() },
    }
}

fn collect(mut process: Process, input: &str, limit: Duration, cancel: &Cancel) -> Output {
    process.write(input);
    process.close_input();
    let until = Instant::now() + limit;
    let mut output = Output::default();
    while let Ok(Some(event)) = process.next(Some(until), cancel) {
        match event {
            Event::Line(line) if output.text.len() + line.len() < MAX_OUTPUT => {
                output.text.push_str(&line);
                output.text.push('\n');
            }
            Event::Line(_) | Event::TooLong => break,
            Event::Gone(status) => {
                output.status = status;
                break;
            }
        }
    }
    output.errors = process.errors();
    output
}

/// Runs a command in the user's shell as a terminal would start it, and returns what it prints.
pub(crate) fn run_login_shell(shell: &OsStr, env: &[(OsString, OsString)], script: &str) -> Option<String> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(shell);
    command.args(["-ilc", script]).env_clear().envs(env.iter().cloned());
    // An interactive shell takes over the terminal HackDesk was started from, unless it has none.
    // SAFETY: `setsid` only makes a system call, which is allowed between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let process = Process::spawn(&mut command).ok()?;
    // A shell that complains still prints what it was asked for.
    Some(collect(process, "", Duration::from_secs(5), &Cancel::default()).text)
}

/// Without the codes that colour text in a terminal.
pub(crate) fn clean(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("\u{1b}[") {
        plain.push_str(&rest[..at]);
        let code = &rest[at + 2..];
        let end = code.find(|c: char| !c.is_ascii_digit() && !matches!(c, ';' | '?'));
        rest = match end {
            Some(end) if code[end..].starts_with(|c: char| c.is_ascii_alphabetic()) => &code[end + 1..],
            Some(end) => &code[end..],
            None => "",
        };
    }
    plain.push_str(rest);
    plain.trim().to_owned()
}

/// The first thing in `text` that looks like a version.
pub(crate) fn version(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|word| word.trim_start_matches('v').trim_matches(|c| matches!(c, '(' | ')' | ',')))
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))
        .map(str::to_owned)
}

pub(crate) fn json_object(line: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str(line) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

/// The text at `pointer`, if there is any.
pub(crate) fn text_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer)?.as_str().map(str::trim).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_left_out_of_messages() {
        assert_eq!(clean("\u{1b}[31;1mNot\u{1b}[0m signed in\n"), "Not signed in");
        assert_eq!(clean("plain \u{1b}["), "plain");
    }

    #[test]
    fn a_version_is_found_among_other_words() {
        assert_eq!(version("2.1.0 (Claude Code)").as_deref(), Some("2.1.0"));
        assert_eq!(version("codex-cli 0.200.0-beta.1\n").as_deref(), Some("0.200.0-beta.1"));
        assert_eq!(version("no version"), None);
    }
}
