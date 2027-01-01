//! JSON-RPC over the input and output of a tool, one message on each line. Codex and the agents of
//! the Agent Client Protocol both talk this way.

use crate::process::{Event, Process, json_object, text_at};
use crate::{Cancel, Error};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub(crate) struct Peer {
    process: Process,
    /// What the user calls the tool.
    name: &'static str,
    /// Whether each message says that it is JSON-RPC 2.0. Codex leaves that out.
    versioned: bool,
    last_id: u64,
}

pub(crate) enum Message {
    /// The answer to our request with this number.
    Answer(u64, Result<Value, Value>),
    /// It asks something of us.
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notice {
        method: String,
        params: Value,
    },
}

/// Why a request has no answer.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// The tool said no, with a JSON-RPC error.
    Error(Value),
    Broken(Error),
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Self::Broken(error)
    }
}

impl Peer {
    pub fn new(process: Process, name: &'static str, versioned: bool) -> Self {
        Self { process, name, versioned, last_id: 0 }
    }

    pub fn is_gone(&self) -> bool {
        self.process.is_gone()
    }

    /// It did what it was asked. Dropping it now gives it a moment to end by itself.
    pub fn finish(&mut self) {
        self.process.finish();
    }

    fn send(&self, mut message: Value) {
        if self.versioned {
            message["jsonrpc"] = "2.0".into();
        }
        self.process.write_json(&message);
    }

    pub fn notify(&self, method: &str, params: Value) {
        self.send(json!({ "method": method, "params": params }));
    }

    /// Asks for something, and returns the number of the request.
    pub fn ask(&mut self, method: &str, params: Value) -> u64 {
        self.last_id += 1;
        self.send(json!({ "id": self.last_id, "method": method, "params": params }));
        self.last_id
    }

    pub fn answer(&self, id: &Value, result: Result<Value, Value>) {
        match result {
            Ok(result) => self.send(json!({ "id": id, "result": result })),
            Err(error) => self.send(json!({ "id": id, "error": error })),
        }
    }

    /// Waits for the next message, `None` if there is none before `until`.
    pub fn next(&self, until: Option<Instant>, cancel: &Cancel) -> Result<Option<Message>, Error> {
        loop {
            let line = match self.process.next(until, cancel)? {
                None => return Ok(None),
                Some(Event::Line(line)) => line,
                Some(Event::TooLong) => {
                    return Err(Error::Failed(format!("{} returned an oversized message.", self.name)));
                }
                Some(Event::Gone(status)) => return Err(self.process.why_gone(self.name, status)),
            };
            let Some(mut message) = json_object(&line) else { continue };
            let params = message.remove("params").unwrap_or(Value::Null);
            let id = message.remove("id").filter(|id| !id.is_null());
            let method = message.get("method").and_then(Value::as_str).map(str::to_owned);
            return Ok(Some(match (method, id) {
                (Some(method), Some(id)) => Message::Request { id, method, params },
                (Some(method), None) => Message::Notice { method, params },
                (None, Some(id)) => {
                    let Some(id) = id.as_u64() else { continue };
                    let result = match message.remove("error") {
                        Some(error) if !error.is_null() => Err(error),
                        _ => Ok(message.remove("result").unwrap_or(Value::Null)),
                    };
                    Message::Answer(id, result)
                }
                (None, None) => continue,
            }));
        }
    }

    /// Asks for something and waits for the answer. Everything else that comes meanwhile goes to
    /// `other`.
    pub fn request(
        &mut self,
        method: &str,
        params: Value,
        limit: Duration,
        cancel: &Cancel,
        other: &mut dyn FnMut(&Peer, Message) -> Result<(), Error>,
    ) -> Result<Value, Refusal> {
        let asked = self.ask(method, params);
        let until = Instant::now() + limit;
        loop {
            match self.next(Some(until), cancel)? {
                None => {
                    return Err(Error::Failed(format!("{} did not respond in time.", self.name)).into());
                }
                Some(Message::Answer(id, result)) if id == asked => return result.map_err(Refusal::Error),
                Some(message) => other(self, message)?,
            }
        }
    }
}

/// What a JSON-RPC error says.
pub(crate) fn message_of(error: &Value) -> Option<&str> {
    text_at(error, "/message")
}
