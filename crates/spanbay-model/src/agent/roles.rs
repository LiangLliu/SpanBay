//! The model-role registry (D-399) and the board node function templates (D-400).
//!
//! Single responsibility: the static tables. A model role names which configured model does a
//! kind of work (`ai.agent.role_models`): the three base roles each carry a model and a fallback
//! chain; a purpose role without a model of its own follows its base role, and a base role
//! without one leaves the work to the chat's model. A node function is a prompt template with a
//! default model role and a tool subset that can only narrow what the chat already offers.

use serde::{Deserialize, Serialize};

use super::SubagentRole;
use super::tools::ToolClass;

/// A model role of `ai.agent.role_models`, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentModelRole {
    /// Base: quick, cheap work.
    Fast,
    /// Base: hard reasoning.
    Deep,
    /// Base: reading images.
    Vision,
    /// Purpose: board nodes and `task` sub-agents without a role (follows `fast`).
    Task,
    /// Purpose: describing an image the chat's model cannot see (follows `vision`).
    Image,
    /// Purpose: transcribing a PDF the chat's model cannot read (follows `vision`).
    Pdf,
    /// Purpose: chat titles, compaction summaries and node output summaries (follows `fast`).
    Small,
}

impl AgentModelRole {
    /// Every role, in display order: the base roles first.
    pub const ALL: [Self; 7] = [
        Self::Fast,
        Self::Deep,
        Self::Vision,
        Self::Task,
        Self::Image,
        Self::Pdf,
        Self::Small,
    ];

    /// The stable settings key.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Deep => "deep",
            Self::Vision => "vision",
            Self::Task => "task",
            Self::Image => "image",
            Self::Pdf => "pdf",
            Self::Small => "small",
        }
    }

    /// The role a settings key names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == text)
    }

    /// The base role this role is or follows: its model when it has none of its own, and the
    /// fallback chain its calls carry.
    #[must_use]
    pub const fn base(self) -> SubagentRole {
        match self {
            Self::Fast | Self::Task | Self::Small => SubagentRole::Fast,
            Self::Deep => SubagentRole::Deep,
            Self::Vision | Self::Image | Self::Pdf => SubagentRole::Vision,
        }
    }

    /// The base role this role is; `None` for a purpose role.
    #[must_use]
    pub const fn as_base(self) -> Option<SubagentRole> {
        match self {
            Self::Fast => Some(SubagentRole::Fast),
            Self::Deep => Some(SubagentRole::Deep),
            Self::Vision => Some(SubagentRole::Vision),
            Self::Task | Self::Image | Self::Pdf | Self::Small => None,
        }
    }

    /// Whether the role's model must read images (a capability warning otherwise).
    #[must_use]
    pub const fn needs_vision(self) -> bool {
        matches!(self, Self::Vision | Self::Image)
    }

    /// Whether the role's model must read PDFs natively (a capability warning otherwise).
    #[must_use]
    pub const fn needs_documents(self) -> bool {
        matches!(self, Self::Pdf)
    }

    /// Whether the role's model must call tools (a capability warning otherwise).
    #[must_use]
    pub const fn needs_tools(self) -> bool {
        matches!(self, Self::Fast | Self::Task)
    }
}

impl From<SubagentRole> for AgentModelRole {
    fn from(role: SubagentRole) -> Self {
        match role {
            SubagentRole::Fast => Self::Fast,
            SubagentRole::Deep => Self::Deep,
            SubagentRole::Vision => Self::Vision,
        }
    }
}

/// What tools a node function keeps of the ones the chat offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSubset {
    /// Read-only tools only.
    ReadOnly,
    /// Everything the chat's permission mode offers.
    All,
    /// Everything but file writes.
    NoFileWrites,
    /// File reads and writes, nothing that runs, sends or changes SpanBay data.
    FileReadWrite,
}

impl ToolSubset {
    /// Whether a tool of `class` (read-only when `read_only`) stays.
    #[must_use]
    pub const fn allows(self, class: ToolClass, read_only: bool) -> bool {
        match self {
            Self::ReadOnly => {
                read_only
                    && matches!(
                        class,
                        ToolClass::Read
                            | ToolClass::SpanBayRead
                            | ToolClass::Network
                            | ToolClass::Internal
                    )
            }
            Self::All => true,
            Self::NoFileWrites => !matches!(class, ToolClass::Edit),
            Self::FileReadWrite => matches!(
                class,
                ToolClass::Read | ToolClass::Edit | ToolClass::SpanBayRead | ToolClass::Internal
            ),
        }
    }
}

/// The function of a board node: a prompt template, a default model role and a tool subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeFunction {
    /// Builds the board, splits stages, proposes changes; the main agent's template, never a node.
    Planner,
    /// Reads and searches, reports facts.
    Researcher,
    /// Changes files or requests as the node says.
    Implementer,
    /// Reviews upstream changes and diffs, lists problems.
    Reviewer,
    /// Runs checks and request assertions, reports pass and fail.
    Tester,
    /// Writes docs and change summaries.
    Docs,
}

/// One row of [`NODE_FUNCTIONS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeFunctionTemplate {
    pub function: NodeFunction,
    /// The model role a node of this function runs with unless the board names another.
    pub default_role: AgentModelRole,
    /// The tools it keeps.
    pub tools: ToolSubset,
    /// The instruction added to a node's system prompt; `None` for a function that is never a
    /// node.
    pub prompt: Option<&'static str>,
}

/// The node function templates, in display order.
pub const NODE_FUNCTIONS: [NodeFunctionTemplate; 6] = [
    NodeFunctionTemplate {
        function: NodeFunction::Planner,
        default_role: AgentModelRole::Deep,
        tools: ToolSubset::ReadOnly,
        prompt: None,
    },
    NodeFunctionTemplate {
        function: NodeFunction::Researcher,
        default_role: AgentModelRole::Fast,
        tools: ToolSubset::ReadOnly,
        prompt: Some(
            "Investigate only: read and search, then report the facts you found with their sources.",
        ),
    },
    NodeFunctionTemplate {
        function: NodeFunction::Implementer,
        default_role: AgentModelRole::Task,
        tools: ToolSubset::All,
        prompt: Some(
            "Make the change the task describes, keep it to the files it names, and report what you changed.",
        ),
    },
    NodeFunctionTemplate {
        function: NodeFunction::Reviewer,
        default_role: AgentModelRole::Deep,
        tools: ToolSubset::ReadOnly,
        prompt: Some(
            "Review the upstream changes and diffs without editing them, and list each problem with where it is.",
        ),
    },
    NodeFunctionTemplate {
        function: NodeFunction::Tester,
        default_role: AgentModelRole::Task,
        tools: ToolSubset::NoFileWrites,
        prompt: Some(
            "Run the checks the task names without editing files, and report what passed and what failed.",
        ),
    },
    NodeFunctionTemplate {
        function: NodeFunction::Docs,
        default_role: AgentModelRole::Fast,
        tools: ToolSubset::FileReadWrite,
        prompt: Some(
            "Write the documentation or change summary the task asks for, from the upstream outputs.",
        ),
    },
];

impl NodeFunction {
    /// The function's wire name (its serde name).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Researcher => "researcher",
            Self::Implementer => "implementer",
            Self::Reviewer => "reviewer",
            Self::Tester => "tester",
            Self::Docs => "docs",
        }
    }

    /// The function's template.
    #[must_use]
    pub const fn template(self) -> &'static NodeFunctionTemplate {
        match self {
            Self::Planner => &NODE_FUNCTIONS[0],
            Self::Researcher => &NODE_FUNCTIONS[1],
            Self::Implementer => &NODE_FUNCTIONS[2],
            Self::Reviewer => &NODE_FUNCTIONS[3],
            Self::Tester => &NODE_FUNCTIONS[4],
            Self::Docs => &NODE_FUNCTIONS[5],
        }
    }

    /// The part of `offered` this function keeps, in order; `facts` gives a tool's class and
    /// whether it only reads. Never adds a tool.
    #[must_use]
    pub fn narrow<T>(self, offered: Vec<T>, facts: impl Fn(&T) -> (ToolClass, bool)) -> Vec<T> {
        let tools = self.template().tools;
        offered
            .into_iter()
            .filter(|tool| {
                let (class, read_only) = facts(tool);
                tools.allows(class, read_only)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purpose_roles_follow_their_base_role() {
        for role in AgentModelRole::ALL {
            assert_eq!(AgentModelRole::parse(role.as_str()), Some(role));
            match role.as_base() {
                Some(base) => assert_eq!(role.base(), base),
                None => assert_ne!(AgentModelRole::from(role.base()), role),
            }
        }
        assert_eq!(AgentModelRole::Task.base(), SubagentRole::Fast);
        assert_eq!(AgentModelRole::Small.base(), SubagentRole::Fast);
        assert_eq!(AgentModelRole::Image.base(), SubagentRole::Vision);
        assert_eq!(AgentModelRole::Pdf.base(), SubagentRole::Vision);
    }

    #[test]
    fn node_functions_only_narrow_the_offered_tools() {
        let offered = [
            ("read_file", ToolClass::Read, true),
            ("edit_file", ToolClass::Edit, false),
            ("shell", ToolClass::Exec, false),
            ("fetch_url", ToolClass::Network, true),
            ("mcp__x__write", ToolClass::Network, false),
            ("get_request", ToolClass::SpanBayRead, true),
            ("send_request", ToolClass::SpanBayWrite, false),
            ("todo_write", ToolClass::Internal, true),
        ];
        for template in NODE_FUNCTIONS {
            assert_eq!(template.function.template(), &template);
            assert_eq!(
                serde_json::to_value(template.function).unwrap(),
                template.function.as_str()
            );
            let kept = template
                .function
                .narrow(offered.to_vec(), |(_, class, read_only)| {
                    (*class, *read_only)
                });
            assert!(kept.iter().all(|tool| offered.contains(tool)));
            if template.tools == ToolSubset::ReadOnly {
                assert!(kept.iter().all(|(_, _, read_only)| *read_only));
            }
        }
        let names = |function: NodeFunction| -> Vec<&str> {
            function
                .narrow(offered.to_vec(), |(_, c, r)| (*c, *r))
                .into_iter()
                .map(|(name, _, _)| name)
                .collect()
        };
        assert_eq!(
            names(NodeFunction::Reviewer),
            ["read_file", "fetch_url", "get_request", "todo_write"]
        );
        assert!(!names(NodeFunction::Tester).contains(&"edit_file"));
        assert!(names(NodeFunction::Tester).contains(&"shell"));
        assert_eq!(names(NodeFunction::Implementer).len(), offered.len());
        assert_eq!(
            names(NodeFunction::Docs),
            ["read_file", "edit_file", "get_request", "todo_write"]
        );
    }
}
