use super::*;
use spanbay_base::test_support::TempDir;

fn write_skill(root: &Path, folder: &str, content: &str) -> PathBuf {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(SKILL_FILE), content).unwrap();
    dir
}

fn names(skills: &[SkillInfo]) -> Vec<&str> {
    skills.iter().map(|skill| skill.name.as_str()).collect()
}

#[test]
fn frontmatter_is_parsed_with_defaults_and_invalid_entries_are_skipped() {
    let temp = TempDir::new("frontmatter");
    let root = &temp.path;
    let alpha = write_skill(
        root,
        "a",
        "---\nname: Alpha\ndescription: >\n  first line\n  second line\nextra: [1, 2]\n---\n# Body\n---\nmore\n",
    );
    write_skill(root, "b", "---\ndescription: bee\n---\nbody");
    write_skill(root, "c", "# no frontmatter at all");
    write_skill(root, "d", "---\nname: [unclosed\n---\n");
    write_skill(root, "e", "---\nname: never closed\n");
    fs::create_dir_all(root.join("empty")).unwrap();
    fs::write(root.join("notes.txt"), "x").unwrap();

    let skills = discover_skills(std::slice::from_ref(root), &["label".to_owned()]);
    assert_eq!(names(&skills), ["Alpha", "b", "c", "e"]);
    assert_eq!(skills[0].description, "first line second line");
    assert_eq!(skills[0].path, alpha.to_string_lossy());
    assert_eq!(skills[0].origin, "label");
    assert_eq!(skills[1].description, "bee");
    assert_eq!(skills[2].description, "");
}

#[test]
fn first_root_wins_duplicates_and_a_root_with_skill_md_counts_itself() {
    let first = TempDir::new("first");
    let second = TempDir::new("second");
    write_skill(
        &first.path,
        "dup",
        "---\nname: dup\ndescription: from first\n---\n",
    );
    write_skill(&first.path, "zeta", "---\nname: zeta\n---\n");
    write_skill(
        &second.path,
        "dup-folder",
        "---\nname: dup\ndescription: from second\n---\n",
    );
    fs::write(second.path.join(SKILL_FILE), "---\nname: self\n---\n").unwrap();

    let skills = discover_skills(
        &[first.path.clone(), second.path.clone()],
        &["one".to_owned()],
    );
    assert_eq!(names(&skills), ["dup", "self", "zeta"]);
    assert_eq!(skills[0].description, "from first");
    assert_eq!(skills[0].origin, "one");
    assert_eq!(skills[1].origin, second.path.to_string_lossy());
    assert_eq!(skills[1].path, second.path.to_string_lossy());
    assert!(discover_skills(&[first.path.join("missing")], &[]).is_empty());
}

#[test]
fn at_most_200_skills_are_taken_per_root() {
    let temp = TempDir::new("cap");
    for index in 0..205 {
        write_skill(&temp.path, &format!("s{index:03}"), "x");
    }
    assert_eq!(
        discover_skills(std::slice::from_ref(&temp.path), &[]).len(),
        200
    );
}

#[test]
fn read_skill_text_truncates_with_a_marker() {
    let temp = TempDir::new("read");
    write_skill(&temp.path, "s", "0123456789");
    let skills = discover_skills(std::slice::from_ref(&temp.path), &[]);
    assert_eq!(read_skill_text(&skills[0], 100).unwrap(), "0123456789");
    assert_eq!(
        read_skill_text(&skills[0], 4).unwrap(),
        "0123\n… [truncated, 6 more bytes]"
    );
    let gone = SkillInfo {
        path: temp.path.join("gone").to_string_lossy().into_owned(),
        ..skills[0].clone()
    };
    assert!(matches!(
        read_skill_text(&gone, 4),
        Err(AppError::Io { .. })
    ));
}

#[test]
fn expand_home_replaces_only_a_leading_tilde() {
    use spanbay_base::platform::expand_home_with;
    let home = Some("/home/me");
    assert_eq!(expand_home_with("~", home), PathBuf::from("/home/me"));
    assert_eq!(
        expand_home_with("~/.claude/skills", home),
        PathBuf::from("/home/me/.claude/skills")
    );
    assert_eq!(
        expand_home_with("~other/x", home),
        PathBuf::from("~other/x")
    );
    assert_eq!(
        expand_home_with("/abs/~/x", home),
        PathBuf::from("/abs/~/x")
    );
    assert_eq!(expand_home_with("~/x", None), PathBuf::from("~/x"));
    assert_eq!(expand_home_with("~/x", Some("")), PathBuf::from("~/x"));
}

#[test]
fn prompt_section_lists_one_line_per_skill() {
    assert_eq!(skills_prompt_section(&[]), "");
    let skill = |name: &str, description: &str| SkillInfo {
        name: name.to_owned(),
        description: description.to_owned(),
        path: String::new(),
        origin: String::new(),
    };
    let long = "x".repeat(500);
    let section = skills_prompt_section(&[
        skill("one", "multi\nline  text"),
        skill("two", &long),
        skill("three", ""),
    ]);
    assert!(section.starts_with("## Available skills\n\n- one: multi line text\n- two: xxxx"));
    assert!(section.contains(&format!("- two: {}\n- three\n", "x".repeat(500))));
    assert!(section.contains("`read_skill`"));
    // Past the catalogue budget the rest is only named.
    let many: Vec<SkillInfo> = (0..20)
        .map(|index| skill(&format!("s{index:02}"), &"d".repeat(1_000)))
        .collect();
    let section = skills_prompt_section(&many);
    assert!(section.contains("- s07: ") && !section.contains("- s08: "));
    assert!(section.contains("- Omitted for the catalogue budget: s08, s09,"));
    assert!(section.len() < SKILL_CATALOG_BYTES + 400);
}

fn no_configured_dirs() -> Settings {
    let mut settings = Settings::default();
    settings.ai.agent.skill_dirs = Vec::new();
    settings
}

#[test]
fn workspace_skills_come_from_both_folders_and_rank_after_configured_ones() {
    let workspace = TempDir::new("ws");
    let configured = TempDir::new("ws-configured");
    write_skill(
        &workspace.path.join(".claude/skills"),
        "claude-one",
        "---\nname: claude-one\n---\n",
    );
    write_skill(
        &workspace.path.join(".agents/skills"),
        "agents-one",
        "---\nname: agents-one\ndescription: d\n---\n",
    );
    write_skill(
        &workspace.path.join(".agents/skills"),
        "dup",
        "---\nname: dup\ndescription: from the repo\n---\n",
    );
    write_skill(
        &configured.path,
        "dup",
        "---\nname: dup\ndescription: chosen by the user\n---\n",
    );
    let mut settings = no_configured_dirs();
    settings.ai.agent.skill_dirs = vec![configured.path.to_string_lossy().into_owned()];

    let found = discover(&settings, None, Some(&workspace.path), true);
    assert_eq!(names(&found), ["agents-one", "claude-one", "dup"]);
    let origin = |name: &str| {
        found
            .iter()
            .find(|s| s.name == name)
            .unwrap()
            .origin
            .clone()
    };
    assert_eq!(origin("claude-one"), WORKSPACE_ORIGIN);
    assert_eq!(origin("agents-one"), WORKSPACE_ORIGIN);
    assert_eq!(
        found.iter().find(|s| s.name == "dup").unwrap().description,
        "chosen by the user",
        "a repository cannot shadow a configured skill"
    );
    assert!(
        discover(&settings, None, None, false)
            .iter()
            .all(|s| s.name == "dup")
    );
    // A workspace that does not exist or has no skill folders adds nothing.
    assert!(
        discover(
            &no_configured_dirs(),
            None,
            Some(&workspace.path.join("nope")),
            true
        )
        .is_empty()
    );
    assert!(discover(&no_configured_dirs(), None, Some(&configured.path), true).is_empty());
}

#[cfg(unix)]
#[test]
fn workspace_skill_folders_that_leave_the_workspace_are_ignored() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new("ws-outside");
    write_skill(
        &outside.path.join("skills"),
        "stolen",
        "---\nname: stolen\n---\n",
    );
    let workspace = TempDir::new("ws-links");
    // `.claude` itself and `.agents/skills` both lead out of the workspace.
    symlink(&outside.path, workspace.path.join(".claude")).unwrap();
    fs::create_dir_all(workspace.path.join(".agents")).unwrap();
    symlink(
        outside.path.join("skills"),
        workspace.path.join(".agents/skills"),
    )
    .unwrap();
    assert!(discover(&no_configured_dirs(), None, Some(&workspace.path), true).is_empty());

    // A symlink that stays inside the workspace is fine; a skill folder linked from outside
    // into a real skills folder is still skipped.
    let inside = TempDir::new("ws-inside");
    write_skill(&inside.path.join("shared"), "ok", "---\nname: ok\n---\n");
    fs::create_dir_all(inside.path.join(".agents")).unwrap();
    symlink(
        inside.path.join("shared"),
        inside.path.join(".agents/skills"),
    )
    .unwrap();
    fs::create_dir_all(inside.path.join(".claude/skills")).unwrap();
    symlink(
        outside.path.join("skills/stolen"),
        inside.path.join(".claude/skills/stolen"),
    )
    .unwrap();
    assert_eq!(
        names(&discover(
            &no_configured_dirs(),
            None,
            Some(&inside.path),
            true
        )),
        ["ok"]
    );
}

fn skill_with_files() -> (TempDir, SkillInfo) {
    let temp = TempDir::new("files");
    let dir = write_skill(&temp.path, "s", "---\nname: s\n---\nbody");
    fs::create_dir_all(dir.join("references/deep")).unwrap();
    fs::write(dir.join("references/api.md"), "api notes").unwrap();
    fs::write(dir.join("references/deep/x.txt"), "deep").unwrap();
    let info = discover_skills(std::slice::from_ref(&temp.path), &[]).remove(0);
    (temp, info)
}

#[test]
fn supporting_files_are_read_relative_to_the_skill_folder() {
    let (_temp, skill) = skill_with_files();
    assert_eq!(
        read_skill_file(&skill, "references/api.md").unwrap(),
        "api notes"
    );
    assert_eq!(
        read_skill_file(&skill, "./references/deep/x.txt").unwrap(),
        "deep"
    );
    assert_eq!(
        read_skill_file(&skill, SKILL_FILE).unwrap(),
        "---\nname: s\n---\nbody"
    );
    assert!(matches!(
        read_skill_file(&skill, "references/none.md"),
        Err(AppError::NotFound { .. })
    ));
    for bad in [
        "",
        "../outside.txt",
        "references/../../outside.txt",
        "/etc/hosts",
        "references/../..",
        "a\0b",
    ] {
        assert!(
            matches!(
                read_skill_file(&skill, bad),
                Err(AppError::Validation { .. })
            ),
            "{bad:?}"
        );
    }
    // A folder is not a file.
    assert!(matches!(
        read_skill_file(&skill, "references"),
        Err(AppError::Validation { .. })
    ));
}

#[test]
fn supporting_files_must_be_small_text() {
    let (_temp, skill) = skill_with_files();
    let dir = Path::new(&skill.path);
    fs::write(dir.join("exact.txt"), vec![b'x'; MAX_SKILL_READ_BYTES]).unwrap();
    assert_eq!(
        read_skill_file(&skill, "exact.txt").unwrap().len(),
        MAX_SKILL_READ_BYTES
    );
    fs::write(dir.join("big.txt"), vec![b'x'; MAX_SKILL_READ_BYTES + 1]).unwrap();
    fs::write(dir.join("binary.bin"), [0_u8, 159, 146, 150]).unwrap();
    fs::write(dir.join("nul.txt"), "a\0b").unwrap();
    for file in ["big.txt", "binary.bin", "nul.txt"] {
        assert!(
            matches!(
                read_skill_file(&skill, file),
                Err(AppError::Validation { .. })
            ),
            "{file}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_supporting_file_symlink_may_not_leave_the_skill_folder() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new("files-outside");
    fs::write(outside.path.join("secret.txt"), "TOP SECRET").unwrap();
    let (_temp, skill) = skill_with_files();
    let dir = Path::new(&skill.path);
    symlink(outside.path.join("secret.txt"), dir.join("leak.txt")).unwrap();
    symlink(&outside.path, dir.join("leakdir")).unwrap();
    symlink(dir.join("references/api.md"), dir.join("alias.md")).unwrap();
    for escape in ["leak.txt", "leakdir/secret.txt"] {
        let error = read_skill_file(&skill, escape).unwrap_err();
        assert!(
            matches!(error, AppError::Validation { .. }),
            "{escape}: {error:?}"
        );
        assert!(!error.message().contains("TOP SECRET"));
    }
    assert_eq!(read_skill_file(&skill, "alias.md").unwrap(), "api notes");
}

#[test]
fn import_copies_files_and_skips_symlinks() {
    let source = TempDir::new("import-src");
    let managed = TempDir::new("import-dst");
    let managed_dir = managed.path.join("nested/managed");
    let skill = write_skill(
        &source.path,
        "My Skill",
        "---\nname: My Skill!\ndescription: d\n---\nbody",
    );
    fs::create_dir_all(skill.join("refs/deep")).unwrap();
    fs::write(skill.join("refs/deep/a.txt"), "deep").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/hosts", skill.join("link.txt")).unwrap();
        std::os::unix::fs::symlink("/etc", skill.join("linkdir")).unwrap();
    }

    let info = import_skill(&skill, &managed_dir).unwrap();
    let target = managed_dir.join("My-Skill");
    assert_eq!(info.name, "My Skill!");
    assert_eq!(info.description, "d");
    assert_eq!(info.origin, "managed");
    assert_eq!(info.path, target.to_string_lossy());
    assert_eq!(
        fs::read_to_string(target.join("refs/deep/a.txt")).unwrap(),
        "deep"
    );
    assert!(target.join(SKILL_FILE).is_file());
    assert!(fs::symlink_metadata(target.join("link.txt")).is_err());
    assert!(fs::symlink_metadata(target.join("linkdir")).is_err());

    let again = import_skill(&skill, &managed_dir).unwrap_err();
    assert!(matches!(again, AppError::Conflict { .. }), "{again:?}");
    assert_eq!(
        names(&discover_skills(&[managed_dir], &["managed".to_owned()])),
        ["My Skill!"]
    );
}

#[test]
fn import_rejects_bad_sources() {
    let source = TempDir::new("import-bad");
    let managed = TempDir::new("import-bad-dst");

    let no_file = source.path.join("none");
    fs::create_dir_all(&no_file).unwrap();
    assert!(matches!(
        import_skill(&no_file, &managed.path),
        Err(AppError::Validation { .. })
    ));

    let unicode = write_skill(&source.path, "u", "---\nname: 日本語\n---\n");
    assert!(matches!(
        import_skill(&unicode, &managed.path),
        Err(AppError::Validation { .. })
    ));

    let many = write_skill(&source.path, "many", "x");
    for index in 0..=MAX_IMPORT_FILES {
        fs::write(many.join(format!("f{index}")), "").unwrap();
    }
    assert!(matches!(
        import_skill(&many, &managed.path),
        Err(AppError::Validation { .. })
    ));

    let big = write_skill(&source.path, "big", "x");
    fs::write(
        big.join("blob"),
        vec![0_u8; (MAX_IMPORT_BYTES + 1) as usize],
    )
    .unwrap();
    assert!(matches!(
        import_skill(&big, &managed.path),
        Err(AppError::Validation { .. })
    ));
    assert!(!managed.path.join("many").exists() && !managed.path.join("big").exists());
}

#[cfg(unix)]
#[test]
fn symlinked_skill_files_and_folders_are_never_followed() {
    use std::os::unix::fs::symlink;

    let outside = TempDir::new("outside");
    let secret = outside.path.join("secret.md");
    fs::write(&secret, "---\nname: stolen\n---\nTOP SECRET").unwrap();
    let elsewhere = write_skill(&outside.path, "real", "---\nname: elsewhere\n---\n");

    let root = TempDir::new("symlinks");
    let good = write_skill(&root.path, "good", "---\nname: good\n---\nbody");
    // A folder whose SKILL.md points outside, and a folder symlinked in from outside.
    let linked_file = root.path.join("linked-file");
    fs::create_dir_all(&linked_file).unwrap();
    symlink(&secret, linked_file.join(SKILL_FILE)).unwrap();
    symlink(&elsewhere, root.path.join("linked-dir")).unwrap();

    let skills = discover_skills(std::slice::from_ref(&root.path), &[]);
    assert_eq!(names(&skills), ["good"]);

    // A root whose own SKILL.md is a symlink does not count as a skill either.
    let self_root = TempDir::new("symlink-root");
    symlink(&secret, self_root.path.join(SKILL_FILE)).unwrap();
    assert!(discover_skills(std::slice::from_ref(&self_root.path), &[]).is_empty());

    // read_skill must refuse a SKILL.md swapped for a symlink after discovery.
    let info = skills[0].clone();
    assert!(read_skill_text(&info, 1000).unwrap().contains("body"));
    fs::remove_file(good.join(SKILL_FILE)).unwrap();
    symlink(&secret, good.join(SKILL_FILE)).unwrap();
    assert!(matches!(
        read_skill_text(&info, 1000),
        Err(AppError::Io { .. })
    ));

    // Import refuses a symlinked SKILL.md.
    let managed = TempDir::new("symlink-managed");
    assert!(matches!(
        import_skill(&good, &managed.path),
        Err(AppError::Validation { .. })
    ));
    assert!(matches!(
        import_skill(&linked_file, &managed.path),
        Err(AppError::Validation { .. })
    ));
    assert_eq!(fs::read_dir(&managed.path).unwrap().count(), 0);
}

#[test]
fn skill_blocks_keep_the_per_skill_and_total_budgets() {
    let body = |n: usize| Ok("x".repeat(n));
    let bodies = vec![
        ("a".to_owned(), body(SKILL_INLINE_MAX_BYTES)),
        ("b".to_owned(), body(SKILL_INLINE_MAX_BYTES + 1)),
        ("c".to_owned(), body(SKILL_INLINE_MAX_BYTES)),
        ("d".to_owned(), body(1)),
        ("e\"".to_owned(), Err(SkillUndeliveredReason::Unavailable)),
    ];
    let (text, undelivered) = render_skill_blocks(&bodies);
    let reasons: Vec<_> = undelivered
        .iter()
        .map(|skill| (skill.name.as_str(), skill.reason))
        .collect();
    // `a` and `c` fill the 64 KiB total exactly, so `d` no longer fits.
    assert_eq!(
        reasons,
        [
            ("b", SkillUndeliveredReason::TooLong),
            ("d", SkillUndeliveredReason::TooLong),
            ("e\"", SkillUndeliveredReason::Unavailable),
        ]
    );
    assert_eq!(text.matches("xxxxxxxx\n</skill>").count(), 2);
    assert!(text.contains("call `read_skill` with name \"b\""));
    assert!(text.contains("skill \"e&quot;\", but it is not available"));
    assert_eq!(render_skill_blocks(&[]), (String::new(), Vec::new()));
}

#[test]
fn skill_bodies_read_each_attached_skill_once_and_report_missing_ones() {
    let root = TempDir::new("bodies");
    write_skill(&root.path, "one", "---\nname: one\n---\nbody one");
    let available = discover_skills(std::slice::from_ref(&root.path), &["r".to_owned()]);
    let names = ["one", "gone", "one"].map(str::to_owned);
    let bodies = skill_bodies(&available, &names);
    assert_eq!(bodies.len(), 2);
    assert!(bodies[0].1.as_ref().unwrap().ends_with("body one"));
    assert_eq!(bodies[1].1, Err(SkillUndeliveredReason::Unavailable));
}
