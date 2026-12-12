//! Cross-module handoffs of the Runs module (`RunsView`) and the board modal
//! (`WorkflowMonitorModal`).

/// Emitted by `RunsView`.
#[derive(Debug, Clone)]
pub enum RunsHandoff {
    /// Open the board modal of this chat.
    OpenBoardModal {
        session_id: String,
        title: String,
    },
    OpenChatSession(String),
}

/// Emitted by `WorkflowMonitorModal`.
#[derive(Debug, Clone)]
pub enum WorkflowModalHandoff {
    OpenChatSession(String),
    OpenUsageRun(String),
}
