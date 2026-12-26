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

/// Answer one request line. `None` for a line that is not a request.
pub fn reply(line: &str) -> Option<Vec<String>> {
    let v: Value = serde_json::from_str(line).ok()?;
    let id = v.get("id")?.as_u64()?;
    let method = v.get("method")?.as_str()?.to_owned();
    let result = match method.as_str() {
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
    Some(out)
}
