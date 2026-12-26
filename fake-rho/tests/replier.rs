// Tests unwrap and expect: that is what tests are for.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use fake_rho::{READY, TURN, reply};

#[test]
fn every_request_is_answered_with_its_own_id() {
    for line in [
        r#"{"jsonrpc":"2.0","id":1,"method":"getState","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"listModels","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"getSessionStats","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"listBranches","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"getHistory","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"listProviders","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"listSessions","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"listTools","params":{}}"#,
    ] {
        let out = reply(line).unwrap_or_else(|| panic!("no reply to {line}"));
        assert_eq!(out.len(), 1, "{line}: one reply, got {out:?}");
        let v: serde_json::Value = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(
            v["id"],
            line.split("\"id\":")
                .nth(1)
                .unwrap()
                .split(',')
                .next()
                .unwrap()
                .parse::<u64>()
                .unwrap(),
            "{out:?}"
        );
        assert!(v.get("result").is_some(), "{out:?}");
    }
}

#[test]
fn a_prompt_replays_the_turn_after_its_reply() {
    let out =
        reply(r#"{"jsonrpc":"2.0","method":"prompt","params":{"message":"hi","steer":false}}"#);
    assert!(
        out.is_none(),
        "a prompt carries no id: it is a fire, and gets no reply"
    );
    let out = reply(
        r#"{"jsonrpc":"2.0","id":9,"method":"prompt","params":{"message":"hi","steer":false}}"#,
    )
    .unwrap();
    assert_eq!(out.len(), 1 + TURN.len(), "{out:?}");
    assert!(out[0].contains("\"id\":9"));
    assert_eq!(&out[1..], TURN);
    // The turn is well-formed: every line parses, and it ends with agent/end.
    for l in &out {
        assert!(serde_json::from_str::<serde_json::Value>(l).is_ok(), "{l}");
    }
    assert!(out.last().unwrap().contains("agent/end"));
}

#[test]
fn state_and_stats_are_consistent_with_each_other() {
    let state: serde_json::Value = serde_json::from_str(
        &reply(r#"{"jsonrpc":"2.0","id":1,"method":"getState","params":{}}"#).unwrap()[0],
    )
    .unwrap();
    let stats: serde_json::Value = serde_json::from_str(
        &reply(r#"{"jsonrpc":"2.0","id":2,"method":"getSessionStats","params":{}}"#).unwrap()[0],
    )
    .unwrap();
    assert_eq!(
        state["result"]["contextWindow"],
        stats["result"]["contextWindow"]
    );
    assert_eq!(
        state["result"]["estimatedUsed"],
        stats["result"]["estimatedUsed"]
    );
    let models: serde_json::Value = serde_json::from_str(
        &reply(r#"{"jsonrpc":"2.0","id":3,"method":"listModels","params":{}}"#).unwrap()[0],
    )
    .unwrap();
    assert!(
        models["result"]["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == state["result"]["model"]),
        "the current model is in the list"
    );
}

#[test]
fn garbage_is_ignored() {
    assert!(reply("not json").is_none());
    assert!(reply("").is_none());
    assert!(
        reply(r#"{"jsonrpc":"2.0","method":"ready","params":{}}"#).is_none(),
        "a notification has no id: nothing to answer"
    );
    assert!(READY.contains("\"method\":\"ready\""));
}

/// The whole point: the real app's parser accepts every line the fake
/// sends, and reads the turn as the transcript expects it. If the fake
/// drifts from the protocol, this is where it shows.
#[test]
fn the_real_parser_reads_the_whole_turn() {
    use rho_win32::app::rpc::{Pending, RhoEvent, parse_line};
    let mut pending = Pending::default();
    let ready = parse_line(READY, &mut pending);
    assert!(matches!(ready, Some(RhoEvent::Ready)), "{ready:?}");
    let mut got = Vec::new();
    for line in TURN {
        let ev = parse_line(line, &mut pending).unwrap_or_else(|| panic!("unparsed: {line}"));
        got.push(match ev {
            RhoEvent::AgentStart => "start".to_owned(),
            RhoEvent::ReasoningDelta { delta } => format!("reason:{delta}"),
            RhoEvent::ToolCall { name, arguments } => format!("call:{name}:{arguments}"),
            RhoEvent::ToolResult {
                name,
                is_error,
                output,
            } => format!("result:{name}:{is_error}:{output}"),
            RhoEvent::MessageDelta { delta } => format!("msg:{delta}"),
            RhoEvent::AgentEnd { reply, .. } => format!("end:{reply}"),
            other => format!("OTHER:{other:?}"),
        });
    }
    assert_eq!(
        got,
        vec![
            "start",
            "reason:Let me look.",
            "call:read_file:{\"path\":\"src/lib.rs\"}",
            "result:read_file:false:pub fn hi() {}",
            "msg:The function ",
            "msg:is empty.",
            "end:The function is empty.",
        ]
    );
}

/// The three roster replies, in rho's own wire shapes (rho-protocol
/// `types.rs`, camelCase): a fake that speaks the wrong keys passes
/// against itself and lies to every e2e after it - which is how
/// `tool/result` was first written wrong.
#[test]
fn the_roster_replies_speak_rho_s_wire_keys() {
    let one = |method: &str| {
        let line = format!(r#"{{"jsonrpc":"2.0","id":9,"method":"{method}","params":{{}}}}"#);
        let out = reply(&line).unwrap_or_else(|| panic!("no reply to {method}"));
        let v: serde_json::Value = serde_json::from_str(&out[0]).unwrap();
        v["result"].clone()
    };
    let providers = one("listProviders");
    assert_eq!(providers["providers"][0]["name"], "mock", "{providers}");
    for key in ["isExternal", "reachable", "active"] {
        assert!(
            providers["providers"][0].get(key).is_some(),
            "listProviders: `{key}` missing - rho's ProviderEntry is camelCase: {providers}"
        );
    }
    let sessions = one("listSessions");
    assert_eq!(
        sessions["sessions"][0]["path"], "C:/sessions/s1.jsonl",
        "{sessions}"
    );
    for key in ["mtimeSecs", "sizeKb", "entryCount"] {
        assert!(
            sessions["sessions"][0].get(key).is_some(),
            "listSessions: `{key}` missing - rho's SessionEntry is camelCase: {sessions}"
        );
    }
    let tools = one("listTools");
    assert_eq!(tools["tools"][0]["name"], "read_file", "{tools}");
    for key in ["description", "risk", "parameters"] {
        assert!(
            tools["tools"][0].get(key).is_some(),
            "listTools: `{key}` missing: {tools}"
        );
    }
}
