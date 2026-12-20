//! Bounded OSC 7501 observation. Screen bytes remain owned by Ghostty.
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
    Engine,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Done,
    Blocked,
    Error,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub state: State,
    pub app: Option<String>,
    pub kind: Option<String>,
    pub progress: Option<u8>,
    pub title: Option<String>,
    pub message: Option<String>,
    pub source: &'static str,
}

impl Record {
    /// Hooks retain their launch/conversation validation and input authority.
    pub fn from_activity(
        activity: crate::codex::Activity,
        provider: crate::codex::Provider,
    ) -> Option<Self> {
        use crate::codex::{Activity, Provider};
        let (state, kind) = match activity {
            Activity::Starting | Activity::Working => (State::Working, None),
            Activity::Idle => (State::Idle, None),
            Activity::Question => (State::Blocked, Some("question".into())),
            Activity::Approval => (State::Blocked, Some("permission".into())),
            Activity::Stopped => return None,
        };
        Some(Self {
            id: String::new(),
            state,
            app: Some(
                match provider {
                    Provider::Claude => "claude-code",
                    Provider::Codex => "codex",
                    Provider::OpenCode => "opencode",
                }
                .into(),
            ),
            kind,
            progress: None,
            title: None,
            message: None,
            source: "hooks",
        })
    }
}

fn segment(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

// Decode only the protocol's small, single-line UTF-8 fields, including unpadded
// standard base64. Invalid text discards the entire report before any mutation.
fn text(value: &str, encoded_limit: usize, limit: usize) -> Option<String> {
    if value.len() > encoded_limit {
        return None;
    }
    let decoder = if value.ends_with('=') {
        &STANDARD
    } else {
        &STANDARD_NO_PAD
    };
    let bytes = decoder.decode(value).ok()?;
    if bytes.len() > limit {
        return None;
    }
    let decoded = String::from_utf8(bytes).ok()?;
    (!decoded.chars().any(char::is_control)).then_some(decoded)
}

fn parse(payload: &[u8]) -> Option<(String, Option<Record>)> {
    let payload = std::str::from_utf8(payload).ok()?.strip_prefix("7501;")?;
    let mut fields = BTreeMap::new();
    for pair in payload.split(':') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.len() > 16 {
            return None;
        }
        // A malformed explicit id must never fall back to the root record,
        // even when its value would otherwise be a skipped malformed pair.
        if key == "id"
            && (value.len() > 128 || value.split('/').count() > 8 || !value.split('/').all(segment))
        {
            return None;
        }
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_lowercase())
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(&b))
        {
            continue;
        }
        // Limits apply even to a superseded duplicate field.
        match key {
            "app" if value.len() > 32 => return None,
            "id" if value.len() > 128 => return None,
            "msg" => {
                text(value, 2732, 2048)?;
            }
            "title" => {
                text(value, 256, 192)?;
            }
            _ => {}
        }
        fields.insert(key, value);
    }
    let id = fields.get("id").copied().unwrap_or("");
    if fields.contains_key("id")
        && (id.is_empty() || id.split('/').count() > 8 || !id.split('/').all(segment))
    {
        return None;
    }
    let state = match *fields.get("state")? {
        "clear" => return Some((id.into(), None)),
        "idle" => State::Idle,
        "working" => State::Working,
        "done" => State::Done,
        "blocked" => State::Blocked,
        "error" => State::Error,
        _ => return None,
    };
    let kind = fields
        .get("kind")
        .filter(|v| state == State::Blocked && matches!(**v, "permission" | "question" | "auth"))
        .map(|v| v.to_string());
    let progress = fields
        .get("progress")
        .filter(|_| matches!(state, State::Working | State::Blocked))
        .and_then(|v| {
            (!v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                .then(|| v.parse::<u8>().ok())
                .flatten()
        })
        .filter(|v| *v <= 100);
    Some((
        id.into(),
        Some(Record {
            id: id.into(),
            state,
            kind,
            progress,
            app: fields
                .get("app")
                .filter(|v| segment(v))
                .map(|v| v.to_string()),
            title: fields
                .get("title")
                .map_or(Some(None), |v| text(v, 256, 192).map(Some))?,
            message: fields
                .get("msg")
                .map_or(Some(None), |v| text(v, 2732, 2048).map(Some))?,
            source: "osc",
        }),
    ))
}

#[derive(Default)]
pub struct Status {
    records: BTreeMap<String, (u64, Record)>,
    revision: u64,
    /// Counts record state changes, including ones superseded within one read.
    pub transitions: u64,
    pub unread: u32,
    focused: bool,
    parser: Parser,
}
impl Status {
    pub fn records(&self) -> Vec<Record> {
        self.records
            .values()
            .map(|(_, record)| {
                let mut record = record.clone();
                let mut parent = record.id.as_str();
                while record.app.is_none() && !parent.is_empty() {
                    parent = parent.rsplit_once('/').map_or("", |(parent, _)| parent);
                    record.app = self
                        .records
                        .get(parent)
                        .and_then(|(_, record)| record.app.clone());
                }
                record
            })
            .collect()
    }
    pub fn focus(&mut self, focused: bool) {
        self.focused = focused;
        if focused {
            self.unread = 0;
        }
    }
    pub fn exit(&mut self) -> bool {
        let old = self.records.len();
        self.records
            .retain(|_, (_, record)| matches!(record.state, State::Done | State::Error));
        if self.records.len() != old {
            self.revision = self.revision.wrapping_add(1);
            self.transitions = self.transitions.wrapping_add(1);
        }
        self.records.len() != old
    }
    fn report(&mut self, payload: &[u8]) {
        let Some((id, report)) = parse(payload) else {
            return;
        };
        if let Some(report) = report {
            if self.records.get(&id).is_some_and(|(_, old)| *old == report) {
                return;
            }
            let attention_changed = self.records.get(&id).is_none_or(|(_, old)| {
                old.state != report.state
                    || old.kind != report.kind
                    || old.message != report.message
                    || old.title != report.title
                    || old.app != report.app
            });
            if self
                .records
                .get(&id)
                .is_none_or(|(_, old)| old.state != report.state)
            {
                self.transitions = self.transitions.wrapping_add(1);
            }
            if !self.focused
                && attention_changed
                && matches!(report.state, State::Done | State::Error | State::Blocked)
            {
                self.unread = self.unread.saturating_add(1);
            }
            if self.records.len() >= 64 && !self.records.contains_key(&id) {
                if let Some(oldest) = self
                    .records
                    .iter()
                    .min_by_key(|(_, (revision, _))| revision)
                    .map(|(id, _)| id.clone())
                {
                    self.records.remove(&oldest);
                }
            }
            self.revision = self.revision.wrapping_add(1);
            self.records.insert(id, (self.revision, report));
        } else {
            let old = self.records.len();
            self.records.retain(|key, _| {
                !(id.is_empty()
                    || key == &id
                    || key
                        .strip_prefix(&id)
                        .is_some_and(|tail| tail.starts_with('/')))
            });
            if self.records.len() != old {
                self.revision = self.revision.wrapping_add(1);
                self.transitions = self.transitions.wrapping_add(1);
            }
        }
    }
    /// Observe live bytes only. Return at most one fixed capability reply per
    /// read; ordinary output and all engine parsing remain untouched.
    pub fn feed(&mut self, bytes: &[u8]) -> (bool, Option<Vec<u8>>) {
        let before = self.revision;
        let mut reply = None;
        for &byte in bytes {
            match self.parser.mode {
                Mode::Ground => {
                    if byte == 27 {
                        self.parser.mode = Mode::Escape;
                    }
                }
                Mode::Escape => {
                    self.parser.mode = match byte {
                        b']' => {
                            self.parser.payload.clear();
                            self.parser.overflow = false;
                            Mode::Osc
                        }
                        b'P' | b'X' | b'^' | b'_' => Mode::String,
                        b'c' => {
                            self.records.clear();
                            self.revision = self.revision.wrapping_add(1);
                            self.transitions = self.transitions.wrapping_add(1);
                            Mode::Ground
                        }
                        27 => Mode::Escape,
                        _ => Mode::Ground,
                    };
                }
                Mode::String | Mode::StringEscape => {
                    self.parser.mode = if byte == 24
                        || byte == 26
                        || (self.parser.mode == Mode::StringEscape && byte == b'\\')
                    {
                        Mode::Ground
                    } else if byte == 27 {
                        Mode::StringEscape
                    } else {
                        Mode::String
                    };
                }
                Mode::Osc | Mode::OscEscape => {
                    let end = byte == 7 || (self.parser.mode == Mode::OscEscape && byte == b'\\');
                    if end {
                        if !self.parser.overflow {
                            if self.parser.mode == Mode::OscEscape {
                                self.parser.payload.pop();
                            }
                            let payload = std::mem::take(&mut self.parser.payload);
                            if payload == b"7501;?" {
                                reply = Some(if byte == 7 {
                                    b"\x1b]7501;?\x07".to_vec()
                                } else {
                                    b"\x1b]7501;?\x1b\\".to_vec()
                                });
                            } else if payload == b"133;A" || payload.starts_with(b"133;A;") {
                                self.exit();
                            } else {
                                self.report(&payload);
                            }
                        }
                        self.parser.mode = Mode::Ground;
                    } else if byte == 24 || byte == 26 {
                        self.parser.payload.clear();
                        self.parser.mode = Mode::Ground;
                    } else {
                        // Includes OSC introducer and longest terminator in cap.
                        if self.parser.payload.len() >= 4092 {
                            self.parser.overflow = true;
                            self.parser.payload.clear();
                        }
                        if !self.parser.overflow {
                            self.parser.payload.push(byte);
                        }
                        self.parser.mode = if byte == 27 {
                            Mode::OscEscape
                        } else {
                            Mode::Osc
                        };
                    }
                }
            }
        }
        (before != self.revision, reply)
    }
}
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Mode {
    #[default]
    Ground,
    Escape,
    Osc,
    OscEscape,
    String,
    StringEscape,
}
#[derive(Default)]
struct Parser {
    mode: Mode,
    payload: Vec<u8>,
    overflow: bool,
}

#[cfg(test)]
mod tests;
