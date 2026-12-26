//! A scripted rho: the protocol's shape, none of its brains.
//!
//! `Replier` is pure - a line in, zero or more lines out - and is what
//! the tests drive. `main` is the loop around it: read a line from
//! stdin, write every reply to stdout. Deterministic by construction, so
//! an e2e can assert on the exact transcript a prompt produces.
//!
//! What it answers, and what it volunteers:
//!
//!   on start        -> `ready`
//!   getState        -> model, provider, cwd
//!   listModels      -> two models, one current
//!   getSessionStats -> a priced, complete expenditure
//!   listBranches    -> one active branch
//!   listProviders   -> two: `mock` (active, external, reachable) and `offline`
//!   listSessions    -> two sessions, newest first as rho sends them
//!   listTools       -> one tool, with a schema
//!   getHistory      -> empty
//!   prompt          -> the scripted turn: agent/start, reasoning, a
//!                      tool call and its result, the answer, agent/end
//!   prompt "approve"-> the approval turn: agent/start, then an
//!                      approval/request - and a PAUSE until answered
//!                      (a [`Replier`] remembers it); approvalResponse
//!                      then gets tool/result and agent/end
//!
//! The shapes are rho's own (`rho-protocol/src/types.rs`): `tool/call` is
//! {name, arguments}, tool/result is {name, is_error, output} - paired
//! by NAME, which is how both rho-egui and rho-win32 match them.
//!   approvalResponse-> acknowledged by silence (the turn was scripted)
//!   anything else   -> an empty result
#![forbid(unsafe_code)]

use serde_json::{Value, json};

/// The scripted turn a `prompt` produces, as the lines rho would send.
pub const TURN: &[&str] = &[
    r#"{"jsonrpc":"2.0","method":"agent/start","params":{}}"#,
    r#"{"jsonrpc":"2.0","method":"reasoning/delta","params":{"delta":"Let me look."}}"#,
    r#"{"jsonrpc":"2.0","method":"tool/call","params":{"name":"read_file","arguments":"{\"path\":\"src/lib.rs\"}"}}"#,
    r#"{"jsonrpc":"2.0","method":"tool/result","params":{"name":"read_file","output":"pub fn hi() {}","is_error":false}}"#,
    r#"{"jsonrpc":"2.0","method":"message/delta","params":{"delta":"The function "}}"#,
    r#"{"jsonrpc":"2.0","method":"message/delta","params":{"delta":"is empty."}}"#,
    r#"{"jsonrpc":"2.0","method":"agent/end","params":{"reply":"The function is empty.","durationMs":1200}}"#,
];

/// What rho says first, unprompted.
pub const READY: &str = r#"{"jsonrpc":"2.0","method":"ready","params":{}}"#;

/// The lines of the approval turn's first half: the start, and the
/// request that pauses it.
pub const APPROVAL_ASK: &[&str] = &[
    r#"{"jsonrpc":"2.0","method":"agent/start","params":{}}"#,
    r#"{"jsonrpc":"2.0","method":"approval/request","params":{"tool":"bash","arguments":"{\"cmd\":\"rm -rf build\"}","risk":"high"}}"#,
];

/// The second half, once answered: the tool ran, the turn ended.
pub const APPROVAL_RESUME: &[&str] = &[
    r#"{"jsonrpc":"2.0","method":"tool/result","params":{"name":"bash","output":"removed","is_error":false}}"#,
    r#"{"jsonrpc":"2.0","method":"agent/end","params":{"reply":"Removed the build directory.","durationMs":800}}"#,
];

/// What the fake remembers between lines: whether a turn is paused at
/// an approval. Stateless for every other method.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Replier {
    paused_at_approval: bool,
}

/// Answer one request line, with the state an approval turn needs.
/// `None` for a line that is not a request.
pub fn reply_with(state: &mut Replier, line: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v.get("id")?.as_u64()?;
    let method = v.get("method")?.as_str()?.to_owned();
    let msg = v
        .get("params")
        .and_then(|p| p.get("message"))
        .and_then(Value::as_str);
    let asks_approval = method == "prompt" && msg.map(|m| m.contains("approve")).unwrap_or(false);
    if asks_approval {
        let mut out = vec![json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string()];
        out.extend(APPROVAL_ASK.iter().map(|s| (*s).to_owned()));
        state.paused_at_approval = true;
        return Some(out);
    }
    if method == "prompt" && msg.map(|m| m.contains("long")).unwrap_or(false) {
        let reply = "word ".repeat(2600);
        return Some(vec![
            json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string(),
            r#"{"jsonrpc":"2.0","method":"agent/start","params":{}}"#.to_owned(),
            json!({"jsonrpc":"2.0","method":"agent/end","params":{"reply":reply,"durationMs":400}})
                .to_string(),
        ]);
    }
    if method == "approvalResponse" && state.paused_at_approval {
        state.paused_at_approval = false;
        let mut out = vec![json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string()];
        out.extend(APPROVAL_RESUME.iter().map(|s| (*s).to_owned()));
        return Some(out);
    }
    if method == "abort" {
        state.paused_at_approval = false;
        return Some(vec![
            json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string(),
            r#"{"jsonrpc":"2.0","method":"state/change","params":{"state":"idle"}}"#.to_owned(),
        ]);
    }
    Some(reply_for(id, &method, line))
}

/// Answer one request line, stateless. `None` for a line that is not
/// a request. An approval prompt gets the request and nothing after
/// it - use [`reply_with`] for a turn that resumes.
pub fn reply(line: &str) -> Option<Vec<String>> {
    reply_with(&mut Replier::default(), line)
}

/// The stateless answers, by id and method.
fn reply_for(id: u64, method: &str, _line: &str) -> Vec<String> {
    let result = match method {
        "getState" => {
            json!({"model":"mock-model","provider":"mock","cwd":"C:/fake","contextWindow":200_000,"estimatedUsed":8_000,"utilizationPercent":4})
        }
        "listModels" => {
            json!({"models":[{"id":"mock-model","provider":"mock"},{"id":"other","provider":"mock"}]})
        }
        "getSessionStats" => {
            json!({"apiUsage":{"totalCost":0.0123,"totalInputTokens":123,"totalOutputTokens":45,"totalCachedTokens":10,"unpricedRequests":0},"estimatedUsed":8_000,"contextWindow":200_000,"utilizationPercent":4})
        }
        "listBranches" => {
            json!({"branches":[{"cursorId":"fake-cursor-1","name":null,"active":true}]})
        }
        // The three rosters, in rho's wire shapes (rho-protocol types.rs,
        // camelCase): a fake with the wrong keys lies to every e2e.
        "listProviders" => json!({"providers":[
            {"name":"mock","isExternal":true,"reachable":true,"active":true},
            {"name":"offline","isExternal":false,"reachable":false,"active":false}
        ]}),
        "listSessions" => json!({"sessions":[
            {"path":"C:/sessions/s1.jsonl","mtimeSecs":1_700_000_000,"sizeKb":12,"entryCount":40},
            {"path":"C:/sessions/s2.jsonl","mtimeSecs":1_600_000_000,"sizeKb":4,"entryCount":3}
        ]}),
        "listTools" => json!({"tools":[
            {"name":"read_file","description":"Read a file","risk":"read","parameters":{
                "type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}
        ]}),
        "getHistory" => json!({"cursorId":null,"entries":[]}),
        _ => json!({}),
    };
    let mut out = vec![json!({"jsonrpc":"2.0","id":id,"result":result}).to_string()];
    if method == "prompt" {
        out.extend(TURN.iter().map(|s| (*s).to_owned()));
    }
    out
}
