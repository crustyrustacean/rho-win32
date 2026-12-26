//! One row of the chat, and the two small enums it carries.
//!
//! Ported from rho-egui's `chat/model.rs`. The variants are the spec: a
//! user message, a mid-turn steer, reasoning (live and completed), a
//! response (live and completed), a tool call with its status, an
//! approval prompt with its resolution, and an info line.
//!
//! `PartialEq` is added (rho-egui had only `Debug, Clone`) because the
//! layout tests compare blocks.
#![forbid(unsafe_code)]

/// One row of the chat.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatBlock {
    /// A user-submitted message.
    User(String),
    /// A mid-turn steering message (sent while the agent was busy).
    Steer(String),
    /// A completed reasoning ("thinking") block with elapsed time.
    Reasoning { text: String, elapsed_secs: String },
    /// A streaming reasoning block (still thinking).
    ReasoningStreaming { text: String },
    /// A streaming response, rendered as a cheap label until finalized.
    ResponseStreaming(String),
    /// A finalized response (collapsible).
    Response { text: String, expanded: bool },
    /// A tool call block with status.
    ToolCall {
        name: String,
        args: String,
        status: ToolStatus,
        output: Option<String>,
        expanded: bool,
    },
    /// A tool-approval prompt from the agent.
    Approval {
        tool: String,
        arguments: String,
        risk: String,
        resolution: ApprovalResolution,
    },
    /// A system/info message.
    Info(String),
}

/// How a tool call stands. `Recorded` is for a call restored from the
/// session history: it carries whatever verdict the log recorded, and is
/// never matched by a live result (see `store::finalize_tool_call`).
#[derive(Clone, Debug, PartialEq)]
pub enum ToolStatus {
    /// Past call with optional result resolution, not an execution verdict.
    Recorded(Option<&'static str>),
    Pending,
    Success,
    Error,
    Denied,
}

/// How an approval prompt was answered.
#[derive(Clone, Debug, PartialEq)]
pub enum ApprovalResolution {
    Pending,
    Approved,
    Denied,
    Redirected(String),
}
