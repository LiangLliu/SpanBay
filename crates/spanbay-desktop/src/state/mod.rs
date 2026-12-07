//! Headless, UI-framework-agnostic application ViewModels, routing, command palette engine,
//! and stream reducers.

pub mod chat_reducer;
pub mod composer_triggers;
pub mod composer_triggers_at;
pub mod composer_triggers_data;
pub mod flow_graph;
pub mod mcp_settings;
pub mod models_settings;
pub mod palette;
pub mod process_graph;
pub mod run_graph;
pub mod shell;
pub mod tool_trace;
pub mod turn_view;

pub use chat_reducer::{
    ApprovalResolution, BatchEffects, ChatNotice, ChatThreadState, LiveApproval, LiveCostPause,
    LiveFileChange, LiveSubagent, LiveSubagentTool, LiveToolCall, LiveToolMeta, RunError, RunMeter,
    decode_inline_image, is_pending_placeholder_parts, provisional_run_summary,
};
pub use composer_triggers::{
    ActiveTrigger, ComposerChipMeta, DismissedTrigger, FILE_INLINE_LIMIT_BYTES, ParsedAtQuery,
    RankedSlashGroup, RankedSlashRow, SlashActionId, SlashActionInput, SlashCandidateKind,
    SlashGroupId, SlashSkillInput, SpanBayObjectGroup, TriggerKind, TriggerMatch,
    context_ref_cache_key, disambiguate_file_labels, elide_middle_dir, format_at_drill_in_token,
    format_kib, format_line_range, initial_active_index, is_trigger_left_boundary,
    match_text_indices, parse_at_query, parse_trigger_token,
    parse_trigger_token_allowing_trailing_space, rank_slash_groups, sanitize_token_field,
    score_candidate, split_file_path, unescape_at_query,
};
pub use composer_triggers_at::{
    RankAtInput, RankedAtGroup, RankedAtGroupKind, RankedAtRow, RankedAtRowKind,
    ReconstructedQueuedDraft, SYNTHETIC_CHIP_SENTINEL, SyntheticFoldPlan, UserMessageDisplay,
    UserMessageMention, bare_synthetic_sentinel_ranges, find_unoccupied_bounded,
    format_composer_copy_text, parse_context_block, plan_synthetic_chip_folds, rank_at_groups,
    reconstruct_queued_turn_draft, short_ref_id, split_agent_message_display,
    split_user_message_parts, strip_synthetic_chip_ranges,
};
pub use composer_triggers_data::{
    CachedSpanBayObjects, SpanBayObjectItem, load_spanbay_objects_snapshot,
    resolve_context_ref_metas, search_spanbay_objects,
};
pub use flow_graph::{
    FLOW_CARD_ALERT_H, FLOW_CARD_H, FLOW_CARD_W, FLOW_COND_W, FLOW_JOIN_H, FLOW_JOIN_W,
    FlowGraphLayout, FlowGraphNode, FlowOverlaySource, FlowStepRunOverlay, FlowViewMode,
    build_flow_graph_layout, effective_flow_layout_policy,
};
pub use mcp_settings::{
    DEFAULT_MCP_TIMEOUT_S, McpEditMode, McpJsonSecretMask, McpModal, McpPageRoute,
    McpSecretSlotKind, McpStdioConfirmInfo, McpTransportKind, McpValidationError,
    apply_mcp_status_event, export_detail_editor_json, export_redacted_mcp_json,
    filter_mcp_servers, format_command_display, is_secret_placeholder, is_valid_optional_cwd,
    is_valid_remote_url, join_args_display, parse_mcp_detail_json, parse_mcp_editor_json,
    parse_timeout_seconds, split_command_line, stdio_confirm_info, transport_summary,
    try_auto_split_command,
};
pub use models_settings::{
    CustomModelFormDraft, DEFAULT_MODELS_PAGE_SIZE, MODELS_SEARCH_DEBOUNCE_MS, ModelDetailTarget,
    ModelsRoute, ModelsScope, ModelsSettingsState, ModelsValidationError, PriceBadgeTone,
    PriceField, PricingFormDraft, RowPriceSummary, SearchDebounceState, TokenLimitField,
    UnlistedFilterCache, UnlistedMappingDraft, UnlistedPriceFilter, UnlistedProviderFacet,
    currency_symbol, format_ago, format_cache_pair, format_effective_price,
    format_effective_source, format_money, format_next_due, format_opt_price_input,
    format_row_price_summary, format_sync_error, format_tokens_compact, format_ymd,
    parse_custom_model_draft, parse_opt_price, parse_opt_token_limit, parse_pricing_draft,
};
pub use palette::{
    PaletteAction, PaletteCategory, PaletteDynamicItems, PaletteEngine, PaletteItem,
    contains_ascii_case_insensitive, contains_case_insensitive,
};
pub use process_graph::{
    AlignmentGuide, CrossAlignment, DataFlowVisibility, GuideOrientation, LayoutDirection,
    LayoutPolicy, PositionedLaneBand, PositionedPort, PositionedProcessNode, PositionedStageTrack,
    ProcessEdgeKind, ProcessEdgeLayer, ProcessEdgeSpec, ProcessEdgeTone, ProcessGraphGeometry,
    ProcessGraphInput, ProcessLaneSpec, ProcessNodeSpec, ProcessNodeStatus, ProcessPortDirection,
    ProcessPortSpec, ProcessTimingPhase, RoutedProcessEdge, hit_test_lane, layout_process_graph,
    snap_drag_position,
};
pub use run_graph::{
    ExecutionGraphLayout, FallbackGraphSelection, GRAPH_GROUP_TAB_H, GRAPH_MAX_INLINE_MEMBERS,
    GRAPH_MEMBER_ROW_H, GRAPH_NODE_W, GRAPH_OVERFLOW_ROW_H, GraphBuildLabels, GraphEdge,
    GraphEdgeTone, GraphNode, GraphNodeKind, GraphNodeMember, GraphNodePayload, GraphNodeStatus,
    GraphStageHeader, PositionedNode, RunViewMode, SelectedGraphTarget, aggregate_statuses,
    build_graph_from_topology_with_policy, build_plan_preview_graph, has_structured_task_graph,
    is_blocked_decider, is_graph_available, layout_dag_nodes_with_policy, map_audit_tool_state,
    map_run_status, map_todo_status, map_tool_call_status, map_tool_status,
    select_default_view_mode, synthesize_fallback_node,
};
pub use shell::{
    EnvironmentResourceTarget, NavGroup, NavModule, SettingsGroup, SettingsSection, ShellState,
    ToastKind, ToastMessage, UtilityDialog,
};
pub use tool_trace::{
    CodePreviewLine, INLINE_PREVIEW_MAX_LINES, PlanOutcome, PlanOutcomeKind, ToolCategory,
    ToolInlineMetric, ToolPreviewBody, ToolTracePresentation, classify_tool,
    clean_tool_output_for_modal, format_human_bytes, format_mcp_tool_name, format_tool_trace,
    plan_outcome,
};
pub use turn_view::{
    AssistantTurnView, ExploreGroupView, ThreadTurnEntry, TranscriptDensity, TurnActivityItem,
    TurnFileChangeSummary, TurnFoldStats, TurnMetricsSummary, TurnToolCallItem, TurnViewCache,
    build_thread_turn_entries, compute_saved_call_status, extract_inline_thinking_text,
    extract_message_reasoning_parts, is_readonly_explore_tool, is_search_explore_tool,
};
