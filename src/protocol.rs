//! What travels between the hook and the daemon.
//!
//! Two shapes live here. [`HookInput`] is what Claude Code hands the hook on
//! stdin; [`Event`] is the much smaller thing we put on the socket. Zeo sends a
//! third, [`TaskOutcome`], when a background task it watches ends, and a
//! fourth, [`JailNotice`], when an agent's jail blocked a connection. kyomei
//! sends a fifth, [`AccountNotice`], when an account it holds needs a login.
//!
//! The gap between them is deliberate and is the privacy boundary of this
//! program: a hook payload can carry `last_assistant_message`, tool inputs and
//! transcript paths, any of which may hold a secret or personal data. None of
//! that is copied into an `Event`. Only identifiers, a project label, counters
//! and the notification text Claude itself wrote for display cross the socket.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Socket file name under `$XDG_RUNTIME_DIR`.
pub const SOCKET_NAME: &str = "zeo-systray.sock";

/// Set to `1` by Zeo in the environment of every agent server it starts, and
/// inherited from there by Claude Code and its hooks. The hook fires for every
/// Claude Code process on the machine -- a terminal, an editor plugin, a
/// script -- and only a session Zeo started has a thread Zeo can open.
pub const ZEO_THREAD_ENV: &str = "ZEO_THREAD";

/// The [`Event::client`] of a session Zeo started.
pub const ZEO_CLIENT: &str = "zeo";

/// The client a hook's environment marker names, if any.
pub fn client_from_marker(marker: Option<&str>) -> Option<String> {
    (marker == Some("1")).then(|| ZEO_CLIENT.to_string())
}

/// Path of the datagram socket the daemon listens on.
///
/// `$XDG_RUNTIME_DIR` is per-user and already mode 0700, which is why the
/// socket lives there rather than in `/tmp` — and why this returns `None`
/// instead of falling back somewhere world-readable.
pub fn socket_path() -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    if dir.is_empty() {
        return None;
    }
    Some(Path::new(&dir).join(SOCKET_NAME))
}

/// The hook events we care about. Anything else Claude Code emits is dropped
/// by the `notify` mode before it reaches the socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    SessionStart,
    Stop,
    StopFailure,
    PermissionRequest,
    Notification,
    SubagentStop,
    SessionEnd,
}

impl EventKind {
    /// Maps the hook's `hook_event_name` onto the subset we forward.
    pub fn from_hook_name(name: &str) -> Option<Self> {
        match name {
            "SessionStart" => Some(Self::SessionStart),
            "Stop" => Some(Self::Stop),
            "StopFailure" => Some(Self::StopFailure),
            "PermissionRequest" => Some(Self::PermissionRequest),
            "Notification" => Some(Self::Notification),
            "SubagentStop" => Some(Self::SubagentStop),
            "SessionEnd" => Some(Self::SessionEnd),
            _ => None,
        }
    }
}

/// A background task still in flight when the turn ended.
///
/// Claude Code reports these on `Stop` precisely so a hook can tell "the
/// session is done" from "the session is parked waiting on background work".
/// We keep the label, never the command line — a shell command is exactly the
/// kind of string that carries tokens.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundTask {
    pub kind: String,
    pub status: String,
}

/// One line on the socket.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub kind: EventKind,
    pub session_id: String,
    /// Working directory, kept because it is how the user recognises a
    /// session. It is a path, not content.
    pub cwd: String,
    /// Last path component of `cwd`, precomputed so the daemon does no
    /// string work in the tray callback.
    pub project: String,
    /// Session title when Claude Code supplies one (`SessionStart`).
    pub title: Option<String>,
    /// Subagent type, present only for subagent events.
    pub agent_type: Option<String>,
    /// Text Claude wrote *for display* (`Notification` only). This is the one
    /// free-text field that crosses the socket, and it exists because a
    /// notification with no text is useless.
    pub message: Option<String>,
    /// Background work still running when the turn ended.
    pub background: Vec<BackgroundTask>,
    /// Which program started the session: [`ZEO_CLIENT`], or `None` when
    /// nothing claimed it. Optional on the wire both ways, so a `notify` and a
    /// daemon from either side of the field still understand each other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// How a background task ended. A running task never produces a datagram, so
/// there is no `Running` here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Completed,
    Failed,
    Stopped,
    Interrupted,
}

impl Outcome {
    /// The word a person reads, matching the wire spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
            Self::Interrupted => "interrupted",
        }
    }
}

/// One background task that ended, as Zeo reports it.
///
/// Same privacy boundary as [`Event`]: identifiers, a path, a project label,
/// the thread title, a type label and a duration. A task's description,
/// summary and command line have no field here, so a sender that adds them
/// anyway has them dropped by serde at parse time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskOutcome {
    /// The discriminating field: neither `Event` nor `UsageReport` has it.
    pub task_outcome: Outcome,
    pub session_id: String,
    pub task_id: String,
    /// Working directory of the thread. A path, not content.
    pub cwd: String,
    /// Last path component of `cwd`.
    pub project: String,
    /// `None` for a thread that has no title yet.
    pub thread_title: Option<String>,
    /// `shell`, `subagent`, ...
    pub task_type: String,
    pub duration_ms: u64,
}

/// What a jail notice reports. One kind today; the enum keeps the wire word
/// checked, so an unknown kind is a datagram that does not parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JailNoticeKind {
    /// ai-jail's egress proxy refused connections to one host and port.
    Blocked,
}

/// A jail Zeo runs blocked something (Zeo 0.39.0, patch `0225`). Zeo groups the
/// blocked connections by host and minute and sends one of these per group.
///
/// Same privacy boundary as the others: a path, a project label, the host and
/// port the agent tried, a count and ai-jail's reason word. Never a URL path,
/// a header or a request body: ai-jail's egress log has none of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JailNotice {
    /// The discriminating field: no other shape has it.
    pub jail: JailNoticeKind,
    /// The thread's session, for the history row to open; empty when Zeo has
    /// no thread to name.
    pub session_id: String,
    pub cwd: String,
    pub project: String,
    pub host: String,
    pub port: u16,
    /// Connections refused in the group.
    pub count: u32,
    /// ai-jail's reason: `not-in-allowlist`, `forbidden-address-range`, ...
    pub reason: String,
}

/// Why kyomei says an account needs the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginReason {
    /// The refresh token was refused for good: only a fresh login brings the
    /// account back.
    Refused,
    /// Renewals keep failing for a reason that may pass (network, 5xx), and
    /// the access token has under half an hour left.
    RenewalFailing,
}

/// One account kyomei holds, as its notice names it: a slot number and an
/// optional alias. Never an e-mail, an account id or a token -- kyomei sends
/// none, and serde drops any extra field a sender adds anyway.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountNeedsLogin {
    pub number: u32,
    #[serde(default)]
    pub alias: Option<String>,
    /// `refused` or `renewal_failing`. Kept as the wire word rather than an
    /// enum so a reason kyomei adds later still delivers the notice instead of
    /// failing to parse; [`AccountNeedsLogin::reason`] reads it.
    #[serde(default)]
    pub reason: String,
}

impl AccountNeedsLogin {
    /// The reason, with anything unknown read as the stronger one: a notice
    /// that may mean "log in again" must not be shown as a passing problem.
    pub fn reason(&self) -> LoginReason {
        match self.reason.as_str() {
            "renewal_failing" => LoginReason::RenewalFailing,
            _ => LoginReason::Refused,
        }
    }
}

/// kyomei (the Claude credential keyring Zeo logs its jails in with) reports
/// that one of its accounts needs a login. It sends this only after a failed
/// renewal, at most once a day per account.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountNotice {
    /// The discriminating field: no other shape has it.
    pub account_needs_login: AccountNeedsLogin,
}

/// Everything the socket accepts. Untagged, so an `Event` datagram from a
/// `notify` built before usage or tasks existed still parses.
///
/// serde tries the variants in order and takes the first that parses, so
/// `Account`, `Jail` and `Task` come first, each claiming only a payload with
/// its own discriminating field (`account_needs_login`, `jail`, `task_outcome`). For `Task`: its required `task_outcome` is a field neither other
/// shape has, which means it can only claim a payload that carries it — even
/// one that also carries every field of an `Event`. Legacy `Event` and `Usage`
/// datagrams fall through to their own variant unchanged.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Datagram {
    Account(AccountNotice),
    Jail(JailNotice),
    Task(TaskOutcome),
    Event(Event),
    Usage(crate::usage::UsageReport),
}

/// The hook payload, narrowed to the fields we read.
///
/// Serde ignores unknown fields by default, which is what we want: Claude Code
/// adds fields to these payloads over time and an unknown one must never turn
/// into a failed notification.
#[derive(Debug, Deserialize)]
pub struct HookInput {
    pub hook_event_name: String,
    pub session_id: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub session_title: Option<String>,
    #[serde(default)]
    pub agent_type: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    /// `Notification` only: why Claude Code raised it (`permission_prompt`,
    /// `idle_prompt`, ...).
    #[serde(default)]
    pub notification_type: Option<String>,
    #[serde(default)]
    pub background_tasks: Vec<HookBackgroundTask>,
}

#[derive(Debug, Deserialize)]
pub struct HookBackgroundTask {
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub status: String,
}

impl HookInput {
    /// Narrows a hook payload into the event we are willing to forward.
    ///
    /// Returns `None` for events we do not act on, so the caller can exit
    /// without touching the socket at all.
    pub fn into_event(self) -> Option<Event> {
        let kind = EventKind::from_hook_name(&self.hook_event_name)?;
        // A permission prompt fires `PermissionRequest` *and* a `Notification`
        // saying the same thing. The former already raises the popup, so the
        // echo is dropped here rather than shown twice.
        if kind == EventKind::Notification
            && self.notification_type.as_deref() == Some("permission_prompt")
        {
            return None;
        }
        let project = Path::new(&self.cwd)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.cwd.clone());

        Some(Event {
            kind,
            session_id: self.session_id,
            cwd: self.cwd,
            project,
            title: self.session_title,
            agent_type: self.agent_type,
            // Only a Notification carries display text. Every other event
            // drops it, so a stray `message` field can never leak through.
            message: match kind {
                EventKind::Notification => self.message,
                _ => None,
            },
            background: self
                .background_tasks
                .into_iter()
                .map(|task| BackgroundTask {
                    kind: task.kind,
                    status: task.status,
                })
                .collect(),
            // The payload cannot say who started the session; the caller
            // reads that from the environment the hook inherited.
            client: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The privacy boundary, as a regression test. A hook payload carries
    /// fields that may hold secrets — `last_assistant_message` and a shell
    /// task's `command` are the two obvious ones. Neither has a home in
    /// `Event`, and this asserts it stays that way: the serialised datagram
    /// must not contain them.
    #[test]
    fn secrets_in_the_hook_payload_never_reach_the_socket() {
        let raw = r#"{
            "hook_event_name": "Stop",
            "session_id": "s1",
            "cwd": "/home/user/project",
            "transcript_path": "/home/user/.claude/projects/x.jsonl",
            "last_assistant_message": "TOKEN-sk-ant-do-not-leak",
            "background_tasks": [
                { "id": "t1", "type": "shell", "status": "running",
                  "command": "curl -H 'Authorization: Bearer LEAKME' https://x" }
            ]
        }"#;

        let input: HookInput = serde_json::from_str(raw).expect("payload parses");
        let event = input.into_event().expect("Stop is forwarded");
        let wire = serde_json::to_string(&event).expect("event serialises");

        assert!(!wire.contains("TOKEN-sk-ant-do-not-leak"));
        assert!(!wire.contains("LEAKME"));
        assert!(!wire.contains("curl"));
        assert!(!wire.contains("transcript_path"));
        // What it *does* carry: enough to name the session and count the work.
        assert!(wire.contains("/home/user/project"));
        assert_eq!(event.project, "project");
        assert_eq!(event.background.len(), 1);
        assert_eq!(event.background[0].kind, "shell");
    }

    /// Display text is allowed through for Notification only, because a
    /// notification with no text is useless. Every other event drops it.
    #[test]
    fn display_text_crosses_only_for_notification() {
        let with_message = |hook: &str| {
            let raw = format!(
                r#"{{"hook_event_name":"{hook}","session_id":"s","cwd":"/tmp/p","message":"hello"}}"#
            );
            serde_json::from_str::<HookInput>(&raw)
                .expect("parses")
                .into_event()
                .expect("forwarded")
                .message
        };

        assert_eq!(with_message("Notification").as_deref(), Some("hello"));
        assert_eq!(with_message("Stop"), None);
        assert_eq!(with_message("PermissionRequest"), None);
    }

    /// The `Notification` echo of a permission prompt is dropped, because
    /// `PermissionRequest` already notifies; other notifications still pass.
    #[test]
    fn permission_prompt_notification_is_not_forwarded() {
        let notification = |kind: &str| {
            let raw = format!(
                r#"{{"hook_event_name":"Notification","session_id":"s","cwd":"/tmp/p",
                     "message":"Claude needs your permission","notification_type":"{kind}"}}"#
            );
            serde_json::from_str::<HookInput>(&raw)
                .expect("parses")
                .into_event()
        };

        assert!(notification("permission_prompt").is_none());
        assert!(notification("idle_prompt").is_some());
    }

    /// Events we do not act on are dropped before the socket is touched.
    #[test]
    fn unknown_events_are_not_forwarded() {
        let raw = r#"{"hook_event_name":"PreToolUse","session_id":"s","cwd":"/tmp/p"}"#;
        let input: HookInput = serde_json::from_str(raw).expect("parses");
        assert!(input.into_event().is_none());
    }

    /// Both datagram shapes land on their own variant.
    #[test]
    fn datagrams_are_told_apart_by_shape() {
        let event = r#"{"kind":"Stop","session_id":"s","cwd":"/p","project":"p",
                        "title":null,"agent_type":null,"message":null,"background":[]}"#;
        let usage = r#"{"usage":[{"key":"five_hour","label":"5-hour",
                        "percent":12.0,"resets_at":1800000000}]}"#;
        assert!(matches!(
            serde_json::from_str::<Datagram>(event),
            Ok(Datagram::Event(_))
        ));
        assert!(matches!(
            serde_json::from_str::<Datagram>(usage),
            Ok(Datagram::Usage(_))
        ));
    }

    /// Claude Code adds fields to these payloads over time; an unknown one
    /// must never turn into a failed notification.
    #[test]
    fn unknown_fields_do_not_break_parsing() {
        let raw = r#"{"hook_event_name":"Stop","session_id":"s","cwd":"/tmp/p",
                      "some_field_invented_next_year": {"nested": true}}"#;
        let input: HookInput = serde_json::from_str(raw).expect("parses");
        assert!(input.into_event().is_some());
    }

    /// Story 050: only the exact marker Zeo sets names the client. Anything
    /// else -- unset, `0`, empty -- leaves the session unclaimed.
    #[test]
    fn the_zeo_thread_marker_names_the_client() {
        assert_eq!(client_from_marker(Some("1")).as_deref(), Some(ZEO_CLIENT));
        assert_eq!(client_from_marker(None), None);
        assert_eq!(client_from_marker(Some("0")), None);
        assert_eq!(client_from_marker(Some("")), None);
    }

    /// A `notify` built before story 050 sends no `client`, and a session
    /// nobody claimed sends none either: the field is left off the wire, and
    /// a datagram without it still parses.
    #[test]
    fn an_event_without_a_client_omits_the_field_and_still_parses() {
        let raw = r#"{"hook_event_name":"Stop","session_id":"s","cwd":"/tmp/p"}"#;
        let event = serde_json::from_str::<HookInput>(raw)
            .expect("parses")
            .into_event()
            .expect("Stop is forwarded");
        assert_eq!(event.client, None);
        let wire = serde_json::to_string(&event).expect("event serialises");
        assert!(!wire.contains("client"), "wire: {wire}");

        let legacy = r#"{"kind":"Stop","session_id":"s","cwd":"/p","project":"p",
                         "title":null,"agent_type":null,"message":null,"background":[]}"#;
        let Ok(Datagram::Event(parsed)) = serde_json::from_str::<Datagram>(legacy) else {
            panic!("a legacy event datagram must still parse as an event");
        };
        assert_eq!(parsed.client, None);
    }

    /// A Zeo session's datagram carries its client and survives the round trip.
    #[test]
    fn a_zeo_event_carries_its_client_on_the_wire() {
        let raw = r#"{"hook_event_name":"Stop","session_id":"s","cwd":"/tmp/p"}"#;
        let mut event = serde_json::from_str::<HookInput>(raw)
            .expect("parses")
            .into_event()
            .expect("Stop is forwarded");
        event.client = client_from_marker(Some("1"));
        let wire = serde_json::to_string(&event).expect("event serialises");
        assert!(wire.contains(r#""client":"zeo""#), "wire: {wire}");

        let Ok(Datagram::Event(parsed)) = serde_json::from_str::<Datagram>(&wire) else {
            panic!("a Zeo event datagram must parse as an event");
        };
        assert_eq!(parsed.client.as_deref(), Some(ZEO_CLIENT));
    }

    include!("protocol_task_tests.rs");
    include!("protocol_jail_tests.rs");
    include!("protocol_account_tests.rs");
}
