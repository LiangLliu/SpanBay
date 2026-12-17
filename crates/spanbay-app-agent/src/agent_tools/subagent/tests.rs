use serde_json::json;

use super::*;

fn brief(arguments: &Value) -> Result<TaskBrief, String> {
    TaskBrief::parse(arguments).map_err(|error| error.message().to_owned())
}

#[test]
fn arguments_are_checked_and_the_kind_defaults_to_general() {
    let parsed = brief(&json!({"description": "  Find callers ", "prompt": " look "})).unwrap();
    assert_eq!(parsed.description, "Find callers");
    assert_eq!(parsed.prompt, "look");
    assert_eq!(parsed.kind, SubagentKind::General);
    let explore = brief(&json!({"description": "abc", "prompt": "p", "kind": "explore"})).unwrap();
    assert_eq!(explore.kind, SubagentKind::Explore);

    assert!(
        brief(&json!({"description": "ab", "prompt": "p"}))
            .unwrap_err()
            .contains("3 to 60")
    );
    let long = "x".repeat(MAX_DESCRIPTION_CHARS + 1);
    assert!(brief(&json!({"description": long, "prompt": "p"})).is_err());
    assert!(
        brief(&json!({"description": "abc", "prompt": "  "}))
            .unwrap_err()
            .contains("1 to 16000")
    );
    let huge = "x".repeat(MAX_PROMPT_CHARS + 1);
    assert!(brief(&json!({"description": "abc", "prompt": huge})).is_err());
    assert!(brief(&json!({"description": "abc", "prompt": "p", "kind": "root"})).is_err());
    assert!(brief(&json!({"prompt": "p"})).is_err());
}

#[test]
fn the_result_is_the_childs_answer_or_why_it_stopped() {
    let report = |end, text: &str| {
        ChildReport {
            end,
            text: text.to_owned(),
            origin: None,
            session_id: None,
            facts: RunFacts::default(),
        }
        .into_output()
    };
    let done = report(ChildEnd::Completed, "the answer");
    assert!(!done.is_error && done.external);
    assert_eq!(done.text_content(), format!("{REPORT_PREFIX}\nthe answer"));
    let blank = report(ChildEnd::Completed, " ");
    assert!(!blank.is_error && !blank.external);

    let cancelled = report(ChildEnd::Cancelled, "half");
    assert!(cancelled.is_error && !cancelled.external);
    assert_eq!(cancelled.text_content(), "Cancelled by the user.");

    for (end, reason) in [
        (ChildEnd::StepLimit, "step limit"),
        (ChildEnd::CostLimit, "cost limit"),
        (ChildEnd::ContextFull, "context limit"),
        (ChildEnd::Failed("boom".into()), "boom"),
    ] {
        let output = report(end, "partial text");
        assert!(output.is_error);
        let text = output.text_content();
        assert!(text.starts_with("Sub-agent stopped: "), "{text}");
        assert!(text.contains(reason), "{text}");
        assert!(
            text.ends_with(&format!("Partial result: {REPORT_PREFIX}\npartial text")),
            "{text}"
        );
    }
    assert!(
        report(ChildEnd::StepLimit, "")
            .text_content()
            .ends_with("Partial result: none")
    );
}

#[test]
fn the_tool_is_internal_and_runs_alongside_its_siblings() {
    let tool = TaskTool::new(&[]);
    let spec = tool.spec();
    assert_eq!(spec.name, "task");
    assert_eq!(spec.class, ToolClass::Internal);
    assert!(spec.read_only && spec.parallel_safe);
    // Without roles the schema is the one before roles existed.
    assert!(spec.input_schema["properties"].get("role").is_none());
    assert!(spec.input_schema["properties"].get("images").is_none());
}

#[test]
fn only_the_roles_with_a_model_are_offered_and_images_come_with_vision() {
    let tool = TaskTool::new(&[SubagentRole::Fast, SubagentRole::Deep]);
    let properties = &tool.spec().input_schema["properties"];
    assert_eq!(properties["role"]["enum"], json!(["fast", "deep"]));
    assert!(properties.get("images").is_none());
    assert!(
        tool.spec()
            .description
            .contains("explore job without `role` uses fast")
    );
    let seeing = TaskTool::new(&[SubagentRole::Vision]);
    assert_eq!(
        seeing.spec().input_schema["properties"]["role"]["enum"],
        json!(["vision"])
    );
    assert!(
        seeing.spec().input_schema["properties"]
            .get("images")
            .is_some()
    );
    assert!(!seeing.spec().description.contains("uses fast"));
}

#[test]
fn the_role_is_the_one_asked_for_fast_for_an_explore_job_else_the_task_role() {
    let roles = |value: Value| serde_json::from_value::<RoleModels>(value).unwrap();
    let all = roles(json!({"fast": "p/f", "deep": "p/d", "vision": "p/v"}));
    let role_of = |args: Value, configured: &RoleModels| {
        brief(&args)
            .unwrap()
            .effective_role(configured)
            .map_err(|error| error.message().to_owned())
    };
    let base = json!({"description": "abc", "prompt": "p"});
    // The task role follows fast.
    assert_eq!(role_of(base.clone(), &all), Ok(Some(AgentModelRole::Task)));
    assert_eq!(role_of(base, &roles(json!({"deep": "p/d"}))), Ok(None));
    let explore = json!({"description": "abc", "prompt": "p", "kind": "explore"});
    assert_eq!(
        role_of(explore.clone(), &all),
        Ok(Some(AgentModelRole::Fast))
    );
    assert_eq!(
        role_of(explore, &roles(json!({"task": "p/t"}))),
        Ok(Some(AgentModelRole::Task))
    );
    let deep = json!({"description": "abc", "prompt": "p", "kind": "explore", "role": "deep"});
    assert_eq!(role_of(deep.clone(), &all), Ok(Some(AgentModelRole::Deep)));
    assert!(
        role_of(deep, &roles(json!({"fast": "p/f"})))
            .unwrap_err()
            .contains("no model")
    );
}

#[test]
fn images_belong_to_a_vision_job_and_are_deduplicated() {
    let images = brief(&json!({
        "description": "abc", "prompt": "p", "role": "vision", "images": ["a", " a ", "b", ""]
    }))
    .unwrap();
    assert_eq!(images.images, ["a", "b"]);
    assert!(
        brief(&json!({"description": "abc", "prompt": "p", "images": ["a"]}))
            .unwrap_err()
            .contains("role \"vision\"")
    );
    let many: Vec<String> = (0..=MAX_IMAGES).map(|n| n.to_string()).collect();
    assert!(
        brief(&json!({"description": "abc", "prompt": "p", "role": "vision", "images": many}))
            .is_err()
    );
}

#[test]
fn a_child_with_a_role_names_it_on_the_first_line() {
    let output = ChildReport {
        end: ChildEnd::Completed,
        text: "found it".to_owned(),
        origin: Some("[fast · p/m · USD 0.0021]".to_owned()),
        session_id: Some("as_child1".to_owned()),
        facts: RunFacts::default(),
    }
    .into_output();
    assert_eq!(
        output.text_content(),
        format!("[agent_id: as_child1]\n[fast · p/m · USD 0.0021]\n{REPORT_PREFIX}\nfound it")
    );
}

#[test]
fn child_report_renders_host_facts_after_report_prefix_and_marks_external() {
    use spanbay_model::agent::FileChangeStatus;
    use spanbay_model::agent::board::{ChangedFileFact, ChangedFileKind, CommandFacts};

    let output = ChildReport {
        end: ChildEnd::Completed,
        text: "done".to_owned(),
        origin: None,
        session_id: Some("as_child".to_owned()),
        facts: RunFacts {
            changed_files: vec![ChangedFileFact {
                path: "src/main.rs".to_owned(),
                kind: ChangedFileKind::Edit,
                added: 3,
                removed: 1,
                status: FileChangeStatus::Pending,
            }],
            commands: Some(CommandFacts {
                count: 1,
                failed: 0,
                last_exit_code: Some(0),
                last_command: Some("cargo test".to_owned()),
            }),
            ..RunFacts::default()
        },
    }
    .into_output();
    assert!(output.external);
    let text = output.text_content();
    assert!(text.contains(REPORT_PREFIX), "{text}");
    assert!(text.contains("<node_facts source=\"subagent\""), "{text}");
    assert!(text.contains("src/main.rs (edit +3 -1)"), "{text}");
    assert!(
        text.contains("Commands: 1 run, 0 failed, last exit 0"),
        "{text}"
    );
    let prefix_at = text.find(REPORT_PREFIX).unwrap();
    let facts_at = text.find("<node_facts ").unwrap();
    let body_at = text.rfind("\ndone").unwrap();
    assert!(prefix_at < facts_at && facts_at < body_at, "{text}");

    // Even when a sub-agent writes no prose answer, host facts keep external=true.
    let silent = ChildReport {
        end: ChildEnd::Completed,
        text: String::new(),
        origin: None,
        session_id: None,
        facts: RunFacts {
            commands: Some(CommandFacts {
                count: 1,
                failed: 1,
                last_exit_code: Some(1),
                last_command: None,
            }),
            ..RunFacts::default()
        },
    }
    .into_output();
    assert!(silent.external);
    assert!(
        silent
            .text_content()
            .contains("<node_facts source=\"subagent\"")
    );
}

#[test]
fn resume_id_is_trimmed_and_validated() {
    let parsed = brief(&json!({
        "description": "Follow up",
        "prompt": "check line 12",
        "resume": "  as_child_42  "
    }))
    .unwrap();
    assert_eq!(parsed.resume.as_deref(), Some("as_child_42"));
    assert!(
        brief(&json!({
            "description": "Follow up",
            "prompt": "check line 12",
            "resume": "   "
        }))
        .unwrap()
        .resume
        .is_none()
    );
    let too_long = "x".repeat(MAX_RESUME_ID_CHARS + 1);
    assert!(
        brief(&json!({
            "description": "Follow up",
            "prompt": "check",
            "resume": too_long
        }))
        .is_err()
    );
}
