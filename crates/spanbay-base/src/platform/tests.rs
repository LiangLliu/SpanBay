use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

use super::{
    APP_IDENTIFIER, DATABASE_FILENAME, DataDirs, HostOs, create_private_dir_all,
    database_path_with_env, normalize_display_path, portable_file_name,
    resolve_app_data_dir_with_env, restrict_file_to_owner, write_atomic, write_private_file,
};

fn env_map(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map: HashMap<String, OsString> = pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
        .collect();
    move |key| map.get(key).cloned()
}

#[test]
fn resolves_macos_data_dir_under_application_support() {
    let lookup = env_map(&[("HOME", "/Users/ada")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::MacOs, false, &lookup),
        Some(PathBuf::from(
            "/Users/ada/Library/Application Support/com.spanbay.desktop"
        ))
    );
}

#[test]
fn resolves_linux_xdg_dir_and_ignores_relative_xdg_paths() {
    let custom = env_map(&[
        ("HOME", "/home/ada"),
        ("XDG_DATA_HOME", "/var/lib/ada-data"),
    ]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Linux, false, &custom),
        Some(PathBuf::from("/var/lib/ada-data/com.spanbay.desktop"))
    );

    // XDG Base Directory Specification requires relative paths to be ignored.
    let relative = env_map(&[("HOME", "/home/ada"), ("XDG_DATA_HOME", "relative/data")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Linux, false, &relative),
        Some(PathBuf::from("/home/ada/.local/share/com.spanbay.desktop"))
    );
}

#[test]
fn blank_environment_values_count_as_unset() {
    let blank = env_map(&[("HOME", "  "), ("XDG_DATA_HOME", "")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Linux, false, &blank),
        None
    );
}

#[test]
fn resolves_windows_appdata_with_localappdata_and_userprofile_fallbacks() {
    let primary = env_map(&[
        ("APPDATA", r"C:\Users\Ada\AppData\Roaming"),
        ("LOCALAPPDATA", r"C:\Users\Ada\AppData\Local"),
    ]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Windows, false, &primary),
        Some(PathBuf::from(format!(
            r"C:\Users\Ada\AppData\Roaming\{APP_IDENTIFIER}"
        )))
    );

    let local_fallback = env_map(&[("LOCALAPPDATA", r"C:\Users\Ada\AppData\Local")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Windows, false, &local_fallback),
        Some(PathBuf::from(format!(
            r"C:\Users\Ada\AppData\Local\{APP_IDENTIFIER}"
        )))
    );

    let profile_fallback = env_map(&[("USERPROFILE", r"C:\Users\Ada")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Windows, false, &profile_fallback),
        Some(PathBuf::from(format!(
            r"C:\Users\Ada\AppData\Roaming\{APP_IDENTIFIER}"
        )))
    );
}

#[test]
fn dev_builds_resolve_to_a_separate_directory_on_macos_and_linux() {
    let home = env_map(&[("HOME", "/h")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::MacOs, true, &home),
        Some(PathBuf::from(
            "/h/Library/Application Support/com.spanbay.desktop.dev"
        ))
    );
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Linux, true, &home),
        Some(PathBuf::from("/h/.local/share/com.spanbay.desktop.dev"))
    );
    let xdg = env_map(&[("HOME", "/h"), ("XDG_DATA_HOME", "/x")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::Linux, true, &xdg),
        Some(PathBuf::from("/x/com.spanbay.desktop.dev"))
    );
}

#[test]
fn an_absolute_data_dir_override_wins_in_every_build() {
    let lookup = env_map(&[("HOME", "/h"), ("SPANBAY_DATA_DIR", "/data/pd")]);
    for (os, dev) in [(HostOs::MacOs, true), (HostOs::Linux, false)] {
        assert_eq!(
            resolve_app_data_dir_with_env(os, dev, &lookup),
            Some(PathBuf::from("/data/pd"))
        );
    }
    // The override does not need HOME at all.
    let bare = env_map(&[("SPANBAY_DATA_DIR", "/data/pd")]);
    assert_eq!(
        resolve_app_data_dir_with_env(HostOs::MacOs, false, &bare),
        Some(PathBuf::from("/data/pd"))
    );
}

#[test]
fn relative_or_blank_data_dir_overrides_are_ignored() {
    for value in ["relative/pd", "", "   "] {
        let lookup = env_map(&[("HOME", "/h"), ("SPANBAY_DATA_DIR", value)]);
        assert_eq!(
            resolve_app_data_dir_with_env(HostOs::MacOs, false, &lookup),
            Some(PathBuf::from(
                "/h/Library/Application Support/com.spanbay.desktop"
            )),
            "override {value:?}"
        );
    }
}

#[cfg(unix)]
#[test]
fn an_existing_override_directory_keeps_its_mode_and_a_missing_one_is_private() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let scratch = tempfile::tempdir().unwrap();
    fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let shared = scratch.path().to_string_lossy().into_owned();
    let db = database_path_with_env(
        HostOs::current(),
        true,
        env_map(&[("SPANBAY_DATA_DIR", shared.as_str())]),
    )
    .unwrap();
    assert_eq!(db, scratch.path().join(DATABASE_FILENAME));
    assert_eq!(mode(scratch.path()), 0o755);

    let fresh = scratch.path().join("fresh");
    let fresh_text = fresh.to_string_lossy().into_owned();
    database_path_with_env(
        HostOs::current(),
        false,
        env_map(&[("SPANBAY_DATA_DIR", fresh_text.as_str())]),
    )
    .unwrap();
    assert_eq!(mode(&fresh), 0o700);
}

#[test]
fn extracts_portable_file_names_across_posix_and_windows_separators() {
    assert_eq!(portable_file_name("/tmp/receipt.pdf"), "receipt.pdf");
    assert_eq!(
        portable_file_name(r"C:\Users\Ada\Documents\invoice.json"),
        "invoice.json"
    );
    assert_eq!(
        portable_file_name("nested/folder\\archive.tar.gz"),
        "archive.tar.gz"
    );
    assert_eq!(portable_file_name("plain-file.txt"), "plain-file.txt");
}

#[test]
fn normalizes_windows_verbatim_display_paths() {
    assert_eq!(
        normalize_display_path(Path::new(r"\\?\C:\Users\Ada\collection.json")),
        r"C:\Users\Ada\collection.json"
    );
    assert_eq!(
        normalize_display_path(Path::new(r"\\?\UNC\fileserver\share\export.json")),
        r"\\fileserver\share\export.json"
    );
    assert_eq!(
        normalize_display_path(Path::new("/Users/ada/export.json")),
        "/Users/ada/export.json"
    );
}

#[test]
fn keeps_verbatim_prefix_when_stripped_path_reaches_max_path() {
    let long_tail = "a".repeat(260 - r"C:\".len());
    let at_limit = format!(r"\\?\C:\{long_tail}");
    assert_eq!(normalize_display_path(Path::new(&at_limit)), at_limit);

    let short_tail = "a".repeat(260 - r"C:\".len() - 1);
    assert_eq!(
        normalize_display_path(Path::new(&format!(r"\\?\C:\{short_tail}"))),
        format!(r"C:\{short_tail}")
    );

    let unc = format!(r"\\?\UNC\server\share\{}", "b".repeat(260));
    assert_eq!(normalize_display_path(Path::new(&unc)), unc);
}

#[test]
fn write_private_file_writes_and_truncates() {
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("secret.txt");
    write_private_file(&path, "first contents").unwrap();
    write_private_file(&path, b"second").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "second");
}

#[cfg(unix)]
#[test]
fn private_helpers_set_owner_only_unix_modes() {
    use std::os::unix::fs::PermissionsExt;

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let scratch = tempfile::tempdir().unwrap();

    let new_file = scratch.path().join("new.txt");
    write_private_file(&new_file, "x").unwrap();
    assert_eq!(mode(&new_file), 0o600);

    let loose_file = scratch.path().join("loose.txt");
    fs::write(&loose_file, "old data").unwrap();
    fs::set_permissions(&loose_file, fs::Permissions::from_mode(0o644)).unwrap();
    write_private_file(&loose_file, "new").unwrap();
    assert_eq!(mode(&loose_file), 0o600);

    let restricted = scratch.path().join("restricted.txt");
    fs::write(&restricted, "x").unwrap();
    fs::set_permissions(&restricted, fs::Permissions::from_mode(0o666)).unwrap();
    restrict_file_to_owner(&restricted).unwrap();
    assert_eq!(mode(&restricted), 0o600);

    let nested = scratch.path().join("a").join("b");
    create_private_dir_all(&nested).unwrap();
    assert_eq!(mode(&nested), 0o700);
    assert_eq!(mode(&scratch.path().join("a")), 0o700);
}

#[test]
fn restrict_file_to_owner_reports_missing_files() {
    let scratch = tempfile::tempdir().unwrap();
    let missing = scratch.path().join("missing.txt");
    if cfg!(unix) {
        assert!(restrict_file_to_owner(&missing).is_err());
    } else {
        assert!(restrict_file_to_owner(&missing).is_ok());
    }
}

#[test]
fn create_private_dir_all_is_idempotent() {
    let scratch = tempfile::tempdir().unwrap();
    let dir = scratch.path().join("data");
    create_private_dir_all(&dir).unwrap();
    create_private_dir_all(&dir).unwrap();
    assert!(dir.is_dir());
}
#[test]
fn write_atomic_replaces_the_file_and_leaves_no_staging_file() {
    let scratch = tempfile::tempdir().unwrap();
    let target = scratch.path().join("out.json");
    write_atomic(&target, b"one", true).unwrap();
    write_atomic(&target, b"two", true).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"two");
    let names: Vec<_> = fs::read_dir(scratch.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from("out.json")]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[test]
fn write_atomic_fails_cleanly_when_the_directory_is_missing() {
    let scratch = tempfile::tempdir().unwrap();
    assert!(write_atomic(&scratch.path().join("no/such/dir.txt"), b"x", false).is_err());
}

#[test]
fn data_dirs_hang_off_the_database_directory() {
    let scratch = tempfile::tempdir().unwrap();
    let dirs = DataDirs::for_database(&scratch.path().join(DATABASE_FILENAME));
    assert_eq!(dirs.root, scratch.path());
    assert_eq!(dirs.attachments, scratch.path().join("attachments"));
    dirs.ensure().unwrap();
    dirs.ensure().unwrap();
    assert!(dirs.skills.is_dir() && dirs.attachments.is_dir() && dirs.tmp.is_dir());
    assert_eq!(dirs.logs, scratch.path().join("logs"));
    assert!(dirs.logs.is_dir());
    let bare = DataDirs::for_database(Path::new("x.sqlite3"));
    assert_eq!(bare.root, PathBuf::from("."));
}

#[test]
fn open_private_append_appends_and_restricts_the_file_to_the_owner() {
    use std::io::Write;

    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("a.log");
    fs::write(&path, "old\n").unwrap();
    super::open_private_append(&path)
        .unwrap()
        .write_all(b"new\n")
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "old\nnew\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
