use super::*;

fn spec(name: &str, class: ToolClass, source: ToolSource, read_only: bool) -> ToolSpec {
    ToolSpec {
        name: name.to_owned(),
        description: String::new(),
        input_schema: serde_json::json!({"type": "object"}),
        read_only,
        destructive: false,
        source,
        class,
        parallel_safe: read_only,
    }
}

#[test]
fn only_calls_whose_effect_is_known_may_run_again_after_a_restart() {
    let builtin = ToolSource::Builtin;
    let mcp = ToolSource::Mcp {
        server_id: "s".to_owned(),
    };
    let cases = [
        (
            spec("read_file", ToolClass::Read, builtin.clone(), true),
            ReplayClass::Pure,
        ),
        (
            spec("fetch_url", ToolClass::Network, builtin.clone(), true),
            ReplayClass::Pure,
        ),
        (
            spec("shell", ToolClass::Exec, builtin.clone(), false),
            ReplayClass::SideEffect,
        ),
        (
            spec("shell_output", ToolClass::Exec, builtin.clone(), true),
            ReplayClass::Pure,
        ),
        (
            spec(
                "send_request",
                ToolClass::SpanBayWrite,
                builtin.clone(),
                false,
            ),
            ReplayClass::SideEffect,
        ),
        (
            spec(
                "create_request",
                ToolClass::SpanBayWrite,
                builtin.clone(),
                false,
            ),
            ReplayClass::SideEffect,
        ),
        (
            spec("board_create", ToolClass::Internal, builtin.clone(), false),
            ReplayClass::SideEffect,
        ),
        (
            spec(
                "board_propose_change",
                ToolClass::Internal,
                builtin.clone(),
                false,
            ),
            ReplayClass::SideEffect,
        ),
        (
            spec("write_file", ToolClass::Edit, builtin.clone(), false),
            ReplayClass::Journaled,
        ),
        (
            spec("edit_file", ToolClass::Edit, builtin.clone(), false),
            ReplayClass::Journaled,
        ),
        (
            spec("delete_file", ToolClass::Edit, builtin.clone(), false),
            ReplayClass::Journaled,
        ),
        (
            spec("move_file", ToolClass::Edit, builtin.clone(), false),
            ReplayClass::Journaled,
        ),
        (
            spec("task", ToolClass::Internal, builtin.clone(), true),
            ReplayClass::Delegated,
        ),
        (
            spec("ask_user", ToolClass::Internal, builtin.clone(), true),
            ReplayClass::Gate,
        ),
        (
            spec("submit_plan", ToolClass::Internal, builtin, true),
            ReplayClass::Gate,
        ),
        // An MCP tool is pure only when its read-only hint is in force.
        (
            spec("mcp__s__get", ToolClass::Read, mcp.clone(), true),
            ReplayClass::Pure,
        ),
        (
            spec("mcp__s__list", ToolClass::Read, mcp, false),
            ReplayClass::SideEffect,
        ),
    ];
    for (spec, expected) in cases {
        assert_eq!(ReplayClass::of(&spec), expected, "{}", spec.name);
    }
}
