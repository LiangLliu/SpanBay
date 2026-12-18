use spanbay_core::model::hub::{HubDocument, HubDocumentSource, HubImage};

use super::*;
use crate::state::SpanBayObjectItem;

#[test]
fn splits_context_xml_blocks_from_user_authored_text_and_keeps_literal_tags() {
    let parts = vec![
        HubPart::text("Please review these two items"),
        HubPart::text(
            "<context kind=\"file\" label=\"src/router.rs:10-20\">\nfn route() {}\n</context>",
        ),
        HubPart::text(
            "<context kind=\"request\" id=\"rq_1\" label=\"Request: POST /refunds\">\nURL: /v1/refunds\n</context>",
        ),
        HubPart::text("<context kind=\"x\"> is just literal text"),
    ];
    let disp = split_user_message_parts(&parts);
    assert_eq!(
        disp.user_text,
        "Please review these two items\n<context kind=\"x\"> is just literal text"
    );
    assert_eq!(disp.mentions.len(), 2);
    assert_eq!(disp.mentions[0].kind, "file");
    assert_eq!(disp.mentions[0].label, "src/router.rs:10-20");
    assert_eq!(disp.mentions[1].kind, "request");
    assert_eq!(disp.mentions[1].id.as_deref(), Some("rq_1"));
    assert_eq!(disp.mentions[1].label, "Request: POST /refunds");
}

#[test]
fn reconstructs_queued_turn_from_structured_contexts_losslessly_on_cold_cache() {
    let ctxs = vec![
        ContextRef::Request {
            workspace_id: "ws1".into(),
            request_id: "req-post-order".into(),
        },
        ContextRef::Request {
            workspace_id: "ws1".into(),
            request_id: "req-get-order".into(),
        },
        ContextRef::History {
            workspace_id: "ws1".into(),
            history_id: "hist-502-abcdef".into(),
        },
        ContextRef::Flow {
            workspace_id: "ws1".into(),
            flow_id: "flow-checkout".into(),
        },
        ContextRef::MockServer {
            workspace_id: "ws1".into(),
            mock_server_id: "mock-billing".into(),
        },
        ContextRef::Environment {
            workspace_id: "ws1".into(),
            environment_id: "env-prod-unloaded".into(),
        },
        ContextRef::ChatSession {
            session_id: "chat-prev-unloaded".into(),
        },
        ContextRef::Folder { path: "src".into() },
        ContextRef::File {
            path: "src/router.rs".into(),
            line_start: Some(10),
            line_end: Some(20),
        },
    ];
    let item = QueuedTurn {
        id: "q1".into(),
        session_id: "s1".into(),
        ord: 0,
        parts: vec![
            HubPart::text("@POST Create Order and @GET List Orders @src/router.rs:10-20"),
            HubPart::Image {
                image: HubImage::AttachmentRef {
                    attachment_id: "att-img-1".into(),
                    media_type: "image/png".into(),
                },
                detail: None,
            },
            HubPart::Document {
                document: HubDocument {
                    media_type: "application/pdf".into(),
                    name: Some("spec.pdf".into()),
                    source: HubDocumentSource::AttachmentRef {
                        attachment_id: "att-pdf-2".into(),
                    },
                },
            },
        ],
        skills: vec!["rust-review".into()],
        contexts: ctxs
            .iter()
            .map(|c| serde_json::to_value(c).expect("serialize ContextRef"))
            .collect(),
        created_at_ms: 1,
        board_mode: Default::default(),
    };

    let draft = reconstruct_queued_turn_draft(&item, &[], &HashMap::new(), &[], &[]);
    let recovered_refs: Vec<ContextRef> = draft
        .tokens
        .iter()
        .filter_map(|t| ComposerChipMeta::from_token_id(&t.id)?.to_context_ref())
        .collect();
    for expected in &ctxs {
        assert!(
            recovered_refs.contains(expected),
            "missing context ref after cold-cache reconstruction: {expected:?}"
        );
    }
    assert_eq!(recovered_refs.len(), ctxs.len());
    // Folder `@src/` must NOT match inside `@src/router.rs:10-20`.
    let file_tok = draft
        .tokens
        .iter()
        .find(|t| t.text == "@src/router.rs:10-20")
        .expect("file token");
    let folder_tok = draft
        .tokens
        .iter()
        .find(|t| {
            ComposerChipMeta::from_token_id(&t.id)
                == Some(ComposerChipMeta::Folder { path: "src".into() })
        })
        .expect("folder token");
    assert!(
        folder_tok.end <= file_tok.start || file_tok.end <= folder_tok.start,
        "folder and file tokens must never overlap"
    );
    // Cold-cache / unmatched chips must NEVER inject synthetic human text into the user buffer.
    assert!(!draft.text.contains("req · "));
    assert!(!draft.text.contains("hist · "));
    let synth_ranges: Vec<Range<usize>> = draft
        .tokens
        .iter()
        .filter(|t| t.text == SYNTHETIC_CHIP_SENTINEL)
        .map(|t| t.start..t.end)
        .collect();
    assert_eq!(
        strip_synthetic_chip_ranges(&draft.text, &synth_ranges),
        "@POST Create Order and @GET List Orders @src/router.rs:10-20"
    );
    assert_eq!(
        draft.non_text_attachment_ids,
        vec!["att-img-1".to_owned(), "att-pdf-2".to_owned()]
    );
    // Cold-cache object refs flagged for off-thread label resolution.
    assert_eq!(draft.unresolved_refs.len(), 7);
}

#[test]
fn stale_file_results_are_not_preselected_ranked_real_and_dropped_on_dir_change() {
    let stale_files = vec![WorkspaceSearchEntry {
        path: "README.md".into(),
        kind: WorkspaceEntryKind::File,
        size: Some(512),
    }];
    let mut by_group = HashMap::new();
    by_group.insert(
        SpanBayObjectGroup::Requests,
        vec![SpanBayObjectItem {
            group: SpanBayObjectGroup::Requests,
            name: "Refunds".into(),
            http_method: Some(HttpMethod::Post),
            detail: "https://api.acme.dev/v1/refunds".into(),
            meta: ComposerChipMeta::Request {
                workspace_id: "ws1".into(),
                request_id: "rq1".into(),
                method: "POST".into(),
                name: "Refunds".into(),
                detail: "https://api.acme.dev/v1/refunds".into(),
            },
        }],
    );
    let obj_cache = CachedSpanBayObjects {
        by_group,
        ..CachedSpanBayObjects::default()
    };

    // Case A: search in-flight in same folder -> real SpanBay match beats stale file, stale is non-strong.
    let groups = rank_at_groups(&RankAtInput {
        raw_query: "refunds",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &stale_files,
        file_results_dir_prefix: None,
        search_in_flight: true,
        object_cache: Some(&obj_cache),
    });
    assert_eq!(
        groups[0].kind,
        RankedAtGroupKind::ObjectGroup(SpanBayObjectGroup::Requests)
    );
    assert!(groups[0].rows[0].strong);
    let stale_group = groups
        .iter()
        .find(|g| g.kind == RankedAtGroupKind::Files)
        .expect("stale files retained during loading");
    assert!(!stale_group.rows[0].strong);
    assert!(stale_group.rows[0].score < 0);

    // Case B: stale-only results must NOT be pre-highlighted.
    let stale_only = rank_at_groups(&RankAtInput {
        raw_query: "zzz_unknown",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &stale_files,
        file_results_dir_prefix: None,
        search_in_flight: true,
        object_cache: Some(&obj_cache),
    });
    let flags: Vec<bool> = stale_only
        .iter()
        .flat_map(|g| g.rows.iter().map(|r| r.strong))
        .collect();
    assert_eq!(
        crate::state::initial_active_index("zzz_unknown", &flags),
        None
    );

    // Case C: drilling into an empty child folder drops parent stale files immediately.
    let drilled = rank_at_groups(&RankAtInput {
        raw_query: "empty_dir/",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &stale_files,
        file_results_dir_prefix: None,
        search_in_flight: true,
        object_cache: Some(&obj_cache),
    });
    assert!(
        !drilled.iter().any(|g| matches!(
            g.kind,
            RankedAtGroupKind::InsideDir(_) | RankedAtGroupKind::Files
        )),
        "parent files must never appear under child folder header"
    );
}

#[test]
fn path_like_at_queries_search_spanbay_objects_alongside_files() {
    let mut by_group = HashMap::new();
    by_group.insert(
        SpanBayObjectGroup::Requests,
        vec![
            SpanBayObjectItem {
                group: SpanBayObjectGroup::Requests,
                name: "Create refund".into(),
                http_method: Some(HttpMethod::Post),
                detail: "https://api.acme.dev/refunds".into(),
                meta: ComposerChipMeta::Request {
                    workspace_id: "ws1".into(),
                    request_id: "rq1".into(),
                    method: "POST".into(),
                    name: "Create refund".into(),
                    detail: "https://api.acme.dev/refunds".into(),
                },
            },
            SpanBayObjectItem {
                group: SpanBayObjectGroup::Requests,
                name: "List invoices".into(),
                http_method: Some(HttpMethod::Get),
                detail: "https://api.acme.dev/v1/invoices".into(),
                meta: ComposerChipMeta::Request {
                    workspace_id: "ws1".into(),
                    request_id: "rq2".into(),
                    method: "GET".into(),
                    name: "List invoices".into(),
                    detail: "https://api.acme.dev/v1/invoices".into(),
                },
            },
        ],
    );
    let obj_cache = CachedSpanBayObjects {
        by_group,
        ..CachedSpanBayObjects::default()
    };

    for (q, expected_name) in [
        ("/refunds", "Create refund"),
        ("v1/invoices", "List invoices"),
    ] {
        let groups = rank_at_groups(&RankAtInput {
            raw_query: q,
            dir_bound: true,
            root_label: "repo",
            cat_filter: None,
            file_results: &[],
            file_results_dir_prefix: None,
            search_in_flight: false,
            object_cache: Some(&obj_cache),
        });
        assert!(
            !groups.is_empty(),
            "@{q} with bound dir must still surface SpanBay requests"
        );
        assert_eq!(groups[0].rows[0].name, expected_name);
        assert!(groups[0].rows[0].strong);
    }
}

#[test]
fn file_rows_preserve_nested_subdir_and_leading_slash_does_not_drill_root() {
    let files = vec![
        WorkspaceSearchEntry {
            path: "src/nested/deep/refunds.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(420),
        },
        WorkspaceSearchEntry {
            path: "src/lib.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(120),
        },
    ];
    let drilled = rank_at_groups(&RankAtInput {
        raw_query: "src/refunds",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &files,
        file_results_dir_prefix: Some("src/"),
        search_in_flight: false,
        object_cache: None,
    });
    assert_eq!(drilled[0].kind, RankedAtGroupKind::InsideDir("src/".into()));
    assert_eq!(
        drilled[0].rows[0].secondary, "src/nested/deep/",
        "nested subdir must not be overwritten with drill_prefix"
    );

    // `@/refunds` must NOT create an InsideDir("/") group.
    let slash_q = rank_at_groups(&RankAtInput {
        raw_query: "/refunds",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &files,
        file_results_dir_prefix: None,
        search_in_flight: false,
        object_cache: None,
    });
    assert!(
        !slash_q
            .iter()
            .any(|g| matches!(g.kind, RankedAtGroupKind::InsideDir(_))),
        "@/refunds must not be treated as InsideDir(\"/\")"
    );
}

#[test]
fn user_typed_multiline_context_tag_in_prose_is_not_swallowed() {
    use spanbay_core::model::agent::{AgentMessageMeta, AgentRole, MessageContextRef};

    // 1. Structured message: user prose literally contains a full `<context ...>` block,
    //    plus a real attached context block matching `meta.contexts`.
    let user_prose = "<context kind=\"file\" label=\"fake.rs\">\nuser pasted xml\n</context>";
    let attached = "<context kind=\"file\" label=\"src/real.rs\">\nreal body\n</context>";
    let structured_msg = AgentMessage {
        id: "m-struct".into(),
        session_id: "s1".into(),
        seq: 1,
        role: AgentRole::User,
        parts: vec![HubPart::text(user_prose), HubPart::text(attached)],
        usage: None,
        model: None,
        error: None,
        run_id: None,
        partial: false,
        cost_micro_usd: 0,
        cost_currency: None,
        meta: AgentMessageMeta {
            contexts: vec![MessageContextRef {
                kind: "file".into(),
                label: "src/real.rs".into(),
                id: None,
            }],
            ..Default::default()
        },
        attachments: Vec::new(),
        created_at_ms: 1,
    };
    let disp = split_agent_message_display(&structured_msg);
    assert_eq!(disp.user_text, user_prose);
    assert_eq!(disp.mentions.len(), 1);
    assert_eq!(disp.mentions[0].label, "src/real.rs");
    assert_eq!(structured_msg.user_visible_text(), user_prose);
    let mut reordered = structured_msg.clone();
    reordered.parts.push(HubPart::Image {
        image: HubImage::AttachmentRef {
            attachment_id: "image".into(),
            media_type: "image/png".into(),
        },
        detail: None,
    });
    assert_eq!(reordered.user_visible_text(), user_prose);
    assert_eq!(
        split_agent_message_display(&reordered).user_text,
        user_prose
    );

    // 2. Legacy message (no meta.contexts): unclosed multi-line `<context ...>\n...`,
    //    prose after `</context>`, and unknown kinds are NOT swallowed.
    let unclosed = "<context kind=\"file\" label=\"foo.rs\">\nwhy does this fail?";
    let trailing_prose = "<context kind=\"file\" label=\"foo.rs\">\ncode\n</context>\nexplain this";
    let unknown_kind = "<context kind=\"custom_tag\" label=\"foo\">\nbody\n</context>";
    let legacy_real = "<context kind=\"file\" label=\"src/ok.rs\">\nok\n</context>";
    let legacy_parts = vec![
        HubPart::text(unclosed),
        HubPart::text(trailing_prose),
        HubPart::text(unknown_kind),
        HubPart::text(legacy_real),
    ];
    let legacy_disp = split_user_message_parts(&legacy_parts);
    assert_eq!(
        legacy_disp.user_text,
        format!("{unclosed}\n{trailing_prose}\n{unknown_kind}")
    );
    assert_eq!(legacy_disp.mentions.len(), 1);
    assert_eq!(legacy_disp.mentions[0].label, "src/ok.rs");
}

#[test]
fn build_file_rows_keeps_path_strong_sorts_strong_first_stably_and_aligns_preselect() {
    let files = vec![
        WorkspaceSearchEntry {
            path: "other/xaxxxpxxxix.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(100),
        },
        WorkspaceSearchEntry {
            path: "api/xaxxxpxxxix.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(100),
        },
        WorkspaceSearchEntry {
            path: "api/zzz.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(100),
        },
        WorkspaceSearchEntry {
            path: "src/xxapi.rs".into(),
            kind: WorkspaceEntryKind::File,
            size: Some(100),
        },
    ];
    let groups = rank_at_groups(&RankAtInput {
        raw_query: "api",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &files,
        file_results_dir_prefix: None,
        search_in_flight: false,
        object_cache: None,
    });
    let rows = &groups[0].rows;
    assert_eq!(rows.len(), 4);
    // Path-strong + filename-weak (`api/xaxxxpxxxix.rs`) retains `strong = true`,
    // all strong rows sort ahead of weak rows, and equal-score strong rows preserve input order.
    assert_eq!(rows[0].id_key, "fs-api/xaxxxpxxxix.rs");
    assert!(rows[0].strong);
    assert_eq!(rows[1].id_key, "fs-api/zzz.rs");
    assert!(rows[1].strong);
    assert_eq!(rows[2].id_key, "fs-src/xxapi.rs");
    assert!(rows[2].strong);
    assert_eq!(rows[3].id_key, "fs-other/xaxxxpxxxix.rs");
    assert!(!rows[3].strong);
    let strong_flags: Vec<bool> = rows.iter().map(|r| r.strong).collect();
    assert_eq!(
        crate::state::initial_active_index("api", &strong_flags),
        Some(0)
    );

    // Weak-only matches preselect nothing (`None`).
    let weak_only = rank_at_groups(&RankAtInput {
        raw_query: "api",
        dir_bound: true,
        root_label: "repo",
        cat_filter: None,
        file_results: &files[..1],
        file_results_dir_prefix: None,
        search_in_flight: false,
        object_cache: None,
    });
    let weak_flags: Vec<bool> = weak_only[0].rows.iter().map(|r| r.strong).collect();
    assert_eq!(crate::state::initial_active_index("api", &weak_flags), None);
}

#[test]
fn plan_synthetic_chip_folds_preserves_token_on_mismatch_and_defers_for_cursor() {
    let meta = ComposerChipMeta::Request {
        workspace_id: "ws1".into(),
        request_id: "req-1".into(),
        method: "POST".into(),
        name: "/refunds".into(),
        detail: String::new(),
    };
    let synth_tok = |start: usize| PersistedDraftToken {
        start,
        end: start + SYNTHETIC_CHIP_SENTINEL.len(),
        id: meta.to_token_id(),
        text: SYNTHETIC_CHIP_SENTINEL.to_owned(),
        label: "/refunds".into(),
    };

    // 1. Typing immediately before sentinel (`hi\u{FFFC}@POST /refunds`) causes post-removal
    //    boundary mismatch (`hi@POST /refunds`) -> keep original synthetic token intact.
    let mismatch_text = format!("hi{SYNTHETIC_CHIP_SENTINEL}@POST /refunds");
    let mismatch_plan =
        plan_synthetic_chip_folds(&mismatch_text, &[synth_tok(2)], mismatch_text.len());
    assert!(!mismatch_plan.folded_any);
    assert!(!mismatch_plan.deferred_for_cursor);
    assert_eq!(mismatch_plan.text, mismatch_text);
    assert_eq!(mismatch_plan.tokens.len(), 1);
    assert_eq!(mismatch_plan.tokens[0].id, meta.to_token_id());

    // 2. Caret strictly inside `@POST /refunds` defers fold without mutating; once caret exits,
    //    fold commits cleanly and adjusts cursor.
    let ready_text = format!("{SYNTHETIC_CHIP_SENTINEL}@POST /refunds check");
    let inside_plan = plan_synthetic_chip_folds(&ready_text, &[synth_tok(0)], 3 + 5);
    assert!(!inside_plan.folded_any);
    assert!(inside_plan.deferred_for_cursor);
    assert_eq!(inside_plan.text, ready_text);
    assert_eq!(inside_plan.tokens.len(), 1);

    let outside_plan = plan_synthetic_chip_folds(&ready_text, &[synth_tok(0)], ready_text.len());
    assert!(outside_plan.folded_any);
    assert!(!outside_plan.deferred_for_cursor);
    assert_eq!(outside_plan.text, "@POST /refunds check");
    assert_eq!(outside_plan.cursor, "@POST /refunds check".len());
    assert_eq!(outside_plan.tokens.len(), 1);
    assert_eq!(outside_plan.tokens[0].start, 0);
    assert_eq!(outside_plan.tokens[0].end, "@POST /refunds".len());

    // 3. Copy helper strips sentinel from mixed text and copies chip label when chip-only.
    assert_eq!(
        format_composer_copy_text(&ready_text, &[synth_tok(0)], 0..ready_text.len()),
        Some("@POST /refunds check".to_owned())
    );
    assert_eq!(
        format_composer_copy_text(
            &ready_text,
            &[synth_tok(0)],
            0..SYNTHETIC_CHIP_SENTINEL.len()
        ),
        Some("/refunds".to_owned())
    );
    assert_eq!(
        bare_synthetic_sentinel_ranges(&format!("a{SYNTHETIC_CHIP_SENTINEL}b"), &[]),
        vec![1..4]
    );
}
