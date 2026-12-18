use super::*;

#[test]
fn trigger_boundary_accepts_valid_positions_and_rejects_false_positives() {
    // Valid positions: line start, after space, after newline, after opening brackets, after chip.
    let t = parse_trigger_token("/", 1, &[]).expect("line start slash");
    assert_eq!(t.kind, TriggerKind::Slash);
    assert_eq!(t.query, "");
    assert_eq!(t.range, 0..1);

    let t = parse_trigger_token("check @router", 13, &[]).expect("after space");
    assert_eq!(t.kind, TriggerKind::At);
    assert_eq!(t.query, "router");
    assert_eq!(t.range, 6..13);

    let t = parse_trigger_token("line1\n/plan", 11, &[]).expect("after newline");
    assert_eq!(t.kind, TriggerKind::Slash);
    assert_eq!(t.query, "plan");
    assert_eq!(t.range, 6..11);

    for (input, expected_q, expected_start) in [
        ("(@router.rs", "router.rs", 1),
        ("[/rev", "rev", 1),
        ("{@env", "env", 1),
        ("fn(@src/lib.rs", "src/lib.rs", 3),
    ] {
        let tok = parse_trigger_token(input, input.len(), &[])
            .unwrap_or_else(|| panic!("expected trigger in {input:?}"));
        assert_eq!(tok.query, expected_q);
        assert_eq!(tok.range.start, expected_start);
    }

    // Immediately following an inline atomic chip without whitespace.
    let chip_text = "/rust-review@router";
    let chip_range = 0..12;
    let tok = parse_trigger_token(
        chip_text,
        chip_text.len(),
        std::slice::from_ref(&chip_range),
    )
    .expect("after chip");
    assert_eq!(tok.kind, TriggerKind::At);
    assert_eq!(tok.query, "router");
    assert_eq!(tok.range, 12..19);

    // Rejections: space after trigger, mid-word, URLs, paths with second `/`.
    for bad in [
        "/ ",
        "@ ",
        "/ foo",
        "@ bar",
        "import \"@scope/pkg\"",
        "user@example.com",
        "path=/usr/bin",
        "https://example.com",
        "http://localhost:8080",
        "/usr/bin",
        "foo/bar",
    ] {
        assert!(
            parse_trigger_token(bad, bad.len(), &[]).is_none(),
            "must not trigger for {bad:?}"
        );
    }

    // Trigger right before a space (caret between `/` and ` `) must not trigger.
    assert!(parse_trigger_token("/ foo", 1, &[]).is_none());
    assert!(parse_trigger_token("@ bar", 1, &[]).is_none());
}

#[test]
fn tracks_occurrence_index_for_esc_dismissal() {
    let text = "/rev and /rev";
    let second = parse_trigger_token(text, text.len(), &[]).expect("second /rev");
    let dismissed = DismissedTrigger::from_active(&second);
    assert!(dismissed.matches(&second));

    let edited = "/rev and /revi";
    let after_edit = parse_trigger_token(edited, edited.len(), &[]).expect("edited");
    assert!(!dismissed.matches(&after_edit));
}

#[test]
fn parses_at_query_line_ranges_and_rejects_invalid_ranges() {
    let q = parse_at_query("src/router.rs:10-20");
    assert_eq!(q.search_query, "src/router.rs");
    assert_eq!(q.dir_prefix.as_deref(), Some("src/"));
    assert_eq!(q.line_start, Some(10));
    assert_eq!(q.line_end, Some(20));
    assert_eq!(q.range_display.as_deref(), Some("10-20"));

    let single = parse_at_query("router.rs:42");
    assert_eq!(single.search_query, "router.rs");
    assert_eq!(single.line_start, Some(42));
    assert_eq!(single.line_end, Some(42));
    assert_eq!(single.range_display.as_deref(), Some("42"));

    // Invalid: trailing colon, open-ended range, 0-based, reversed, leading `+`, non-numeric, empty path.
    for raw in [
        "router.rs:",
        "router.rs:10-",
        "router.rs:0",
        "router.rs:20-10",
        "router.rs:+10",
        "router.rs:+10-20",
        "router.rs:10-+20",
        "router.rs:abc",
        ":10-20",
    ] {
        let bad = parse_at_query(raw);
        assert_eq!(bad.line_start, None, "must ignore invalid range in {raw}");
        assert_eq!(bad.line_end, None, "must ignore invalid range in {raw}");
        assert_eq!(bad.search_query, raw);
    }
}

#[test]
fn ranks_slash_groups_fixed_when_empty_and_lifts_best_group_on_query() {
    let actions = vec![
        SlashActionInput {
            id: SlashActionId::NewChat,
            name: "New chat".into(),
            description: "Start fresh".into(),
            aliases: "new clear".into(),
        },
        SlashActionInput {
            id: SlashActionId::OpenReview,
            name: "Open review".into(),
            description: "Toggle diff panel".into(),
            aliases: "open-review review diff".into(),
        },
    ];
    let skills = vec![
        SlashSkillInput {
            name: "rust-review".into(),
            description: "Rust checklist".into(),
        },
        SlashSkillInput {
            name: "i18n-sync".into(),
            description: "Locale sync".into(),
        },
    ];

    // Empty query keeps Actions above Skills.
    let empty = rank_slash_groups("", &actions, &skills);
    assert_eq!(empty.len(), 2);
    assert_eq!(empty[0].id, SlashGroupId::Actions);
    assert_eq!(empty[1].id, SlashGroupId::Skills);

    // Query `/rev` lifts Skills group (`rust-review`) above Actions (`Open review`).
    let rev = rank_slash_groups("rev", &actions, &skills);
    assert_eq!(rev.len(), 2);
    assert_eq!(rev[0].id, SlashGroupId::Skills);
    assert_eq!(rev[0].rows[0].display_name, "/rust-review");
    assert_eq!(rev[0].rows[0].highlight_indices, vec![6, 7, 8]);
    assert!(rev[0].rows[0].strong);

    // Weak-only scattered subsequence produces no pre-highlight.
    let weak = rank_slash_groups("rtk", &actions, &skills);
    let flags: Vec<bool> = weak
        .iter()
        .flat_map(|g| g.rows.iter().map(|r| r.strong))
        .collect();
    assert_eq!(initial_active_index("rtk", &flags), None);
}

#[test]
fn elides_middle_dirs_and_disambiguates_same_name_files() {
    assert_eq!(
        elide_middle_dir("crates/spanbay-app-agent/src/agent_service", 34),
        "crates/…/src/agent_service"
    );
    assert_eq!(elide_middle_dir("src/llm", 34), "src/llm");

    let labels = disambiguate_file_labels(&[
        (0, "crates/spanbay-store/src/storage/a/mod.rs"),
        (1, "crates/spanbay-store/src/storage/b/mod.rs"),
        (2, "crates/spanbay-core/src/llm/router.rs"),
    ]);
    assert_eq!(
        labels,
        vec![
            (0, "a/mod.rs".into()),
            (1, "b/mod.rs".into()),
            (2, "router.rs".into()),
        ]
    );
}

#[test]
fn parse_trigger_token_validates_misaligned_utf8_and_out_of_bounds_token_ranges() {
    // CJK chars are 3 bytes each; pass mid-char and out-of-bounds token ranges.
    let text = "中文测试 @router.rs";
    let bad_ranges = vec![1..2, 2..5, 0..999, 100..200];
    let tok = parse_trigger_token(text, text.len(), &bad_ranges).expect("valid @ after CJK");
    assert_eq!(tok.kind, TriggerKind::At);
    assert_eq!(tok.query, "router.rs");
    // Mid-char cursor_byte returns None without panicking.
    assert!(parse_trigger_token(text, 1, &bad_ranges).is_none());
}

#[test]
fn trigger_right_boundary_esc_dismiss_survival_and_escaped_space_dirs() {
    // Caret mid-path or mid-word must not open.
    assert!(parse_trigger_token("/usr/local/bin", 4, &[]).is_none());
    assert!(parse_trigger_token("@router.rs", 4, &[]).is_none());
    assert!(parse_trigger_token("@router.rs", 7, &[]).is_none());
    // Closing punctuation right after caret IS a valid end boundary.
    let tok = parse_trigger_token("(@router.rs)", 11, &[]).expect("before )");
    assert_eq!(tok.query, "router.rs");

    // Esc-dismiss survives appending `)` and moving left by one, clears only when token edits.
    let active = parse_trigger_token("/plan", 5, &[]).expect("/plan");
    let dismissed = DismissedTrigger::from_active(&active);
    assert!(dismissed.still_present_in("/plan)"));
    let after_paren_left = parse_trigger_token("/plan)", 5, &[]).expect("/plan before )");
    assert!(dismissed.matches(&after_paren_left));
    assert!(parse_trigger_token("/plan)", 4, &[]).is_none());
    assert!(!dismissed.still_present_in("/pla)"));

    // Dir names with spaces round-trip via escaped `\ ` and quoted `@"..."`.
    let drill = format_at_drill_in_token("My Docs");
    assert_eq!(drill, "@My\\ Docs/");
    let active_dir = parse_trigger_token(&drill, drill.len(), &[]).expect("escaped dir");
    assert_eq!(active_dir.kind, TriggerKind::At);
    let parsed = parse_at_query(&active_dir.query);
    assert_eq!(parsed.search_query, "My Docs/");
    assert_eq!(parsed.dir_prefix.as_deref(), Some("My Docs/"));

    let with_file = "@My\\ Docs/notes.md:10-20";
    let active_file = parse_trigger_token(with_file, with_file.len(), &[]).expect("escaped file");
    let parsed_file = parse_at_query(&active_file.query);
    assert_eq!(parsed_file.search_query, "My Docs/notes.md");
    assert_eq!(parsed_file.line_start, Some(10));
    assert_eq!(parsed_file.line_end, Some(20));

    let quoted = "@\"My Docs/\"";
    let active_quoted = parse_trigger_token(quoted, quoted.len(), &[]).expect("quoted dir");
    assert_eq!(
        parse_at_query(&active_quoted.query).search_query,
        "My Docs/"
    );
}

#[test]
fn ranking_strong_title_beats_weak_desc_zh_new_ranks_first_no_double_slug_or_cross_field() {
    let zh_actions = vec![
        SlashActionInput {
            id: SlashActionId::NewChat,
            name: "新建对话".into(),
            description: "开启空白对话并保留当前绑定".into(),
            aliases: "new clear xinjian 新建".into(),
        },
        SlashActionInput {
            id: SlashActionId::PlanMode,
            name: "计划".into(),
            description: "仅分析与规划方案".into(),
            aliases: "plan jihua 计划".into(),
        },
        SlashActionInput {
            id: SlashActionId::OpenReview,
            name: "打开审查".into(),
            description: "开关右侧代码改动审查面板".into(),
            aliases: "open-review review diff shencha 审查".into(),
        },
    ];
    let skills = vec![
        SlashSkillInput {
            name: "new-endpoint".into(),
            description: "Scaffold a new endpoint".into(),
        },
        SlashSkillInput {
            name: "unrelated".into(),
            description: "Mentions new and alpha beta in description".into(),
        },
    ];

    // `/new` in zh must rank 新建对话 first via exact English command slug.
    let new_hits = rank_slash_groups("new", &zh_actions, &skills);
    assert_eq!(new_hits[0].id, SlashGroupId::Actions);
    assert_eq!(
        new_hits[0].rows[0].kind,
        SlashCandidateKind::Action(SlashActionId::NewChat)
    );
    assert!(new_hits[0].rows[0].strong);

    // Slug must not be concatenated twice: `/oo`, `/pp` must not hit `open-review`/`plan`,
    // and `/nn` must not hit `NewChat` when aliases do not themselves contain two `n`s.
    for bogus in ["oo", "pp"] {
        let hits = rank_slash_groups(bogus, &zh_actions, &[]);
        assert!(
            hits.is_empty(),
            "/{bogus} must not falsely match duplicated slug/aliases: {hits:?}"
        );
    }
    let en_new = vec![SlashActionInput {
        id: SlashActionId::NewChat,
        name: "New chat".into(),
        description: "Start fresh".into(),
        aliases: "new clear".into(),
    }];
    assert!(
        rank_slash_groups("nn", &en_new, &[]).is_empty(),
        "/nn must not falsely match duplicated `new` slug"
    );

    // Strong title beats weak description, and weak-only description is not pre-highlighted.
    let strong_title = score_candidate("alpha", "alpha-tool", "", false).expect("title hit");
    let desc_only =
        score_candidate("alpha", "other", "uses alpha in description", false).expect("desc hit");
    assert!(strong_title.strong);
    assert!(!desc_only.strong);
    assert!(strong_title.score > desc_only.score);
    assert_eq!(initial_active_index("alpha", &[desc_only.strong]), None);

    // No cross-field fuzzy matches spanning title + keywords.
    assert!(score_candidate("ab", "alpha", "beta", true).is_none());
    assert!(crate::state::palette::fuzzy_score("ab", "alpha", "beta").is_none());
}

#[test]
fn disambiguate_file_labels_never_drops_control_chars_or_empty_paths() {
    let labels = disambiguate_file_labels(&[
        (0, "a/\tmod.rs"),
        (1, "b/\nmod.rs"),
        (2, ""),
        (3, "/"),
        (4, "\u{2028}\t"),
    ]);
    assert_eq!(labels.len(), 5);
    for (idx, lbl) in &labels {
        assert!(!lbl.is_empty(), "chip {idx} label must never be empty");
        assert!(
            !lbl.chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')),
            "chip {idx} label {lbl:?} must not contain control chars"
        );
    }
}

#[test]
fn parse_at_query_excludes_hosts_and_ip_ports_from_line_ranges() {
    for host in [
        "127.0.0.1:4020",
        "10.0.0.1:8080",
        "localhost:3000",
        "api.acme.dev:443",
        "[::1]:8080",
        "http://127.0.0.1:4020",
    ] {
        let parsed = parse_at_query(host);
        assert_eq!(
            parsed.line_start, None,
            "{host} must not parse as line range"
        );
        assert_eq!(parsed.line_end, None, "{host} must not parse as line range");
        assert_eq!(parsed.search_query, host);
    }
}

#[test]
fn trigger_boundaries_table_driven_brackets_double_at_fullwidth_and_esc_survival() {
    type BoundaryCase<'a> = (&'a str, usize, Option<(TriggerKind, &'a str, usize)>);
    let cases: &[BoundaryCase<'_>] = &[
        // Esc + typing `)` leaves caret after `)` -> must NOT trigger.
        ("/plan)", 6, None),
        ("(/plan)", 7, None),
        // `(@foo)` with caret after `)` -> must NOT trigger; before `)` -> triggers.
        ("(@foo)", 6, None),
        ("(@foo)", 5, Some((TriggerKind::At, "foo", 1))),
        ("[@foo]", 6, None),
        ("{@foo}", 6, None),
        // `@@foo` and `@@` -> `@` preceded by `@` must NOT trigger.
        ("@@foo", 5, None),
        ("@@", 2, None),
        ("(@@foo", 6, None),
        ("check @@foo", 11, None),
        // `(` inside the token after the trigger start (`fn(@file(1).rs`).
        (
            "fn(@file(1).rs",
            14,
            Some((TriggerKind::At, "file(1).rs", 3)),
        ),
        (
            "fn(@file(1).rs)",
            14,
            Some((TriggerKind::At, "file(1).rs", 3)),
        ),
        ("fn(@file(1).rs)", 15, None),
        ("fn(@file(1", 10, Some((TriggerKind::At, "file(1", 3))),
        // Full-width openers `（【「『` and matching closers.
        (
            "（@foo",
            "（@foo".len(),
            Some((TriggerKind::At, "foo", "（".len())),
        ),
        (
            "【@foo",
            "【@foo".len(),
            Some((TriggerKind::At, "foo", "【".len())),
        ),
        (
            "「/plan",
            "「/plan".len(),
            Some((TriggerKind::Slash, "plan", "「".len())),
        ),
        (
            "『@src/a.rs",
            "『@src/a.rs".len(),
            Some((TriggerKind::At, "src/a.rs", "『".len())),
        ),
        (
            "看（@foo",
            "看（@foo".len(),
            Some((TriggerKind::At, "foo", "看（".len())),
        ),
        ("（@foo）", "（@foo）".len(), None),
        (
            "（@foo）",
            "（@foo".len(),
            Some((TriggerKind::At, "foo", "（".len())),
        ),
        ("『@foo』", "『@foo』".len(), None),
        (
            "『@foo』",
            "『@foo".len(),
            Some((TriggerKind::At, "foo", "『".len())),
        ),
    ];
    for &(input, cursor, expected) in cases {
        let got = parse_trigger_token(input, cursor, &[]);
        match expected {
            None => assert!(
                got.is_none(),
                "expected None for ({input:?}, cursor={cursor}), got {got:?}"
            ),
            Some((kind, query, start)) => {
                let tok = got.unwrap_or_else(|| {
                    panic!("expected Some for ({input:?}, cursor={cursor}), got None")
                });
                assert_eq!(tok.kind, kind, "kind mismatch for {input:?}");
                assert_eq!(tok.query, query, "query mismatch for {input:?}");
                assert_eq!(tok.range.start, start, "start mismatch for {input:?}");
            }
        }
    }

    // `/plan` + Esc + typing `)` must keep dismissal intact and never reopen popup.
    let active = parse_trigger_token("/plan", 5, &[]).expect("/plan");
    let dismissed = DismissedTrigger::from_active(&active);
    assert!(dismissed.still_present_in("/plan)"));
    assert!(parse_trigger_token("/plan)", 6, &[]).is_none());
    let back_left = parse_trigger_token("/plan)", 5, &[]).expect("before )");
    assert!(dismissed.matches(&back_left));
}

#[test]
fn at_query_leading_slash_unicode_case_fold_word_start_and_empty_chip_raw_text() {
    // Leading `/` after `@` is a query, never a root `dir_prefix`.
    for q in ["/refunds", "/v1/refunds", "/"] {
        let parsed = parse_at_query(q);
        assert_eq!(parsed.dir_prefix, None, "@{q} must not set dir_prefix");
        assert_eq!(parsed.search_query, q);
    }
    assert_eq!(
        parse_at_query("src/refunds").dir_prefix.as_deref(),
        Some("src/")
    );

    // Turkish capital dotted I (`İ`, U+0130) self-match and index mapping.
    let (idx_self, strong_self, _) = match_text_indices("İ", "İ").expect("İ must self-match");
    assert_eq!(idx_self, vec![0]);
    assert!(strong_self);
    let (idx_ist, _, _) = match_text_indices("İstanbul", "İs").expect("İstanbul must match İs");
    assert_eq!(idx_ist, vec![0, 1]);
    let (idx_tan, _, _) = match_text_indices("İstanbul", "tan").expect("İstanbul must match tan");
    assert_eq!(idx_tan, vec![2, 3, 4]);

    // Prefer word-start matches over earlier mid-word matches (contiguous and subsequence).
    let (contig_idx, _, _) =
        match_text_indices("foobar_bar", "bar").expect("contiguous word-start");
    assert_eq!(contig_idx, vec![7, 8, 9]);
    let (sub_idx, _, _) = match_text_indices("af_foo_bar", "fb").expect("subsequence word-start");
    assert_eq!(sub_idx, vec![3, 7]);

    // Empty Skill / Request / File / Folder edge cases produce sane, non-empty, trimmed text.
    let empty_skill = ComposerChipMeta::Skill {
        name: " \t ".into(),
        description: String::new(),
    };
    assert_eq!(empty_skill.raw_text(), "/skill");
    assert_eq!(empty_skill.base_label(), "/skill");

    let empty_req_with_method = ComposerChipMeta::Request {
        workspace_id: "w".into(),
        request_id: "r".into(),
        method: "post".into(),
        name: "  ".into(),
        detail: String::new(),
    };
    assert_eq!(empty_req_with_method.raw_text(), "@POST");
    assert_eq!(empty_req_with_method.base_label(), "POST");

    let empty_req_all = ComposerChipMeta::Request {
        workspace_id: "w".into(),
        request_id: "r".into(),
        method: "".into(),
        name: "\n".into(),
        detail: String::new(),
    };
    assert_eq!(empty_req_all.raw_text(), "@request");
    assert_eq!(empty_req_all.base_label(), "request");

    let empty_file_range = ComposerChipMeta::File {
        path: " ".into(),
        line_start: Some(10),
        line_end: Some(20),
        bytes: None,
    };
    assert_eq!(empty_file_range.raw_text(), "@file:10-20");
    assert_eq!(empty_file_range.base_label(), "file");

    let empty_folder = ComposerChipMeta::Folder { path: "///".into() };
    assert_eq!(empty_folder.raw_text(), "@folder/");
    assert_eq!(empty_folder.base_label(), "folder/");
}
