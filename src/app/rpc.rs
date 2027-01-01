//! The rho protocol, as pure functions.
//!
//! rho speaks JSON-RPC 2.0, one object per line, on stdin/stdout. This
//! module is the whole contract with it, and it knows no process: a
//! line in ([`parse_line`]), a request out ([`RequestKind::line`]). The
//! floor writes the lines and reads the answers; the app never sees a
//! pipe.
//!
//! What is on the wire:
//!
//! - **Notifications** (no `id`) carry the agent stream: `ready`,
//!   `agent/start`, `message/delta`, `tool/call`, `approval/request`,
//!   `usage`, `agent/end`...
//! - **Requests** (with `id`) are the app's: `getState`, `listModels`...
//!   The response echoes the `id`; the app remembers which kind each
//!   `id` was (the [`Pending`] map, which it owns) so the answer can
//!   be routed back to the kind that asked.
//! - **Fires** are notifications the app SENDS (`prompt`, `abort`,
//!   `approvalResponse`): no `id`, and their outcome is the stream of
//!   notifications that follows, not a response object.
//!
//! Two rules lifted from rho-egui, because they were bugs there:
//! `is_error` is snake_case on the wire and a failed tool must never
//! read as a success; and a `-32601` on `getHistory` is an old rho,
//! and the user should be told that rather than shown a method-not-found.
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use std::collections::HashMap;

/// Everything the app sends, by kind. The kind is what the app reasons
/// about; [`RequestKind::line`] is what goes on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestKind {
    // ── Fires: no id; the stream that follows is the answer ──────────
    /// Send the user's message. `steer` queues it for the current run
    /// instead of starting one.
    Prompt {
        message: String,
        steer: bool,
    },
    /// Stop the running turn.
    Abort,
    /// Answer an `approval/request`. `message` is the redirect text.
    ApprovalResponse {
        approved: bool,
        message: Option<String>,
    },
    // ── Requests: id'd; a response (or error) comes back ──────────────
    GetState,
    GetHistory {
        generation: u64,
        cursor: Option<String>,
    },
    GetSessionStats,
    ListModels,
    ListProviders,
    ListSessions,
    SetModel {
        model: String,
    },
    ResumeSession {
        path: String,
    },
    /// Import a JSONL archive as a NEW local copy for this project. The
    /// whole archive travels as one string; rho owns parsing and the store.
    /// Advertised by `getState.features.sessionTransfer` - an older rho
    /// answers "method not found", so the app asks before offering.
    ImportSession {
        jsonl: String,
    },
    /// Export the active session as its native JSONL. No params: the
    /// active session is the one, and rho returns the whole file. Advertised
    /// by `getState.features.sessionExport`.
    ExportSession,
    ListTools,
    Compact,
    Clear,
    NewSession,
    Fork,
    ListBranches {
        generation: u64,
        open_manager: bool,
    },
    SwitchBranch {
        cursor_id: String,
    },
    NameBranch {
        cursor_id: String,
        name: String,
    },
}

impl RequestKind {
    /// The method name and params object for this kind.
    pub fn wire(&self) -> (&'static str, Value) {
        match self {
            Self::Prompt { message, steer } => {
                ("prompt", json!({ "message": message, "steer": steer }))
            }
            Self::Abort => ("abort", json!({})),
            Self::ApprovalResponse { approved, message } => (
                "approvalResponse",
                match message {
                    Some(m) => json!({ "approved": approved, "message": m }),
                    None => json!({ "approved": approved }),
                },
            ),
            Self::GetState => ("getState", json!({})),
            Self::GetHistory { .. } => ("getHistory", json!({})),
            Self::GetSessionStats => ("getSessionStats", json!({})),
            Self::ListModels => ("listModels", json!({})),
            Self::ListProviders => ("listProviders", json!({})),
            Self::ListSessions => ("listSessions", json!({})),
            Self::SetModel { model } => ("setModel", json!({ "model": model })),
            Self::ResumeSession { path } => ("resumeSession", json!({ "path": path })),
            Self::ImportSession { jsonl } => ("importSession", json!({ "jsonl": jsonl })),
            Self::ExportSession => ("exportSession", json!({})),
            Self::ListTools => ("listTools", json!({})),
            Self::Compact => ("compact", json!({})),
            Self::Clear => ("clear", json!({})),
            Self::NewSession => ("newSession", json!({})),
            Self::Fork => ("fork", json!({})),
            Self::ListBranches { .. } => ("listBranches", json!({})),
            Self::SwitchBranch { cursor_id } => ("switchBranch", json!({ "cursorId": cursor_id })),
            Self::NameBranch { cursor_id, name } => {
                ("nameBranch", json!({ "cursorId": cursor_id, "name": name }))
            }
        }
    }

    /// The method name, for messages.
    pub fn name(&self) -> &'static str {
        self.wire().0
    }

    /// Whether an answer object will come back, and so whether this
    /// needs an `id` and a `Pending` entry. Always: rho answers every
    /// request with a result - `prompt`, `abort` and `approvalResponse`
    /// included (`success_response(&id, EmptyResult {})` in rho's
    /// rpc.rs). Kept as a method because the routing asks the question.
    pub fn expects_response(&self) -> bool {
        true
    }

    /// The exact line the floor writes, with the `id` the app assigned,
    /// so the answer can be routed.
    pub fn line(&self, id: u64) -> String {
        let (method, params) = self.wire();
        json!({ "jsonrpc": "2.0", "method": method, "params": params, "id": id }).to_string()
    }
}

/// A request the app has decided to send: the kind (for the tests and
/// the logs), the id (for routing the answer) and the exact line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub kind: RequestKind,
    pub id: u64,
    /// The JSON-RPC line, without the newline.
    pub line: String,
}

/// The requests in flight, by id: what the app uses to route an answer.
pub type Pending = HashMap<u64, RequestKind>;

/// How rho left, when it left on its own: the exit code (None if it could
/// not be reaped) and the last lines of its stderr - the only place a
/// child that dies before saying anything can explain itself.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Exit {
    pub code: Option<i32>,
    pub stderr_tail: Vec<String>,
}

/// What one stdout line was - or how rho left.
#[derive(Debug, Clone, PartialEq)]
pub enum RhoEvent {
    Ready,
    AgentStart,
    AgentEnd {
        reply: String,
        duration_ms: u64,
    },
    AgentError {
        error: String,
    },
    MessageDelta {
        delta: String,
    },
    ReasoningDelta {
        delta: String,
    },
    StateChange {
        state: String,
    },
    ToolCall {
        name: String,
        arguments: String,
    },
    ToolResult {
        name: String,
        is_error: bool,
        output: String,
    },
    ToolDenied {
        name: String,
    },
    ApprovalRequest {
        tool: String,
        arguments: String,
        risk: String,
    },
    Usage {
        input_tokens: u64,
        output_tokens: u64,
        cached_tokens: u64,
        cost: f64,
        context_used: u64,
        context_window: u64,
        utilization: u8,
    },
    /// An answer to one of our requests: the kind that asked, and the result.
    Response {
        kind: RequestKind,
        result: Value,
    },
    /// Our request was refused. For an old rho on `getHistory`, the words
    /// are ours, not rho's (see the module note).
    RequestError {
        kind: RequestKind,
        error: String,
    },
    /// A method we do not know. Not an error for the user: the protocol
    /// grew and this client is older, or rho emits something we do not
    /// use. Surfaced so the app can count it rather than lose it silently.
    UnknownMethod {
        method: String,
    },
    /// rho's stdout closed: it exited, or was never started. Never parsed
    /// from a line - the floor raises it when the reader thread sees EOF -
    /// but it is an event like the rest, so the state machine has ONE
    /// front door for everything that comes from rho.
    /// rho's stdout closed. `exit` is filled in by the floor's reaper; a
    /// plain `Closed` (no facts) reads as a clean exit.
    Closed {
        exit: Exit,
    },
}

/// Parse one stdout line into an event, routing answers through `pending`.
///
/// An answer's `id` is removed from `pending` - it has been answered. An
/// answer whose `id` is not in `pending` is dropped (`None`): it was
/// never asked for, and there is no kind to attach it to. A line that is
/// not a JSON object is dropped the same way.
pub fn parse_line(line: &str, pending: &mut Pending) -> Option<RhoEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    if let Some(id) = v.get("id").and_then(Value::as_u64) {
        let kind = pending.remove(&id)?;
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let error = if matches!(kind, RequestKind::GetHistory { .. })
                && err.get("code") == Some(&json!(-32601))
            {
                "This rho version does not support getHistory. Update the rho executable.".into()
            } else {
                parse_response_error(&v)
            };
            return Some(RhoEvent::RequestError { kind, error });
        }
        let result = v.get("result").cloned().unwrap_or(Value::Null);
        return Some(RhoEvent::Response { kind, result });
    }
    parse_notification(&v)
}

/// Parse a JSON-RPC notification (a line with a `method` field, no `id`).
pub fn parse_notification(v: &Value) -> Option<RhoEvent> {
    let method = v.get("method")?.as_str()?;
    let p = v.get("params");
    Some(match method {
        "ready" => RhoEvent::Ready,
        "agent/start" => RhoEvent::AgentStart,
        "agent/end" => RhoEvent::AgentEnd {
            reply: jstr(p, "reply"),
            duration_ms: ju64(p, "durationMs"),
        },
        "agent/error" => RhoEvent::AgentError {
            error: jstr(p, "error"),
        },
        "message/delta" => RhoEvent::MessageDelta {
            delta: jstr(p, "delta"),
        },
        "reasoning/delta" => RhoEvent::ReasoningDelta {
            delta: jstr(p, "delta"),
        },
        "state/change" => RhoEvent::StateChange {
            state: jstr(p, "state"),
        },
        "tool/call" => RhoEvent::ToolCall {
            name: jstr(p, "name"),
            arguments: jstr(p, "arguments"),
        },
        "tool/result" => RhoEvent::ToolResult {
            name: jstr(p, "name"),
            // rho sends this key snake_case: `ToolResultParams` carries an
            // explicit `#[serde(rename = "is_error")]` that overrides the
            // struct-level `rename_all = "camelCase"`. Accept either so we
            // survive a rho that drops the override, but never silently
            // read a failed tool as a success.
            is_error: jbool_any(p, &["is_error", "isError"]),
            output: jstr(p, "output"),
        },
        "tool/denied" => RhoEvent::ToolDenied {
            name: jstr(p, "name"),
        },
        "approval/request" => RhoEvent::ApprovalRequest {
            tool: jstr(p, "tool"),
            arguments: jstr(p, "arguments"),
            risk: jstr(p, "risk"),
        },
        "usage" => {
            let u = p.and_then(|p| p.get("usage"));
            let c = p.and_then(|p| p.get("context"));
            RhoEvent::Usage {
                input_tokens: ju64(u, "inputTokens"),
                output_tokens: ju64(u, "outputTokens"),
                cached_tokens: ju64(u, "cachedTokens"),
                cost: jf64(u, "cost"),
                context_used: ju64(c, "estimatedUsed"),
                context_window: ju64(c, "contextWindow"),
                utilization: ju64(c, "utilizationPercent").min(255) as u8,
            }
        }
        // Unknown, but a method: an event, so nothing is lost silently.
        other => RhoEvent::UnknownMethod {
            method: other.to_owned(),
        },
    })
}

/// The `error.message` from a JSON-RPC error response object.
fn parse_response_error(v: &Value) -> String {
    v.get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("request failed")
        .to_owned()
}

// -- JSON readers: a missing key reads as the type's zero, never a panic --

fn jstr(v: Option<&Value>, key: &str) -> String {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}
fn ju64(v: Option<&Value>, key: &str) -> u64 {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}
fn jf64(v: Option<&Value>, key: &str) -> f64 {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}
/// A boolean that may be spelled under any of several keys, in order:
/// the first key PRESENT wins, even if false.
fn jbool_any(v: Option<&Value>, keys: &[&str]) -> bool {
    keys.iter()
        .find_map(|k| v.and_then(|v| v.get(*k)).and_then(Value::as_bool))
        .unwrap_or(false)
}

#[cfg(test)]
// Tests unwrap and assert by name: that is what tests are for.
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A notification line, parsed with no requests in flight.
    fn parse(line: &str) -> Option<RhoEvent> {
        parse_line(line, &mut Pending::default())
    }

    // -- Notifications: ported from rho-egui's protocol tests ---------

    #[test]
    fn ready() {
        assert_eq!(
            parse(r#"{"method":"ready","params":{}}"#),
            Some(RhoEvent::Ready)
        );
    }

    #[test]
    fn agent_start() {
        assert_eq!(
            parse(r#"{"method":"agent/start","params":{}}"#),
            Some(RhoEvent::AgentStart)
        );
    }

    #[test]
    fn agent_end() {
        assert_eq!(
            parse(r#"{"method":"agent/end","params":{"reply":"hi","durationMs":3200}}"#),
            Some(RhoEvent::AgentEnd {
                reply: "hi".into(),
                duration_ms: 3200
            })
        );
    }

    #[test]
    fn agent_error() {
        assert_eq!(
            parse(r#"{"method":"agent/error","params":{"error":"boom"}}"#),
            Some(RhoEvent::AgentError {
                error: "boom".into()
            })
        );
    }

    #[test]
    fn message_delta() {
        assert_eq!(
            parse(r#"{"method":"message/delta","params":{"delta":"world"}}"#),
            Some(RhoEvent::MessageDelta {
                delta: "world".into()
            })
        );
    }

    #[test]
    fn reasoning_delta() {
        assert_eq!(
            parse(r#"{"method":"reasoning/delta","params":{"delta":"thinking"}}"#),
            Some(RhoEvent::ReasoningDelta {
                delta: "thinking".into()
            })
        );
    }

    #[test]
    fn state_change() {
        assert_eq!(
            parse(r#"{"method":"state/change","params":{"state":"running"}}"#),
            Some(RhoEvent::StateChange {
                state: "running".into()
            })
        );
    }

    #[test]
    fn tool_call() {
        assert_eq!(
            parse(r#"{"method":"tool/call","params":{"name":"read_file","arguments":"{}"}}"#),
            Some(RhoEvent::ToolCall {
                name: "read_file".into(),
                arguments: "{}".into()
            })
        );
    }

    #[test]
    fn tool_result_success() {
        assert_eq!(
            parse(
                r#"{"method":"tool/result","params":{"name":"r","is_error":false,"output":"ok"}}"#
            ),
            Some(RhoEvent::ToolResult {
                name: "r".into(),
                is_error: false,
                output: "ok".into()
            })
        );
    }

    /// Regression: rho's `ToolResultParams::is_error` is renamed to the
    /// snake_case `is_error` on the wire, so a failed tool used to parse
    /// as a success and render green.
    #[test]
    fn tool_result_error_snake_case() {
        assert!(matches!(
            parse(
                r#"{"method":"tool/result","params":{"name":"r","is_error":true,"output":"boom"}}"#
            ),
            Some(RhoEvent::ToolResult { is_error: true, .. })
        ));
    }

    /// Tolerated fallback if rho ever drops the serde override.
    #[test]
    fn tool_result_error_camel_case_fallback() {
        assert!(matches!(
            parse(
                r#"{"method":"tool/result","params":{"name":"r","isError":true,"output":"boom"}}"#
            ),
            Some(RhoEvent::ToolResult { is_error: true, .. })
        ));
    }

    /// An explicit `false` must win over the presence of a sibling alias,
    /// so `{"is_error":false,"isError":true}` reads as success (primary first).
    #[test]
    fn tool_result_error_prefers_primary_key() {
        assert!(matches!(
            parse(
                r#"{"method":"tool/result","params":{"name":"r","is_error":false,"isError":true,"output":"ok"}}"#
            ),
            Some(RhoEvent::ToolResult {
                is_error: false,
                ..
            })
        ));
    }

    #[test]
    fn tool_denied() {
        assert_eq!(
            parse(r#"{"method":"tool/denied","params":{"name":"bash"}}"#),
            Some(RhoEvent::ToolDenied {
                name: "bash".into()
            })
        );
    }

    #[test]
    fn approval_request() {
        assert_eq!(
            parse(
                r#"{"method":"approval/request","params":{"tool":"t","arguments":"a","risk":"low"}}"#
            ),
            Some(RhoEvent::ApprovalRequest {
                tool: "t".into(),
                arguments: "a".into(),
                risk: "low".into()
            })
        );
    }

    #[test]
    fn usage() {
        let line = r#"{"method":"usage","params":{"usage":{"inputTokens":1000,"outputTokens":500,"cachedTokens":200,"cost":0.0042},"context":{"estimatedUsed":8000,"contextWindow":200000,"utilizationPercent":4}}}"#;
        assert_eq!(
            parse(line),
            Some(RhoEvent::Usage {
                input_tokens: 1000,
                output_tokens: 500,
                cached_tokens: 200,
                cost: 0.0042,
                context_used: 8000,
                context_window: 200_000,
                utilization: 4,
            })
        );
    }

    #[test]
    fn usage_clamps_utilization_to_a_u8() {
        let line =
            r#"{"method":"usage","params":{"usage":{},"context":{"utilizationPercent":999}}}"#;
        assert!(matches!(
            parse(line),
            Some(RhoEvent::Usage {
                utilization: 255,
                ..
            })
        ));
    }

    /// rho-egui returned None for these. Here the method is kept, so the
    /// app can count what it does not understand instead of losing it.
    #[test]
    fn unknown_method_is_an_event_naming_the_method() {
        assert_eq!(
            parse(r#"{"method":"something/new","params":{}}"#),
            Some(RhoEvent::UnknownMethod {
                method: "something/new".into()
            })
        );
    }

    #[test]
    fn a_line_without_a_method_is_dropped() {
        assert_eq!(parse(r#"{"params":{}}"#), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(""), None);
    }

    // -- The request builder: the exact wire form, per kind ---------

    #[test]
    fn a_request_carries_an_id_and_the_jsonrpc_envelope() {
        let v: Value = serde_json::from_str(&RequestKind::ListModels.line(7)).unwrap();
        assert_eq!(
            v,
            json!({"jsonrpc":"2.0","method":"listModels","params":{},"id":7})
        );
    }

    #[test]
    fn a_prompt_round_trips_through_the_parser_to_its_kind() {
        // The half the e2e needs: the line goes out with an id, the
        // reply comes back with the same id, and the parser routes it to
        // Prompt - which is what tells the app the turn was accepted.
        let mut pending = Pending::new();
        let kind = RequestKind::Prompt {
            message: "hi".into(),
            steer: false,
        };
        let line = kind.line(999);
        assert_eq!(
            line,
            r#"{"id":999,"jsonrpc":"2.0","method":"prompt","params":{"message":"hi","steer":false}}"#
        );
        pending.insert(999, kind.clone());
        let reply = r#"{"jsonrpc":"2.0","id":999,"result":{}}"#;
        assert_eq!(
            parse_line(reply, &mut pending),
            Some(RhoEvent::Response {
                kind,
                result: json!({}),
            })
        );
        assert!(pending.is_empty(), "the reply consumed the pending entry");
    }

    #[test]
    fn every_request_carries_an_id_even_prompt_abort_and_approval() {
        // rho answers EVERY request with a result: `success_response(&id,
        // EmptyResult {})` for abort, approvalResponse and prompt alike
        // (rho/src/rpc.rs). There are no "fires". I had these three as
        // id-less notifications from phase 2 - and a test asserting it -
        // until the first end-to-end run against a process that READS
        // the wire (fake-rho) showed prompt going out without an id and
        // being ignored, correctly.
        let kinds = [
            RequestKind::Prompt {
                message: "say hello".into(),
                steer: false,
            },
            RequestKind::Abort,
            RequestKind::ApprovalResponse {
                approved: true,
                message: None,
            },
            RequestKind::GetState,
        ];
        for k in &kinds {
            assert!(k.expects_response(), "{} answers", k.name());
            let line = k.line(7);
            let v: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(v["id"], json!(7), "{line}");
        }
        // And the exact wire for the one that was wrong, since this is
        // the shape rho's own tests use (rho/src/rpc.rs:1677).
        assert_eq!(
            kinds[0].line(1),
            r#"{"id":1,"jsonrpc":"2.0","method":"prompt","params":{"message":"say hello","steer":false}}"#
        );
    }

    #[test]
    fn the_param_shapes_match_rho_egui() {
        let w = |k: &RequestKind| k.wire();
        assert_eq!(
            w(&RequestKind::SetModel {
                model: "openai/gpt".into()
            }),
            ("setModel", json!({"model":"openai/gpt"}))
        );
        assert_eq!(
            w(&RequestKind::ResumeSession {
                path: "c.jsonl".into()
            }),
            ("resumeSession", json!({"path":"c.jsonl"}))
        );
        assert_eq!(
            w(&RequestKind::SwitchBranch {
                cursor_id: "c1".into()
            }),
            ("switchBranch", json!({"cursorId":"c1"}))
        );
        assert_eq!(
            w(&RequestKind::NameBranch {
                cursor_id: "c1".into(),
                name: "alt".into()
            }),
            ("nameBranch", json!({"cursorId":"c1","name":"alt"}))
        );
        assert_eq!(
            w(&RequestKind::GetHistory {
                generation: 3,
                cursor: Some("x".into())
            }),
            ("getHistory", json!({}))
        );
        assert_eq!(
            w(&RequestKind::ListBranches {
                generation: 3,
                open_manager: true
            }),
            ("listBranches", json!({}))
        );
    }

    #[test]
    fn approval_response_omits_the_message_when_there_is_none() {
        assert_eq!(
            RequestKind::ApprovalResponse {
                approved: true,
                message: None
            }
            .wire()
            .1,
            json!({"approved":true})
        );
        assert_eq!(
            RequestKind::ApprovalResponse {
                approved: false,
                message: Some("do X instead".into())
            }
            .wire()
            .1,
            json!({"approved":false,"message":"do X instead"})
        );
    }

    // -- Routing answers through the pending map ---------------------

    #[test]
    fn a_response_is_routed_to_the_kind_that_asked_and_leaves_the_map() {
        let mut pending: Pending = [(1, RequestKind::GetState), (2, RequestKind::ListModels)]
            .into_iter()
            .collect();
        let ev = parse_line(
            r#"{"jsonrpc":"2.0","id":2,"result":[{"id":"m"}]}"#,
            &mut pending,
        );
        assert_eq!(
            ev,
            Some(RhoEvent::Response {
                kind: RequestKind::ListModels,
                result: json!([{"id":"m"}])
            })
        );
        assert_eq!(
            pending.len(),
            1,
            "an answered request is no longer in flight"
        );
        assert!(pending.contains_key(&1));
    }

    #[test]
    fn an_error_response_carries_the_message() {
        let mut pending: Pending = [(5, RequestKind::ListModels)].into_iter().collect();
        let ev = parse_line(
            r#"{"jsonrpc":"2.0","id":5,"error":{"code":-32000,"message":"no provider"}}"#,
            &mut pending,
        );
        assert_eq!(
            ev,
            Some(RhoEvent::RequestError {
                kind: RequestKind::ListModels,
                error: "no provider".into()
            })
        );
    }

    /// An old rho answers `getHistory` with method-not-found. The user is
    /// told what to DO, not shown a JSON-RPC code.
    #[test]
    fn method_not_found_on_get_history_says_update_rho() {
        let mut pending: Pending = [(
            9,
            RequestKind::GetHistory {
                generation: 0,
                cursor: None,
            },
        )]
        .into_iter()
        .collect();
        let ev = parse_line(
            r#"{"jsonrpc":"2.0","id":9,"error":{"code":-32601,"message":"Method not found"}}"#,
            &mut pending,
        );
        assert!(
            matches!(ev, Some(RhoEvent::RequestError { error, .. }) if error.contains("Update the rho executable"))
        );
    }

    #[test]
    fn an_error_on_any_other_kind_is_rho_own_words() {
        let mut pending: Pending = [(9, RequestKind::GetState)].into_iter().collect();
        let ev = parse_line(
            r#"{"jsonrpc":"2.0","id":9,"error":{"code":-32601,"message":"Method not found"}}"#,
            &mut pending,
        );
        assert_eq!(
            ev,
            Some(RhoEvent::RequestError {
                kind: RequestKind::GetState,
                error: "Method not found".into()
            })
        );
    }

    #[test]
    fn an_answer_to_an_unknown_id_is_dropped() {
        let mut pending = Pending::default();
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","id":42,"result":{}}"#, &mut pending),
            None
        );
    }

    #[test]
    fn a_null_error_is_a_success() {
        let mut pending: Pending = [(1, RequestKind::GetState)].into_iter().collect();
        let ev = parse_line(
            r#"{"jsonrpc":"2.0","id":1,"error":null,"result":{"state":"idle"}}"#,
            &mut pending,
        );
        assert!(matches!(ev, Some(RhoEvent::Response { .. })));
    }

    #[test]
    fn a_missing_result_reads_as_null_not_a_drop() {
        let mut pending: Pending = [(1, RequestKind::GetState)].into_iter().collect();
        let ev = parse_line(r#"{"jsonrpc":"2.0","id":1}"#, &mut pending);
        assert_eq!(
            ev,
            Some(RhoEvent::Response {
                kind: RequestKind::GetState,
                result: Value::Null
            })
        );
    }
}
