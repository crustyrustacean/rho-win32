//! E07: a model is identified by both its provider and its model ID.
//!
//! Ported from rho-egui's `app/model_tests.rs`. The picker-click test
//! there drove egui pixels to find a row; the pure form here is what
//! that click handler calls - the entry -> the provider-qualified id.
use super::*;
use crate::app::block::ChatBlock;
use crate::app::rpc::RequestKind;
use serde_json::json;

fn with_models() -> AppState {
    let mut app = AppState::default();
    app.handle_response(
        RequestKind::GetState,
        json!({"model":"glm-5.3-flash","provider":"openrouter","cwd":"."}),
    );
    app.handle_response(
        RequestKind::ListModels,
        json!({"models":[
            {"provider":"openrouter","id":"glm-5.3-flash"},
            {"provider":"zai","id":"glm-5.3-flash"}
        ]}),
    );
    app
}

/// The picker's rows: in picker order, with the active one marked.
fn picker(app: &AppState) -> Vec<(String, String, bool)> {
    app.picker_models()
        .into_iter()
        .map(|m| (m.provider, m.id, m.is_current))
        .collect()
}

#[test]
fn state_supplies_model_provider_and_cwd() {
    let mut app = AppState::default();
    app.handle_response(
        RequestKind::GetState,
        json!({"model":"m","provider":"p","cwd":"C:/dev"}),
    );
    assert_eq!(app.current_model, "m");
    assert_eq!(app.current_provider, "p");
    assert_eq!(app.current_cwd, "C:/dev");
}

#[test]
fn picker_marks_only_the_active_provider_for_shared_model_id() {
    let app = with_models();
    let rows = picker(&app);
    assert_eq!(rows.len(), 2);
    // Sorted by provider, then id - rho-egui's order.
    assert_eq!(rows[0].0, "openrouter");
    assert_eq!(rows[1].0, "zai");
    let checked: Vec<_> = rows.iter().filter(|r| r.2).map(|r| r.0.as_str()).collect();
    assert_eq!(checked, ["openrouter"]);
}

#[test]
fn picking_an_entry_yields_the_provider_qualified_id() {
    let app = with_models();
    let zai = app
        .picker_models()
        .into_iter()
        .find(|m| m.provider == "zai")
        .unwrap();
    assert_eq!(zai.qualified_id(), "zai:glm-5.3-flash");
    let or = app
        .picker_models()
        .into_iter()
        .find(|m| m.provider == "openrouter")
        .unwrap();
    assert_eq!(or.qualified_id(), "openrouter:glm-5.3-flash");
}

#[test]
fn successful_switch_updates_both_footer_fields() {
    let mut app = with_models();
    app.handle_response(
        RequestKind::SetModel {
            model: String::new(),
        },
        json!({"model":"glm-5.3-flash","provider":"zai",
        "contextWindow":128000,"estimatedUsed":1280,"utilizationPercent":1}),
    );
    assert_eq!(app.current_model, "glm-5.3-flash");
    assert_eq!(app.current_provider, "zai");
    let checked: Vec<_> = picker(&app)
        .into_iter()
        .filter(|r| r.2)
        .map(|r| r.0)
        .collect::<Vec<_>>();
    assert_eq!(checked, ["zai"]);
    // The reply also carries the new context figures.
    assert_eq!(app.usage.ctx_window, 128_000);
    assert_eq!(app.usage.ctx_used, 1280);
    assert_eq!(app.usage.util, 1);
}

#[test]
fn rejected_switch_keeps_confirmed_footer_fields() {
    let mut app = with_models();
    app.handle_event(rpc::RhoEvent::RequestError {
        kind: RequestKind::SetModel { model: "x".into() },
        error: "unknown provider".into(),
    });
    assert_eq!(app.current_model, "glm-5.3-flash");
    assert_eq!(app.current_provider, "openrouter");
}

#[test]
fn ready_asks_for_state_models_and_stats_and_says_connected() {
    let mut app = AppState::default();
    let effects = app.handle_event(rpc::RhoEvent::Ready);
    let methods: Vec<_> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send(r) => Some(r.kind.clone()),
            _ => None,
        })
        .collect();
    assert!(methods.contains(&RequestKind::GetState), "{methods:?}");
    assert!(methods.contains(&RequestKind::ListModels), "{methods:?}");
    assert!(
        methods.contains(&RequestKind::GetSessionStats),
        "{methods:?}"
    );
    let transcript: Vec<_> = app
        .transcript
        .blocks()
        .iter()
        .filter_map(|b| match b {
            ChatBlock::Info(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        transcript.iter().any(|s| s.contains("Connected to rho")),
        "{transcript:?}"
    );
}
