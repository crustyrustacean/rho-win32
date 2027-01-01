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
//!   getState        -> model, provider, cwd; with RHO_FAKE_IMPORT=1 the
//!                     `sessionTransfer` feature and a 16 MiB limit too
//!   importSession    -> (only with RHO_FAKE_IMPORT=1) a new copy; an
//!                     archive whose text contains "bad" is refused with
//!                     a record number, as the real rho refuses one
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
    /// Paths of copies this fake has "imported", listed by `listSessions`
    /// after the two scripted ones - as the real rho lists a new copy.
    imported: Vec<String>,
}

/// Whether this fake should die the way the real rho does on an argument
/// it does not know: exit 2, the reason on stderr, nothing on stdout and
/// no stdin read. `RHO_FAKE_DIE=1` - the exit-report scenarios.
pub fn die_on_start() -> bool {
    std::env::var_os("RHO_FAKE_DIE").is_some()
}

/// Whether this fake advertises `sessionTransfer` and `sessionExport`: the
/// harness sets `RHO_FAKE_IMPORT=1` to stand in for a rho new enough to
/// import and export sessions. (The name predates export; it covers both.)
pub fn import_capable() -> bool {
    std::env::var_os("RHO_FAKE_IMPORT").is_some_and(|v| !v.is_empty())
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
    let scripted = match (method.as_str(), msg) {
        ("prompt", Some("tiny table")) => {
            Some("| Left | Right |\n| --- | --- |\n| a | b |".to_owned())
        }
        ("prompt", Some(m)) if m.contains("long") => Some("word ".repeat(2600)),
        _ => None,
    };
    if let Some(reply) = scripted {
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
    if method == "importSession" {
        let replies = import_reply(id, line);
        if !replies[0].contains("error") {
            state
                .imported
                .push("C:/fake/store/1798752839_feedface.jsonl".into());
        }
        return Some(replies);
    }
    if method == "abort" {
        state.paused_at_approval = false;
        return Some(vec![
            json!({"jsonrpc":"2.0","id":id,"result":{}}).to_string(),
            r#"{"jsonrpc":"2.0","method":"state/change","params":{"state":"idle"}}"#.to_owned(),
        ]);
    }
    Some(reply_for(state, id, &method, line))
}

/// Answer one request line, stateless. `None` for a line that is not
/// a request. An approval prompt gets the request and nothing after
/// it - use [`reply_with`] for a turn that resumes.
pub fn reply(line: &str) -> Option<Vec<String>> {
    reply_with(&mut Replier::default(), line)
}

/// The stateless answers, by id and method.
/// The import answer. Only a rho that advertises the feature has the
/// method: otherwise it is "method not found", as an old rho would say.
/// An archive with "bad" in it is refused naming a record; any other is
/// a new copy at a fresh path, which the next `listSessions` lists.
fn import_reply(id: u64, line: &str) -> Vec<String> {
    if !import_capable() {
        return vec![json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found: importSession"}}).to_string()];
    }
    let text = serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|v| {
            v.get("params")
                .and_then(|p| p.get("jsonl"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_default();
    if text.contains("bad") {
        return vec![json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"invalid session archive: record 4 is not a session record"}}).to_string()];
    }
    vec![json!({"jsonrpc":"2.0","id":id,"result":{"sessionId":"feedface","path":"C:/fake/store/1798752839_feedface.jsonl","entryCount":142}}).to_string()]
}

fn reply_for(state: &Replier, id: u64, method: &str, _line: &str) -> Vec<String> {
    let result = match method {
        "getState" => {
            let mut state = json!({"model":"mock-model","provider":"mock","cwd":"C:/fake","contextWindow":200_000,"estimatedUsed":8_000,"utilizationPercent":4});
            // An import-capable rho, when the harness asks for one.
            if import_capable() {
                state["features"] = json!({"sessionTransfer": true, "sessionExport": true});
                state["limits"] = json!({"maxImportBytes": 16 * 1024 * 1024});
                state["sessionId"] = json!("feedface");
            }
            state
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
        "listSessions" => {
            let mut sessions = vec![
                json!({"path":"C:/sessions/s1.jsonl","mtimeSecs":1_700_000_000,"sizeKb":12,"entryCount":40}),
                json!({"path":"C:/sessions/s2.jsonl","mtimeSecs":1_600_000_000,"sizeKb":4,"entryCount":3}),
            ];
            sessions.extend(
                state.imported.iter().map(
                    |p| json!({"path":p,"mtimeSecs":1_700_000_001,"sizeKb":4,"entryCount":142}),
                ),
            );
            json!({ "sessions": sessions })
        }
        "listTools" => json!({"tools":[
            {"name":"read_file","description":"Read a file","risk":"read","parameters":{
                "type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}
        ]}),
        "getHistory" => json!({"cursorId":null,"entries":[]}),
        // Export: a well-formed one-record archive, so the window's write
        // path has something real to put on disk.
        // Export: a two-line archive - a header and one entry - so the
        // window's write path has something real to put on disk. Built from
        // values joined by a newline, not a string literal: the quotes
        // would need escaping inside json!.
        "exportSession" => json!({
            "entryCount": 1,
            "jsonl": ([
                json!({"type":"header","version":3,"id":"feedface","cwd":"C:/fake"}).to_string(),
                String::from_utf8(vec![10_u8]).unwrap_or_default(),
                json!({"type":"entry","id":"e1"}).to_string(),
                String::from_utf8(vec![10_u8]).unwrap_or_default(),
            ] as [String; 4]).concat(),
        }),
        _ => json!({}),
    };
    let mut out = vec![json!({"jsonrpc":"2.0","id":id,"result":result}).to_string()];
    if method == "prompt" {
        out.extend(TURN.iter().map(|s| (*s).to_owned()));
    }
    out
}
