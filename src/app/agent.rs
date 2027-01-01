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

/// One row of the branch manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchEntry {
    pub cursor_id: String,
    /// The user's name, or the short-id fallback.
    pub label: String,
    pub active: bool,
    /// False when `label` is the short-id fallback rather than a
    /// user-assigned name (noise in a title bar).
    pub is_named: bool,
}

impl BranchEntry {
    /// Build from one `listBranches` entry. `name` is null until the user
    /// labels it; fall back to a short id so rows are never blank.
    fn from_json(b: &Value) -> Self {
        let cursor_id = jstr(Some(b), "cursorId");
        let named = jstr_opt(Some(b), "name").filter(|n| !n.trim().is_empty());
        BranchEntry {
            label: named.clone().unwrap_or_else(|| short_id(&cursor_id)),
            is_named: named.is_some(),
            cursor_id,
            active: jbool(Some(b), "active"),
        }
    }
}

/// The first eight characters of a cursor id.
pub fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

/// Which in-window panel is open. The modals themselves are drawn by the
/// floor; the app only says which one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ModalId {
    #[default]
    None,
    Models,
    Sessions,
    Providers,
    Tools,
    Branches,
    Context,
    Stats,
    Help,
}

/// One row of the providers modal. rho's `ProviderEntry` (wire:
/// `isExternal`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderEntry {
    pub name: String,
    pub reachable: bool,
    pub active: bool,
    pub is_external: bool,
}

/// One row of the session picker. rho's `SessionEntry` (wire:
/// `mtimeSecs`, `sizeKb`, `entryCount`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEntry {
    pub path: String,
    pub mtime_secs: u64,
    pub entry_count: u64,
    pub size_kb: u64,
}

/// One row of the tool inspector. `parameters` is rho's JSON schema,
/// pretty-printed; empty when rho sent null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolEntry {
    pub name: String,
    pub description: String,
    pub risk: String,
    pub parameters: String,
}

/// What the branch manager asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchAction {
    Fork,
    Switch(String),
    Name(String, String),
}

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
            RhoEvent::Closed { exit } => {
                self.connection = super::Connection::Closed;
                // Any refresh in flight will never be answered.
                if self.usage.status == StatsStatus::Loading {
                    self.reset_stats(StatsStatus::Unavailable);
                }
                // The code and the tail of stderr, when there is anything
                // to say beyond "exited" (`describe_exit` decides).
                for b in super::describe_exit(&exit) {
                    self.transcript.push(b);
                }
                self.stop_working();
                Effects::one(Effect::Repaint)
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
                RequestKind::GetSessionStats => {
                    self.stats_dialog_requested = false;
                    self.stats_failed(&error)
                }
                // A stale generation is not an error for the user.
                RequestKind::GetHistory { generation, .. } => {
                    if generation == self.history_generation {
                        self.history_error(&error)
                    } else {
                        Effects::none()
                    }
                }
                RequestKind::ListBranches { generation, .. }
                    if generation != self.roster_generation =>
                {
                    Effects::none()
                }
                RequestKind::ListModels => {
                    self.model_picker_requested = false;
                    self.push_block(ChatBlock::Info(format!(
                        "⚠ {} failed: {error}",
                        kind.name()
                    )));
                    Effects::one(Effect::Repaint)
                }
                // rho refused the archive. Said as a box, not only a
                // transcript line: the operator just came through two
                // dialogs, and a line under the composer is easy to miss.
                // The copy was never published, so there is no list to
                // refresh and nothing to select.
                RequestKind::ImportSession { .. } => {
                    Effects::one(Effect::Report(super::Notice::error(
                        "Import session",
                        format!("rho refused the archive: {error}"),
                    )))
                }
                // rho refused the export (ephemeral session, a torn file,
                // past the limit). A box; nothing was written.
                RequestKind::ExportSession => {
                    self.export_path = None;
                    Effects::one(Effect::Report(super::Notice::error(
                        "Export session",
                        format!("rho could not export the session: {error}"),
                    )))
                }
                _ => {
                    self.push_block(ChatBlock::Info(format!(
                        "⚠ {} failed: {error}",
                        kind.name()
                    )));
                    Effects::one(Effect::Repaint)
                }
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
    /// The table is the router; each arm's body is its own method
    /// below, in the order of [`RequestKind`].
    pub fn handle_response(&mut self, kind: RequestKind, result: Value) -> Effects {
        match kind {
            RequestKind::GetSessionStats => self.on_get_session_stats(result),
            RequestKind::ResumeSession { .. } => self.on_resume_session(result),
            RequestKind::NewSession => self.on_new_session(result),
            RequestKind::Fork => self.on_fork(result),
            RequestKind::NameBranch { .. } => self.on_name_branch(result),
            RequestKind::ListBranches {
                generation,
                open_manager,
            } => self.on_list_branches(generation, open_manager, result),
            RequestKind::SwitchBranch { .. } => self.on_switch_branch(result),
            RequestKind::GetState => self.on_get_state(result),
            RequestKind::ListModels => self.on_list_models(result),
            RequestKind::SetModel { .. } => self.on_set_model(result),
            RequestKind::ListProviders => self.on_list_providers(result),
            RequestKind::ListSessions => self.on_list_sessions(result),
            RequestKind::ImportSession { .. } => self.on_import_session(result),
            RequestKind::ExportSession => self.on_export_session(result),
            RequestKind::ListTools => self.on_list_tools(result),
            RequestKind::GetHistory { generation, cursor } => {
                self.on_get_history(generation, cursor, result)
            }
            RequestKind::Compact => self.on_compact(result),
            RequestKind::Clear => self.on_clear(result),
            _ => Effects::none(),
        }
    }

    /// The figures, whole. A reply with no `totalCost` is a failure,
    /// not a zero. Context or Stats asked for: the reply opens its dialog.
    fn on_get_session_stats(&mut self, result: Value) -> Effects {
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
        self.stats_body = super::usage::stats_sections(&result, self.usage.expenditure);
        // Stats asked for: the reply opens the native Win32 dialog.
        let mut effects = Effects::one(Effect::Repaint);
        if self.stats_dialog_requested {
            self.stats_dialog_requested = false;
            effects.push(Effect::ShowTextDialog(super::layout::stats_dialog(
                &self.stats_body,
            )));
        }
        effects
    }

    /// A session replacement: roster and transcript void, history and
    /// figures refetched for the resumed session.
    fn on_resume_session(&mut self, result: Value) -> Effects {
        self.reset_roster();
        self.clear_transcript();
        self.current_model = jstr(Some(&result), "model");
        self.current_cwd = jstr(Some(&result), "cwd");
        self.push_block(ChatBlock::Info(format!(
            "↻ resumed session ({})",
            self.current_cwd
        )));
        let mut effects = Effects::none();
        effects.extend(self.request_history(None));
        effects.extend(self.replace_session_stats());
        effects.extend(self.request_roster(false));
        effects
    }

    /// A session replacement: roster void, figures refetched. The
    /// transcript is left as it is (rho-egui clears it here; see #8).
    fn on_new_session(&mut self, _result: Value) -> Effects {
        self.reset_roster();
        self.push_block(ChatBlock::Info("✓ new session".into()));
        self.replace_session_stats()
    }

    /// A fork registers a cursor and leaves the active one alone.
    fn on_fork(&mut self, _result: Value) -> Effects {
        // A fork registers a new cursor but leaves the active one
        // alone, so the transcript on screen is still accurate.
        self.push_block(ChatBlock::Info(
            "↳ forked a new branch (not active — switch to it to use it)".into(),
        ));
        self.request_roster(false)
    }

    /// `name` is null when a blank name cleared the label.
    fn on_name_branch(&mut self, result: Value) -> Effects {
        // `name` is null when a blank name cleared the label.
        let label = jstr_opt(Some(&result), "name");
        self.push_block(ChatBlock::Info(match label {
            Some(name) => format!("✓ branch labelled “{name}”"),
            None => "✓ branch label cleared".into(),
        }));
        self.request_roster(false)
    }

    /// A roster for an older generation is dropped. `open_manager`
    /// opens the native dialog; a background refresh only repaints.
    fn on_list_branches(&mut self, generation: u64, open_manager: bool, result: Value) -> Effects {
        if generation != self.roster_generation {
            return Effects::none();
        }
        self.branches = Self::branches_from_json(&result);
        if open_manager {
            self.select_active_branch(true);
            return Effects::one(Effect::ShowBranchesDialog(super::BranchesDialog {
                branches: self.branches.clone(),
            }));
        }
        if self.open_modal == ModalId::Branches {
            self.select_active_branch(false);
        }
        Effects::one(Effect::Repaint)
    }

    /// The reply confirms the new active cursor; history, roster and
    /// figures are refetched for it.
    fn on_switch_branch(&mut self, result: Value) -> Effects {
        let cursor_id = jstr(Some(&result), "cursorId");
        self.clear_transcript();
        self.push_block(ChatBlock::Info(format!(
            "↪ switched to branch {}",
            short_id(&cursor_id)
        )));
        self.roster_generation += 1;
        // The switch reply already confirms the new active cursor.
        for branch in &mut self.branches {
            branch.active = branch.cursor_id == cursor_id;
        }
        self.select_active_branch(false);
        let mut effects = self.request_history(Some(cursor_id));
        effects.extend(self.request_roster(false));
        effects.extend(self.refresh_stats());
        effects
    }

    /// Model, provider and cwd, as rho sees them.
    fn on_get_state(&mut self, result: Value) -> Effects {
        self.current_model = jstr(Some(&result), "model");
        self.current_cwd = jstr(Some(&result), "cwd");
        self.current_provider = jstr(Some(&result), "provider");
        // Import is offered only when rho says it can: the feature flag
        // and the limit are both additive fields an older rho omits, and
        // missing reads as unavailable. Re-read on every state: a model
        // or backend switch can change what the server supports.
        self.session_id = jstr(Some(&result), "sessionId");
        self.can_export = result
            .get("features")
            .and_then(|f| f.get("sessionExport"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.max_import_bytes = result
            .get("features")
            .and_then(|f| f.get("sessionTransfer"))
            .and_then(Value::as_bool)
            .filter(|&yes| yes)
            .and_then(|_| result.get("limits"))
            .and_then(|l| l.get("maxImportBytes"))
            .and_then(Value::as_u64);
        Effects::one(Effect::Repaint)
    }

    /// rho imported the archive: say so, refresh the list, and remember
    /// the copy so the list reply opens the picker with it selected. The
    /// copy is NOT resumed here - Resume is the operator's press.
    fn on_import_session(&mut self, result: Value) -> Effects {
        let session_id = jstr(Some(&result), "sessionId");
        let path = jstr(Some(&result), "path");
        let entries = ju64(Some(&result), "entryCount");
        self.push_block(ChatBlock::Info(format!(
            "Session {session_id} imported as a new copy ({entries} entries)."
        )));
        self.import_selection = Some(path);
        Effects::one(self.send(RequestKind::ListSessions))
    }

    /// rho exported the session: hand the archive to the floor, to write
    /// where the operator chose. The archive is not kept in state - it
    /// goes straight from the reply to the file, and `export_path` is
    /// consumed here. The floor reports the write back.
    fn on_export_session(&mut self, result: Value) -> Effects {
        let jsonl = jstr(Some(&result), "jsonl");
        match self.export_path.take() {
            Some(path) => Effects::one(Effect::WriteExportFile {
                path,
                jsonl,
                entry_count: ju64(Some(&result), "entryCount"),
            }),
            None => Effects::one(Effect::Report(super::Notice::error(
                "Export session",
                "rho returned the session, but no path was chosen for it.".into(),
            ))),
        }
    }

    /// Sorted by provider then id. A pending Choose model opens the
    /// picker with the current one highlighted.
    fn on_list_models(&mut self, result: Value) -> Effects {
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
        if self.model_picker_requested {
            self.model_picker_requested = false;
            if self.models.is_empty() {
                self.push_block(ChatBlock::Info("No models available.".into()));
                return Effects::one(Effect::Repaint);
            }
            let mut selected = None;
            let items = self
                .models
                .iter()
                .enumerate()
                .map(|(i, (id, provider))| {
                    let current = *id == self.current_model && *provider == self.current_provider;
                    if current {
                        selected = Some(i);
                    }
                    let mark = if current { "✓ " } else { "  " };
                    super::PickerItem {
                        label: format!("{mark}{provider:<18} {id}"),
                        value: format!("{provider}:{id}"),
                    }
                })
                .collect();
            return Effects::one(Effect::ShowPicker(super::Picker {
                kind: super::PickerKind::SetModel,
                title: "Select Model".into(),
                prompt: "  Provider           Model".into(),
                ok_label: Some("Select".into()),
                items,
                selected,
            }));
        }
        Effects::one(Effect::Repaint)
    }

    /// The context figures ride along when rho sends them.
    fn on_set_model(&mut self, result: Value) -> Effects {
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

    /// Opens the read-only inspector; an empty list is said in the transcript.
    fn on_list_providers(&mut self, result: Value) -> Effects {
        let providers: Vec<ProviderEntry> = result
            .get("providers")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|p| ProviderEntry {
                        name: jstr(Some(p), "name"),
                        reachable: jbool(Some(p), "reachable"),
                        active: jbool(Some(p), "active"),
                        is_external: jbool(Some(p), "isExternal"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        if providers.is_empty() {
            self.push_block(ChatBlock::Info("No providers configured.".into()));
            Effects::one(Effect::Repaint)
        } else {
            let selected = providers.iter().position(|p| p.active);
            let items = providers
                .iter()
                .map(|p| {
                    let status = if p.reachable { "✓ ok" } else { "✗ down" };
                    let flags = match (p.active, p.is_external) {
                        (true, true) => "[active, external]",
                        (true, false) => "[active]",
                        (false, true) => "[external]",
                        (false, false) => "",
                    };
                    let mark = if p.active { "✓ " } else { "  " };
                    super::PickerItem {
                        label: format!("{mark}{:<18} {:<8} {flags}", p.name, status)
                            .trim_end()
                            .to_owned(),
                        value: p.name.clone(),
                    }
                })
                .collect();
            self.providers = providers;
            Effects::one(Effect::ShowPicker(super::Picker {
                kind: super::PickerKind::Inspect,
                title: "Providers".into(),
                prompt: "  Provider           Status   Flags".into(),
                ok_label: None,
                items,
                selected,
            }))
        }
    }

    /// Newest first, as rho-egui's picker shows them.
    fn on_list_sessions(&mut self, result: Value) -> Effects {
        let mut sessions: Vec<SessionEntry> = result
            .get("sessions")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|s| SessionEntry {
                        path: jstr(Some(s), "path"),
                        mtime_secs: ju64(Some(s), "mtimeSecs"),
                        entry_count: ju64(Some(s), "entryCount"),
                        size_kb: ju64(Some(s), "sizeKb"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Newest first, as rho-egui's picker shows them.
        sessions.sort_by_key(|s| std::cmp::Reverse(s.mtime_secs));
        if sessions.is_empty() {
            self.push_block(ChatBlock::Info("No previous sessions.".into()));
            Effects::one(Effect::Repaint)
        } else {
            let now = super::layout::now_secs();
            let items = sessions
                .iter()
                .map(|e| super::PickerItem {
                    label: super::layout::format_session_row(e, now),
                    value: e.path.clone(),
                })
                .collect::<Vec<_>>();
            self.sessions = sessions;
            // A just-imported copy is the selected row, wherever it lands
            // in the newest-first order; consumed here, before `items` moves.
            let selected = self
                .import_selection
                .take()
                .and_then(|path| items.iter().position(|i| i.value == path))
                .unwrap_or(0);
            Effects::one(Effect::ShowPicker(super::Picker {
                kind: super::PickerKind::ResumeSession,
                title: "Resume Session".into(),
                prompt: "Modified     Entries      Size   Session".into(),
                ok_label: Some("Resume".into()),
                items,
                selected: Some(selected),
            }))
        }
    }

    /// An empty list still opens: the dialog says "No tools registered."
    fn on_list_tools(&mut self, result: Value) -> Effects {
        let tools: Vec<ToolEntry> = result
            .get("tools")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|t| ToolEntry {
                        name: jstr(Some(t), "name"),
                        description: jstr(Some(t), "description"),
                        risk: jstr(Some(t), "risk"),
                        // Pretty-printed; null (no schema) is empty,
                        // never the string "null".
                        parameters: t
                            .get("parameters")
                            .filter(|p| !p.is_null())
                            .and_then(|p| serde_json::to_string_pretty(p).ok())
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        // An empty list still opens: the dialog says "No tools
        // registered." itself (rho-egui's behaviour).
        self.tools = tools;
        Effects::one(Effect::ShowTextDialog(super::layout::tools_dialog(
            &self.tools,
        )))
    }

    /// A reply for an older generation is dropped. Restored history goes
    /// ABOVE the live turn; the redirect drafts move with their blocks.
    fn on_get_history(
        &mut self,
        generation: u64,
        cursor: Option<String>,
        result: Value,
    ) -> Effects {
        if generation != self.history_generation {
            return Effects::none();
        }
        let inner = result.get("result").unwrap_or(&result);
        match crate::app::history::blocks(inner, cursor.as_deref()) {
            Ok(history) => {
                // Restored history goes ABOVE the live turn; the
                // drafts move with their blocks.
                let offset = history.len();
                self.redirect_texts = std::mem::take(&mut self.redirect_texts)
                    .into_iter()
                    .map(|(index, draft)| (index + offset, draft))
                    .collect();
                self.transcript.prepend_history(history);
            }
            Err(error) => return self.history_error(error),
        }
        Effects::one(Effect::Repaint)
    }

    /// Acknowledged in the transcript; figures refetched.
    fn on_compact(&mut self, _result: Value) -> Effects {
        self.push_block(ChatBlock::Info("✓ compacted".into()));
        self.refresh_stats()
    }

    /// The transcript empties; figures refetched.
    fn on_clear(&mut self, _result: Value) -> Effects {
        self.clear_transcript();
        self.push_block(ChatBlock::Info("✓ conversation cleared".into()));
        self.refresh_stats()
    }

    // -- History --

    /// Empty the transcript. Bumps the history generation: a history
    /// reply for the previous branch, still in flight, is dropped.
    pub(crate) fn clear_transcript(&mut self) {
        self.history_generation += 1;
        self.redirect_texts.clear();
        self.transcript = super::store::Transcript::default();
    }

    /// Fetch the transcript for a branch from the session log.
    pub(crate) fn request_history(&mut self, cursor: Option<String>) -> Effects {
        let generation = self.history_generation;
        Effects::one(self.send(RequestKind::GetHistory { generation, cursor }))
    }

    fn history_error(&mut self, error: &str) -> Effects {
        self.push_block(ChatBlock::Info(format!(
            "⚠ Could not restore history: {error}"
        )));
        Effects::one(Effect::Repaint)
    }

    // -- The branch roster --

    pub fn active_branch(&self) -> Option<BranchEntry> {
        self.branches.iter().find(|b| b.active).cloned()
    }

    /// A session replacement voids the roster: the next reply for the
    /// OLD generation is dropped, the old rows and draft are gone now.
    pub(crate) fn reset_roster(&mut self) {
        self.roster_generation += 1;
        self.branches.clear();
        self.branch_selected = None;
        self.branch_name_input.clear();
    }

    /// Point the manager's selection at the active branch. A background
    /// refresh must not overwrite an in-progress edit, so the draft is
    /// only reloaded when opening or when the selection changed.
    fn select_active_branch(&mut self, opening: bool) {
        let active = self.active_branch().filter(|b| !b.cursor_id.is_empty());
        let id = active.as_ref().map(|b| b.cursor_id.clone());
        if opening || self.branch_selected != id {
            self.branch_selected = id;
            self.branch_name_input = active
                .filter(|b| b.is_named)
                .map(|b| b.label)
                .unwrap_or_default();
        }
    }

    /// Fetch the roster. `open_manager` opens the branch manager when the
    /// reply arrives (an explicit request); a background refresh does not.
    pub fn request_roster(&mut self, open_manager: bool) -> Effects {
        let generation = self.roster_generation;
        Effects::one(self.send(RequestKind::ListBranches {
            generation,
            open_manager,
        }))
    }

    /// The manager's Rename button: the draft, trimmed, for the selected
    /// branch. None when nothing is selected (the button is disabled).
    pub fn branch_action_rename(&self) -> Option<BranchAction> {
        let id = self.branch_selected.as_deref()?;
        let name = self.branch_name_input.trim().to_owned();
        Some(BranchAction::Name(id.to_owned(), name))
    }

    /// Submit a branch action.
    pub fn handle_branch_action(&mut self, action: BranchAction) -> Effects {
        let kind = match action {
            BranchAction::Fork => RequestKind::Fork,
            BranchAction::Switch(id) => RequestKind::SwitchBranch { cursor_id: id },
            BranchAction::Name(id, name) => RequestKind::NameBranch {
                cursor_id: id,
                name,
            },
        };
        Effects::one(self.send(kind))
    }

    fn branches_from_json(result: &Value) -> Vec<BranchEntry> {
        result
            .get("branches")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(BranchEntry::from_json).collect())
            .unwrap_or_default()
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

fn jbool(v: Option<&Value>, key: &str) -> bool {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}
/// An optional string, telling absent/null from present-but-empty.
fn jstr_opt(v: Option<&Value>, key: &str) -> Option<String> {
    v.and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// The composer: the text being typed, and where the caret is. Pure
/// - the floor turns key presses into calls and draws what this says.
///
/// The behaviours are rho-egui's, in order of user visibility: the
/// placeholder says "steer" while the agent runs; Enter submits and
/// takes the text; Shift+Enter is a newline; nothing happens unless
/// the composer has focus (the approval redirect box owns Enter when
/// it is open); focus returns to the composer after a submit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composer {
    /// The draft, exactly as typed, newlines included.
    pub text: String,
    /// Byte offset into `text` of the caret. Always on a char boundary.
    pub caret: usize,
    /// Whether keystrokes are the composer's. The composer starts
    /// focused (`lock_focus` in rho-egui) and takes focus back after
    /// a submit; a modal or the redirect box takes it away.
    pub focused: bool,
}

impl Default for Composer {
    /// Focused, empty, caret at 0: rho-egui's `lock_focus(true)`.
    fn default() -> Self {
        Self {
            text: String::new(),
            caret: 0,
            focused: true,
        }
    }
}

impl Composer {
    /// What the empty box shows, by whether the agent is running.
    pub fn placeholder(&self, busy: bool) -> &'static str {
        if busy {
            "Steer the agent... (Enter to send, Shift+Enter for newline)"
        } else {
            "Type a message... (Enter to send, Shift+Enter for newline)"
        }
    }

    /// Insert text at the caret (typing, or paste). The caret moves
    /// with it.
    pub fn insert(&mut self, text: &str) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        self.text.insert_str(c, text);
        self.caret = c + text.len();
    }

    /// Delete one char before the caret. No-op at the start.
    pub fn backspace(&mut self) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        if let Some(prev) = self.text[..c].chars().next_back() {
            self.caret = c - prev.len_utf8();
            self.text.drain(self.caret..c);
        }
    }

    /// Delete one char after the caret. No-op at the end.
    pub fn delete(&mut self) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        if let Some(next) = self.text[c..].chars().next() {
            self.text.drain(c..c + next.len_utf8());
        }
    }

    /// Move the caret left by one char. No-op at the start.
    pub fn move_left(&mut self) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        if let Some(prev) = self.text[..c].chars().next_back() {
            self.caret = c - prev.len_utf8();
        }
    }

    /// Move the caret right by one char. No-op at the end.
    pub fn move_right(&mut self) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        if let Some(next) = self.text[c..].chars().next() {
            self.caret = c + next.len_utf8();
        }
    }

    /// Move the caret to the start of the draft.
    pub fn move_home(&mut self) {
        if !self.focused {
            return;
        }
        self.caret = 0;
    }

    /// Move the caret to the end of the draft.
    pub fn move_end(&mut self) {
        if !self.focused {
            return;
        }
        self.caret = self.text.len();
    }

    /// Ctrl+Backspace: delete the word before the caret, and any
    /// space between it and the caret.
    pub fn backspace_word(&mut self) {
        if !self.focused {
            return;
        }
        let c = self.boundary(self.caret);
        // Walk back over the space, then over the word, one char at a
        // time: `trim_end` would hand back the word's last char, not its
        // start, and cut a single letter.
        // Two phases: skip the whitespace before the caret, then the
        // word. A word char right at the caret (the common case) must
        // begin phase two, not end the walk.
        let mut start = c;
        let mut in_word = false;
        for (i, ch) in self.text[..c].char_indices().rev() {
            if ch.is_whitespace() {
                if in_word {
                    break;
                }
            } else {
                in_word = true;
            }
            start = i;
        }
        self.text.drain(start..c);
        self.caret = start;
    }

    /// A newline (Shift+Enter) at the caret.
    pub fn newline(&mut self) {
        self.insert("\n");
    }

    /// Enter: the draft, if it says anything, for [`AppState::submit_message`],
    /// which decides user vs steer from `busy`. Takes the text;
    /// `None` for a blank draft, so a space-only draft never reaches rho.
    pub fn submit(&mut self) -> Option<String> {
        if !self.focused {
            return None;
        }
        if self.text.trim().is_empty() {
            return None;
        }
        self.caret = 0;
        Some(std::mem::take(&mut self.text))
    }

    /// After a submit, or on launch: the composer owns the keyboard.
    pub fn refocus(&mut self) {
        self.focused = true;
    }

    /// The redirect box or a modal opened: it owns the keyboard.
    pub fn blur(&mut self) {
        self.focused = false;
    }

    /// The caret, snapped to the nearest char boundary (paste of a
    /// multi-byte char at an odd offset, say).
    fn boundary(&self, caret: usize) -> usize {
        let mut c = caret.min(self.text.len());
        while !self.text.is_char_boundary(c) {
            c -= 1;
        }
        c
    }
}
