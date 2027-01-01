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
    app.handle_event(RhoEvent::Closed {
        exit: Default::default(),
    });
    assert_unknown(&app, "unavailable");
}

// ---- 10c(i): the Stats/Context body, as titled two-column sections --------

use crate::app::usage::{Expenditure, StatRow, stats_sections};

const FULL_STATS: &str = r#"{
  "contextWindow": 200000, "estimatedUsed": 17000, "estimatedRemaining": 150000,
  "completionReserve": 33000, "messageCount": 12, "entryCount": 40,
  "pathEntryCount": 30, "compactedEntryCount": 10,
  "roleTokens": {"system": 2000, "user": 9000, "assistant": 4000, "tool": 2000},
  "resolutionTokens": {"full": 12000, "outlined": 3000, "summarized": 1000, "pinned": 1000},
  "phaseTokens": {"exploration": 5000, "execution": 6000, "verification": 3000, "conclusion": 2000, "unclassified": 1000},
  "compactionTokens": 8000,
  "apiUsage": {"totalInputTokens": 91000, "totalOutputTokens": 2000, "totalCachedTokens": 3000,
               "totalTokens": 93000, "requestCount": 5, "totalCost": 12.5,
               "unpricedRequests": 2, "historyIncomplete": true}
}"#;

#[test]
fn session_stats_are_seven_titled_sections_in_rho_eguis_order() {
    let result: Value = serde_json::from_str(FULL_STATS).unwrap();
    let ex = Expenditure::from_api_usage(result.get("apiUsage"));
    let sections = stats_sections(&result, ex);
    let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Context",
            "Session",
            "Role tokens",
            "Resolution",
            "API usage",
            "Compaction",
            "Phase tokens"
        ]
    );
}

#[test]
fn context_section_compacts_and_shows_the_percent() {
    let result: Value = serde_json::from_str(FULL_STATS).unwrap();
    let sections = stats_sections(&result, Expenditure::default());
    let ctx = &sections[0].rows;
    assert_eq!(
        ctx[0],
        StatRow {
            label: "window".into(),
            value: "200.0k".into()
        }
    );
    assert_eq!(
        ctx[1],
        StatRow {
            label: "used".into(),
            value: "17.0k (0%)".into()
        },
        "rho's utilisationPercent, as sent (0 here: not in the fixture)"
    );
    assert_eq!(
        ctx[2],
        StatRow {
            label: "remaining".into(),
            value: "150.0k".into()
        }
    );
    assert_eq!(
        ctx[3],
        StatRow {
            label: "completion reserve".into(),
            value: "33.0k".into()
        }
    );
}

#[test]
fn session_section_counts_entries_with_the_breakdown() {
    let result: Value = serde_json::from_str(FULL_STATS).unwrap();
    let sections = stats_sections(&result, Expenditure::default());
    let s = &sections[1].rows;
    assert_eq!(s[0].value, "12", "messages");
    assert_eq!(s[1].value, "40 (30 on path, 10 compacted)");
}

#[test]
fn api_usage_section_ends_with_the_expenditure_which_names_its_limits() {
    let result: Value = serde_json::from_str(FULL_STATS).unwrap();
    let ex = Expenditure::from_api_usage(result.get("apiUsage"));
    let sections = stats_sections(&result, ex);
    let api = &sections[4].rows;
    let labels: Vec<&str> = api.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "input",
            "output",
            "cached",
            "cache hit rate",
            "total",
            "requests",
            "known expenditure",
            "unpriced requests",
            "usage history"
        ]
    );
    // Partial: the cost row is "known expenditure", and both limits are rows.
    assert_eq!(api[6].value, "$12.5000");
    assert_eq!(api[7].value, "2");
    assert_eq!(api[8].value, "Incomplete");
    assert_eq!(api[3].value, "3%", "3000 of 91000");
}

#[test]
fn a_complete_history_says_cost_and_adds_no_limit_rows() {
    let result: Value = serde_json::from_str(
        r#"{"apiUsage":{"totalInputTokens":100,"totalCachedTokens":50,"totalCost":1.0,"requestCount":1}}"#,
    ).unwrap();
    let ex = Expenditure::from_api_usage(result.get("apiUsage"));
    let sections = stats_sections(&result, ex);
    let api = &sections[4].rows;
    let labels: Vec<&str> = api.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        vec![
            "input",
            "output",
            "cached",
            "cache hit rate",
            "total",
            "requests",
            "cost"
        ]
    );
    assert_eq!(api[6].value, "$1.0000");
    assert_eq!(api[3].value, "50%");
    // Missing numbers are zeros, not errors: an absent section still renders.
    assert_eq!(sections[0].rows[0].value, "0");
}

#[test]
fn a_missing_role_block_renders_zeros_not_a_panic() {
    let result: Value = serde_json::from_str("{}").unwrap();
    let sections = stats_sections(&result, Expenditure::default());
    assert_eq!(
        sections[2].rows[0],
        StatRow {
            label: "system".into(),
            value: "0".into()
        }
    );
    assert_eq!(
        sections[4].rows[3].value, "n/a",
        "no input: cache hit rate is absent, not 0%"
    );
}

// ---- 10c(ii): the two picker formatters ---------------------------------

#[test]
fn relative_time_picks_its_unit_by_distance() {
    use crate::app::usage::relative_time;
    let now = 10_000_000_000u64;
    let t = |delta: u64| relative_time(now - delta, now);
    assert_eq!(t(0), "just now");
    assert_eq!(t(59), "just now");
    assert_eq!(t(60), "1m ago");
    assert_eq!(t(3599), "59m ago");
    assert_eq!(t(3600), "1h ago");
    assert_eq!(t(86_399), "23h ago");
    assert_eq!(t(86_400), "1d ago");
    assert_eq!(t(86_400 * 7 - 1), "6d ago");
    assert_eq!(t(86_400 * 7), "1w ago");
    assert_eq!(t(86_400 * 30 - 1), "4w ago");
    assert_eq!(t(86_400 * 30), "1mo ago");
    // A timestamp in the future (clock skew) saturates to "just now",
    // never panics.
    assert_eq!(relative_time(now + 5000, now), "just now");
}

#[test]
fn size_kb_reads_as_k_below_a_mebibyte_and_m_above() {
    use crate::app::usage::format_size_kb;
    assert_eq!(format_size_kb(0), "0K");
    assert_eq!(format_size_kb(1023), "1023K");
    assert_eq!(format_size_kb(1024), "1.0M");
    assert_eq!(format_size_kb(1536), "1.5M");
    assert_eq!(format_size_kb(10 * 1024), "10.0M");
}
