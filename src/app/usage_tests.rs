//! R1: the previous session's figures must not masquerade as current totals.
//!
//! Ported from rho-egui's `app/usage_tests.rs`. Where it used a fake
//! agent (`test_sink`, `fixture_reply`), these drive the state machine
//! the way the floor does: an `Effect::Send` is inspected, and the reply
//! is fed back as the `RhoEvent` the parser would produce.
use super::*;
use crate::app::rpc::{RequestKind, RequestKind::GetSessionStats, RhoEvent};

/// The kinds these tests replace a session with. Struct variants: the
/// request's params are part of the kind (the builder needs them), so a
/// response is matched with `matches!(k, Kind { .. })`.
fn resume() -> RequestKind {
    RequestKind::ResumeSession {
        path: "b.jsonl".into(),
    }
}
fn new_session() -> RequestKind {
    RequestKind::NewSession
}
use serde_json::{Value, json};

/// Whether the handler asked for this kind to be sent, and it is in flight.
fn sent(effects: &Effects, kind: &RequestKind) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::Send(r) if r.kind == *kind))
}

fn previous_session() -> AppState {
    let mut app = AppState::default();
    app.handle_response(
        GetSessionStats,
        json!({
            "apiUsage": {"totalInputTokens": 91000, "totalOutputTokens": 2000,
                "totalCachedTokens": 3000, "totalCost": 12.50, "requestCount": 5},
            "estimatedUsed": 17000, "contextWindow": 100000, "utilizationPercent": 17
        }),
    );
    assert!(app.format_usage().contains("$12.500"));
    app
}

/// A session replacement (resume or new): the stats must be refetched.
fn replace(kind: RequestKind) -> AppState {
    let mut app = previous_session();
    let result = match kind {
        RequestKind::ResumeSession { .. } => {
            json!({"path":"b.jsonl","model":"mock","cwd":".","entryCount":4})
        }
        RequestKind::NewSession => json!({"sessionId":"new","path":"new.jsonl"}),
        _ => unreachable!(),
    };
    let effects = app.handle_response(kind, result);
    assert!(
        sent(&effects, &GetSessionStats),
        "a replacement must refetch the stats: {effects:?}"
    );
    app
}

fn stats_reply(app: &mut AppState, mut reply: Value) {
    // What the floor would do: the reply carries the id the request was
    // sent with, and that id is in `pending`. The fixtures omit it (they
    // are the result object), so it is added here - the wire has it.
    let id = 1;
    app.pending.insert(id, GetSessionStats);
    if let Some(obj) = reply.as_object_mut() {
        obj.insert("id".into(), json!(id));
        obj.insert("jsonrpc".into(), json!("2.0"));
    }
    let line = reply.to_string();
    let event = crate::app::rpc::parse_line(&line, &mut app.pending).expect("a stats reply parses");
    app.handle_event(event);
}

fn fail_refresh(app: &mut AppState) {
    stats_reply(
        app,
        json!({"error":{"code":-32603,"message":"statistics read failed"}}),
    );
}

fn assert_unknown(app: &AppState, state: &str) {
    let footer = app.format_usage();
    assert!(
        footer.to_lowercase().contains(state)
            && !footer.contains('$')
            && !footer.contains("91.0k")
            && !footer.contains("17.0k"),
        "expected {state} without old totals or a zero price, got: {footer}"
    );
}

#[test]
fn resume_shows_loading_until_stats_arrive() {
    let app = replace(resume());
    assert_unknown(&app, "loading");
}

#[test]
fn new_session_shows_loading_until_confirmed_zero() {
    let mut app = replace(new_session());
    assert_unknown(&app, "loading");
    stats_reply(
        &mut app,
        json!({"result":{"apiUsage":{"totalCost":0.0,"requestCount":0}}}),
    );
    assert_eq!(
        app.format_usage(),
        "Input: 0    Output: 0    Cached: 0    Context: unavailable    Session expenditure: $0.0000"
    );
}

#[test]
fn failed_refresh_after_resume_shows_unavailable() {
    let mut app = replace(resume());
    fail_refresh(&mut app);
    assert_unknown(&app, "unavailable");
}

#[test]
fn failed_refresh_after_new_session_shows_unavailable() {
    let mut app = replace(new_session());
    fail_refresh(&mut app);
    assert_unknown(&app, "unavailable");
}

#[test]
fn later_success_replaces_totals_after_failed_refresh() {
    let mut app = replace(resume());
    fail_refresh(&mut app);
    let effects = app.refresh_stats();
    assert!(sent(&effects, &GetSessionStats));
    assert_unknown(&app, "loading");
    stats_reply(
        &mut app,
        json!({"result":{"apiUsage":{"totalInputTokens":8000,
        "totalOutputTokens":2000,"totalCachedTokens":3000,"totalCost":4.80,"requestCount":2}}}),
    );
    assert_eq!(
        app.format_usage(),
        "Input: 8.0k    Output: 2.0k    Cached: 3.0k    Context: unavailable    Session expenditure: $4.8000"
    );
}

#[test]
fn rejected_replacement_preserves_current_figures() {
    let mut app = previous_session();
    let previous = app.format_usage();
    for kind in [resume(), new_session()] {
        app.handle_event(RhoEvent::RequestError {
            kind,
            error: "replacement failed".into(),
        });
        assert_eq!(app.format_usage(), previous);
        assert!(!app.pending.values().any(|k| matches!(k, GetSessionStats)));
    }
}

#[test]
fn live_deltas_cannot_establish_a_missing_balance() {
    let mut app = replace(resume());
    let delta = RhoEvent::Usage {
        input_tokens: 100,
        output_tokens: 50,
        cached_tokens: 10,
        cost: 0.25,
        context_used: 100,
        context_window: 1000,
        utilization: 10,
    };
    app.handle_event(delta.clone());
    assert_unknown(&app, "loading");
    fail_refresh(&mut app);
    app.handle_event(delta.clone());
    assert_unknown(&app, "unavailable");
    let _ = app.refresh_stats();
    stats_reply(&mut app, json!({"result":{"apiUsage":{"totalCost":4.8}}}));
    app.handle_event(delta);
    assert!(app.format_usage().contains("$5.050"));
}

/// The guard's real teeth: the PORTED test above cannot see a leak,
/// because the status line hides the figures while Loading and the
/// reply that follows REPLACES every field. This one reads the figures
/// directly - a delta that arrives while the balance is unknown must
/// leave them untouched, so nothing the user never had is ever added.
#[test]
fn a_delta_while_loading_leaves_the_figures_untouched() {
    let mut app = replace(resume());
    app.handle_event(RhoEvent::Usage {
        input_tokens: 100,
        output_tokens: 50,
        cached_tokens: 10,
        cost: 0.25,
        context_used: 100,
        context_window: 1000,
        utilization: 10,
    });
    assert_eq!(
        app.usage.input, 0,
        "a delta must not establish a missing balance"
    );
    assert_eq!(app.usage.expenditure.total, 0.0);
    assert_eq!(app.usage.ctx_used, 0);
}

#[test]
fn missing_cost_is_not_a_confirmed_zero() {
    let mut app = replace(resume());
    stats_reply(&mut app, json!({"result":{"apiUsage":{"requestCount":2}}}));
    assert_unknown(&app, "unavailable");
}

#[test]
fn disconnect_ends_pending_stats_refresh() {
    let mut app = replace(resume());
    app.handle_event(RhoEvent::Closed);
    assert_unknown(&app, "unavailable");
}
