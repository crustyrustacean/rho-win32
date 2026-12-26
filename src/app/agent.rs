//! The state machine over rho's events: usage, models, the transcript.
//!
//! Ported from rho-egui's `app.rs` handlers, with the fake agent removed:
//! the app DECIDES (returns `Effect::Send(kind)`) and the floor writes.
//! Every test drives it the way the floor does - inspect the effects,
//! feed the reply back as the event the parser would produce.
//!
//! This file holds: the usage/stats half (`UsageState`, `StatsStatus`,
//! `format_usage`, `refresh_stats`, the `GetSessionStats` response, the
//! `Usage` event) and `handle_response`'s routing table. The transcript
//! half (streaming, tool calls, approvals) lands on top of the same door.
#![forbid(unsafe_code)]

use super::block::{ApprovalResolution, ChatBlock, ToolStatus};
use super::rpc::{RequestKind, RhoEvent};
use super::usage::format_secs;
use super::usage::{Expenditure, tokens};
use super::{AppState, Effect, Effects};
use serde_json::Value;

/// One row of the model picker. `is_current` is true only when BOTH the
/// id and the provider match: a model id is shared across providers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelEntry {
    pub id: String,
    pub provider: String,
    pub is_current: bool,
}

impl ModelEntry {
    /// What `setModel` takes: the provider-qualified id.
    pub fn qualified_id(&self) -> String {
        format!("{}:{}", self.provider, self.id)
    }
}

/// Whether the session statistics are known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatsStatus {
    Loading,
    Available,
    /// Nothing has been fetched, or the last fetch failed.
    #[default]
    Unavailable,
}

/// The footer's figures. Reset to zero on every session replacement -
/// the previous session's numbers must never masquerade as current
/// totals (rho-egui's R1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageState {
    pub status: StatsStatus,
    pub input: u64,
    pub output: u64,
    pub cached: u64,
    pub expenditure: Expenditure,
    pub ctx_used: u64,
    pub ctx_window: u64,
    pub util: u8,
}

impl UsageState {
    /// The footer's one line, as rho-egui's `format_usage` built it.
    pub fn footer(&self) -> String {
        match self.status {
            StatsStatus::Loading => return "Loading session statistics…".into(),
            StatsStatus::Unavailable => return "Session statistics unavailable".into(),
            StatsStatus::Available => {}
        }
        let context = match (self.ctx_used, self.ctx_window) {
            (0, 0) => "unavailable".into(),
            (used, 0) => format!("{} used", tokens(used)),
            (used, window) => format!("{} / {} ({}%)", tokens(used), tokens(window), self.util),
        };
        format!(
            "Input: {}    Output: {}    Cached: {}    Context: {context}    Session expenditure: {}",
            tokens(self.input),
            tokens(self.output),
            tokens(self.cached),
            self.expenditure.footer()
        )
    }
}

impl AppState {
    /// The picker's rows: the model list, each marked with whether it is
    /// the current one. Pure: the modal draws these, in this order.
    pub fn picker_models(&self) -> Vec<ModelEntry> {
        self.models
            .iter()
            .map(|(id, provider)| ModelEntry {
                id: id.clone(),
                provider: provider.clone(),
                is_current: id == &self.current_model && provider == &self.current_provider,
            })
            .collect()
    }

    /// The footer's text: what the status strip shows.
    pub fn format_usage(&self) -> String {
        self.usage.footer()
    }

    /// Refetch the statistics. Always sends. Figures that are not yet
    /// known (or were lost) read as "loading" while the fetch is out;
    /// figures that ARE known stay on screen until the answer replaces
    /// them - a later failure can then never blank good figures.
    pub fn refresh_stats(&mut self) -> Effects {
        if self.usage.status == StatsStatus::Unavailable {
            self.reset_stats(StatsStatus::Loading);
        }
        Effects::one(self.send(RequestKind::GetSessionStats))
    }

    /// Zero everything and set the status. The one door: a replacement
    /// (resume/new), a failure, and the first fetch all go through it.
    pub(crate) fn reset_stats(&mut self, status: StatsStatus) {
        self.usage = UsageState {
            status,
            ..UsageState::default()
        };
    }

    /// A stats fetch failed: the figures are unknown, and the user is
    /// told IN THE TRANSCRIPT (rho-egui's choice, kept): a chat does not
    /// interrupt with a box for a statistics hiccup.
    fn stats_failed(&mut self, error: &str) -> Effects {
        self.reset_stats(StatsStatus::Unavailable);
        self.push_block(ChatBlock::Info(format!(
            "⚠ Could not retrieve session statistics: {error}"
        )));
        Effects::one(Effect::Repaint)
    }

    /// Append a block, finalizing any live response first: a new block
    /// after a streamed response means that response is done.
    pub(crate) fn push_block(&mut self, block: ChatBlock) {
        self.transcript.finalize_streaming_response();
        self.transcript_push(block);
    }

    /// Append a block without touching the live response (streaming
    /// deltas, which continue the live block, go through here).
    fn transcript_push(&mut self, block: ChatBlock) {
        self.transcript.push(block);
    }

    /// A session was replaced (resume or new): the old figures are
    /// void, and new ones are requested.
    pub(crate) fn replace_session_stats(&mut self) -> Effects {
        self.reset_stats(StatsStatus::Loading);
        self.refresh_stats()
    }
}

impl AppState {
    /// One protocol event. The state machine's front door: every event
    /// from rho arrives here, whatever thread read it.
    pub fn handle_event(&mut self, event: RhoEvent) -> Effects {
        match event {
            RhoEvent::Ready => {
                self.connection = super::Connection::Ready;
                self.push_block(ChatBlock::Info("✓ Connected to rho".into()));
                let mut effects = Effects::one(self.send(RequestKind::GetState));
                effects.push(self.send(RequestKind::ListModels));
                effects.extend(self.replace_session_stats());
                effects
            }
            RhoEvent::Closed => {
                self.connection = super::Connection::Closed;
                // Any refresh in flight will never be answered.
                if self.usage.status == StatsStatus::Loading {
                    self.reset_stats(StatsStatus::Unavailable);
                }
                Effects::none()
            }
            RhoEvent::Usage {
                input_tokens,
                output_tokens,
                cached_tokens,
                cost,
                context_used,
                context_window,
                utilization,
            } => {
                // A delta cannot establish the cumulative balance of a
                // resumed session: only ADD to figures that are known.
                if self.usage.status != StatsStatus::Available {
                    return Effects::none();
                }
                self.usage.input += input_tokens;
                self.usage.output += output_tokens;
                self.usage.cached += cached_tokens;
                self.usage.expenditure.total += cost;
                self.usage.ctx_used = context_used;
                self.usage.ctx_window = context_window;
                self.usage.util = utilization;
                Effects::one(Effect::Repaint)
            }
            RhoEvent::Response { kind, result } => self.handle_response(kind, result),
            RhoEvent::RequestError { kind, error } => match kind {
                RequestKind::ResumeSession { .. } | RequestKind::NewSession => {
                    // A rejected replacement: the current figures stand.
                    Effects::none()
                }
                RequestKind::GetSessionStats => self.stats_failed(&error),
                _ => Effects::none(),
            },
            // -- The agent stream, into the transcript --
            RhoEvent::AgentStart => {
                self.start_working();
                Effects::one(Effect::Repaint)
            }
            RhoEvent::MessageDelta { delta } => {
                self.transcript.append_streaming_response(&delta);
                Effects::one(Effect::Repaint)
            }
            RhoEvent::ReasoningDelta { delta } => {
                // Reasoning after a partial answer: that answer is done.
                self.transcript.finalize_streaming_response();
                self.transcript.append_streaming_reasoning(&delta);
                Effects::one(Effect::Repaint)
            }
            RhoEvent::AgentEnd { reply, duration_ms } => {
                self.transcript.finalize_reasoning(format_secs(duration_ms));
                self.transcript
                    .stamp_untimed_reasoning(format_secs(duration_ms));
                self.transcript.finalize_streaming_response();
                self.transcript.push_final_response_if_missing(reply);
                self.stop_working();
                self.refresh_stats()
            }
            RhoEvent::AgentError { error } => {
                self.push_block(ChatBlock::Info(format!("⚠ {error}")));
                self.stop_working();
                Effects::one(Effect::Repaint)
            }
            RhoEvent::StateChange { state } => {
                self.working_state = state;
                if self.working_state == "idle" && self.busy {
                    self.stop_working();
                }
                Effects::one(Effect::Repaint)
            }
            RhoEvent::ToolCall { name, arguments } => {
                self.transcript.finalize_streaming_response();
                self.transcript.push_pending_tool_call(&name, &arguments);
                Effects::one(Effect::Repaint)
            }
            RhoEvent::ToolResult {
                name,
                is_error,
                output,
            } => {
                let status = if is_error {
                    ToolStatus::Error
                } else {
                    ToolStatus::Success
                };
                let output = if output.is_empty() {
                    None
                } else {
                    Some(output)
                };
                self.transcript.finalize_tool_call(&name, status, output);
                Effects::one(Effect::Repaint)
            }
            RhoEvent::ToolDenied { name } => {
                self.transcript.finalize_tool_call(
                    &name,
                    ToolStatus::Denied,
                    Some("denied by approval gate".into()),
                );
                Effects::one(Effect::Repaint)
            }
            RhoEvent::ApprovalRequest {
                tool,
                arguments,
                risk,
            } => {
                self.transcript.push_approval(&tool, &arguments, &risk);
                Effects::one(Effect::Repaint)
            }
            RhoEvent::UnknownMethod { .. } => Effects::none(),
        }
    }

    fn start_working(&mut self) {
        self.busy = true;
        self.working_start = Some(std::time::Instant::now());
        self.working_state.clear();
    }

    fn stop_working(&mut self) {
        self.busy = false;
        self.working_start = None;
        self.steer_count = 0;
    }

    /// Seconds the current turn has been running, for the badge.
    pub fn working_elapsed(&self) -> Option<f64> {
        self.working_start.map(|s| s.elapsed().as_secs_f64())
    }

    /// Answer an approval prompt by transcript index. A blank redirect
    /// message is a plain deny. The block is resolved AND rho is told.
    pub fn resolve_approval(
        &mut self,
        index: usize,
        approved: bool,
        message: Option<String>,
    ) -> Effects {
        // trim, not is_empty: a whitespace-only redirect would reach rho
        // as a "redirect" that says nothing.
        let msg = message
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty());
        let resolution = match (approved, &msg) {
            (true, _) => ApprovalResolution::Approved,
            (false, Some(m)) => ApprovalResolution::Redirected(m.clone()),
            (false, None) => ApprovalResolution::Denied,
        };
        self.transcript.resolve_approval(index, resolution);
        Effects::one(self.send(RequestKind::ApprovalResponse {
            approved,
            message: msg,
        }))
    }

    /// The user hit Enter. While busy this is a steer: queued for the
    /// running turn rather than starting one.
    pub fn submit_message(&mut self, text: &str) -> Effects {
        if text.trim().is_empty() {
            return Effects::none();
        }
        let steer = self.busy;
        self.transcript.push(if steer {
            ChatBlock::Steer(text.to_owned())
        } else {
            ChatBlock::User(text.to_owned())
        });
        if steer {
            self.steer_count += 1;
            self.working_state = "steered".into();
        }
        Effects::one(self.send(RequestKind::Prompt {
            message: text.to_owned(),
            steer,
        }))
    }

    /// Stop the running turn.
    pub fn abort(&mut self) -> Effects {
        if self.busy {
            self.working_state = "aborting".into();
        }
        Effects::one(self.send(RequestKind::Abort))
    }

    /// An answer to one of our requests, routed by the kind that asked.
    pub fn handle_response(&mut self, kind: RequestKind, result: Value) -> Effects {
        match kind {
            RequestKind::GetSessionStats => {
                let api = result.get("apiUsage");
                // A missing or invalid totalCost is NOT a confirmed zero.
                if api
                    .and_then(|v| v.get("totalCost"))
                    .and_then(Value::as_f64)
                    .is_none()
                {
                    return self.stats_failed("missing or invalid totalCost");
                }
                self.usage = UsageState {
                    status: StatsStatus::Available,
                    input: ju64(api, "totalInputTokens"),
                    output: ju64(api, "totalOutputTokens"),
                    cached: ju64(api, "totalCachedTokens"),
                    expenditure: Expenditure::from_api_usage(api),
                    ctx_used: ju64(Some(&result), "estimatedUsed"),
                    ctx_window: ju64(Some(&result), "contextWindow"),
                    util: ju64(Some(&result), "utilizationPercent").min(255) as u8,
                };
                Effects::one(Effect::Repaint)
            }
            RequestKind::ResumeSession { .. } | RequestKind::NewSession => {
                self.replace_session_stats()
            }
            RequestKind::GetState => {
                self.current_model = jstr(Some(&result), "model");
                self.current_cwd = jstr(Some(&result), "cwd");
                self.current_provider = jstr(Some(&result), "provider");
                Effects::one(Effect::Repaint)
            }
            RequestKind::ListModels => {
                let mut models: Vec<(String, String)> = result
                    .get("models")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|e| {
                                let id = e.get("id")?.as_str()?.to_owned();
                                Some((id, jstr(Some(e), "provider")))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                models.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
                self.models = models;
                Effects::one(Effect::Repaint)
            }
            RequestKind::SetModel { .. } => {
                let model = jstr(Some(&result), "model");
                self.current_model = model.clone();
                self.current_provider = jstr(Some(&result), "provider");
                self.push_block(ChatBlock::Info(format!("→ model: {model}")));
                if result.get("contextWindow").is_some() {
                    self.usage.ctx_window = ju64(Some(&result), "contextWindow");
                    self.usage.ctx_used = ju64(Some(&result), "estimatedUsed");
                    self.usage.util = ju64(Some(&result), "utilizationPercent").min(255) as u8;
                }
                Effects::one(Effect::Repaint)
            }
            _ => Effects::none(),
        }
    }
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
