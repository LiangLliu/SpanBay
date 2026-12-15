//! The enums the agent's message rows and approval cards carry, and the plain data the run
//! loop, the tools and the permission policy exchange about a tool and one call of it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The function name of the `shell` tool: the one tool the permission policy reads command
/// lines of.
pub const SHELL: &str = "shell";

/// A tool the model may call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Unique function name sent to the model (MCP tools are `mcp__<server name>__<tool>`).
    pub name: String,
    /// What the tool does, for the model.
    pub description: String,
    /// JSON Schema of the arguments object.
    pub input_schema: Value,
    /// The tool only reads (MCP `readOnlyHint`); drives `auto_read_only` approval.
    pub read_only: bool,
    /// The tool may destroy data (MCP `destructiveHint`).
    pub destructive: bool,
    /// Where the tool comes from.
    pub source: ToolSource,
    /// The capability-matrix row of the tool.
    pub class: ToolClass,
    /// Consecutive parallel-safe calls of one assistant turn may run concurrently:
    /// true only for reads and network reads.
    pub parallel_safe: bool,
}

/// A tool's classification of one concrete call, computed from its arguments before approval.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CallInspection {
    /// This call only reads (drives `auto_read_only` approval).
    pub read_only: bool,
    /// This call may destroy data.
    pub destructive: bool,
    /// What the approval card shows.
    pub preview: Option<ToolApprovalPreview>,
    /// Layer 1 of the permission decision: when set, the call is refused in every mode without a
    /// card and the text says which rule (a path outside the Folder, a write under `.git/`, a
    /// secret value in a URL). It ends as `blocked`.
    pub hard_block: Option<String>,
    /// When set, the call needs an explicit approval even under `auto_all` (a protected path, a
    /// Production environment, a probe cost); the text says why.
    pub always_ask: Option<String>,
    /// A stable code of `always_ask` (`protected_path`, `production`, `mcp_untrusted`, …) for the
    /// approval card and the audit (`forced:<code>`); `None` reads as `tool`.
    pub ask_code: Option<&'static str>,
    /// The approval can only ever be answered "once" (no stored rule, no chat grant): an MCP tool
    /// of a server that is not trusted.
    pub once_only: bool,
    /// A value rule patterns (`arg_pattern`) are matched against: the command line of a shell
    /// call, the workspace-relative path of a file call, the URL of a fetch.
    pub arg_subject: Option<String>,
    /// The key of the tool's per-tool policy when it is not the function name: an MCP tool is
    /// `mcp:<server id>:<server-side tool name>`, so renaming the server keeps its policies.
    pub policy_key: Option<String>,
    /// The workspace-relative files a file tool's call changes (both of a move), checked
    /// against a board node's declared `writes`.
    pub writes: Vec<String>,
}

/// The permission class of a tool: the capability matrix row the approval gate derives
/// from, next to the call's own read-only classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolClass {
    /// Reads files or listings of the workspace (`read_file`, `list_dir`, `glob`, `grep`,
    /// `read_skill`).
    Read,
    /// Changes workspace files (`write_file`, `edit_file`).
    Edit,
    /// Runs processes (`shell`, `shell_output`, `shell_kill`).
    Exec,
    /// Contacts the network (`fetch_url`, `web_search`, MCP tools).
    Network,
    /// Reads SpanBay's own data (requests, traces, gateway log).
    SpanBayRead,
    /// Changes or sends SpanBay data.
    SpanBayWrite,
    /// Harness bookkeeping that needs no approval (`todo_write`, `task`).
    Internal,
}

/// The origin of a tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolSource {
    /// Implemented by SpanBay (`web_search`, `fetch_url`, `read_skill`, file, shell, todo and
    /// sub-agent tools).
    Builtin,
    /// Served by the MCP server with this id.
    Mcp { server_id: String },
}

/// What the approval card shows before a call runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolApprovalPreview {
    /// A shell command and the directory it runs in.
    Command {
        /// The command line.
        cmd: String,
        /// Working directory.
        cwd: String,
    },
    /// A file change as a unified diff.
    Diff {
        /// Path relative to the workspace.
        path: String,
        unified_diff: String,
    },
    /// A URL the tool will contact.
    Url { url: String },
    /// A plain-words card for a call whose risk is not a command, a diff or a URL: the sentence
    /// the user reads before approving (`send_request`, `run_probe`).
    Summary {
        /// The sentence, shown as written.
        text: String,
    },
}

/// A structured hint for the UI about a tool's result, carried beside the text the
/// model reads.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolResultMeta {
    /// Which module opens the full view of this result; `None` when the result has no link-out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<ToolResultView>,
}

/// The link-out of a tool result: the module the UI opens for the full view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolResultView {
    /// A request's history row.
    Request {
        /// The row to open.
        history_id: String,
    },
    /// A history row's trace.
    Trace {
        /// The row to open.
        history_id: String,
    },
    /// A probe run.
    Probe {
        /// The run to open.
        run_id: String,
    },
    /// A saved request in its collection.
    SavedRequest {
        /// The request to open.
        request_id: String,
    },
}

/// The class of a tool failure the UI turns into one plain sentence and a next step. The code
/// travels as the first line of the result text (`coded_error_text`) so it survives a reload,
/// where only the text is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolErrorCode {
    /// A SpanBay workspace tool was used in a chat with no bound workspace.
    NotBound,
    /// The bound workspace no longer exists.
    WorkspaceDeleted,
    /// The tool is not in this session's tool table (switched off or not registered).
    ToolUnavailable,
    /// The arguments could not be parsed or failed validation.
    InvalidArguments,
    /// The call did not finish in time.
    Timeout,
    /// A file path resolves outside the project folder.
    OutsideFolder,
}

impl ToolErrorCode {
    /// The wire name (`snake_case`), as written in the first result line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotBound => "not_bound",
            Self::WorkspaceDeleted => "workspace_deleted",
            Self::ToolUnavailable => "tool_unavailable",
            Self::InvalidArguments => "invalid_arguments",
            Self::Timeout => "timeout",
            Self::OutsideFolder => "outside_folder",
        }
    }
}

/// The result text of a failed tool call: a first line `{"error":{"code":"…"}}`, a newline, and
/// the English message the model reads unchanged.
#[must_use]
pub fn coded_error_text(code: ToolErrorCode, message: &str) -> String {
    format!(
        "{{\"error\":{{\"code\":\"{}\"}}}}\n{message}",
        code.as_str()
    )
}

/// Which output stream a streamed fragment belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// How a file tool changed a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    /// The file did not exist before.
    Create,
    /// An existing file was replaced or edited.
    Edit,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coded_error_text_puts_the_code_on_its_own_first_line() {
        let text = coded_error_text(
            ToolErrorCode::OutsideFolder,
            "path is outside the workspace",
        );
        assert_eq!(
            text,
            "{\"error\":{\"code\":\"outside_folder\"}}\npath is outside the workspace"
        );
        let first = text.lines().next().unwrap_or_default();
        let value: serde_json::Value = serde_json::from_str(first).unwrap();
        assert_eq!(value["error"]["code"], "outside_folder");
    }

    #[test]
    fn code_names_match_their_serde_form() {
        crate::test_support::assert_serde_names(
            [
                ToolErrorCode::NotBound,
                ToolErrorCode::WorkspaceDeleted,
                ToolErrorCode::ToolUnavailable,
                ToolErrorCode::InvalidArguments,
                ToolErrorCode::Timeout,
                ToolErrorCode::OutsideFolder,
            ],
            ToolErrorCode::as_str,
        );
    }
}
