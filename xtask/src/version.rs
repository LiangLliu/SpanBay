//! Verifies that `Cargo.toml` (`[workspace.package].version`) declares a valid SemVer version,
//! and optionally matches a release tag (`--tag vX.Y.Z`).

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use regex::Regex;
use toml_edit::DocumentMut;

use crate::{err_line, out_line};

const USAGE: &str = "usage: cargo xtask check-version [--tag vX.Y.Z]";

pub fn parse_cargo_workspace_version(toml_text: &str) -> Option<String> {
    let doc: DocumentMut = toml_text.parse().ok()?;
    doc.get("workspace")?
        .get("package")?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

pub fn verify_version(version: Option<&str>, tag: Option<&str>) -> Result<String, Vec<String>> {
    let semver = Regex::new(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$")
        .map_err(|e| vec![format!("regex error: {e}")])?;

    let mut errors = Vec::new();
    let ver = match version {
        Some(v) if semver.is_match(v) => v,
        other => {
            errors.push(format!(
                "Cargo.toml: invalid or missing version ({other:?})"
            ));
            ""
        }
    };
    if let Some(raw_tag) = tag {
        let clean = raw_tag.strip_prefix("refs/tags/").unwrap_or(raw_tag);
        if clean.strip_prefix('v') != Some(ver) {
            errors.push(format!(
                "tag '{clean}' does not match manifest version 'v{ver}'"
            ));
        }
    }
    if errors.is_empty() {
        Ok(ver.to_owned())
    } else {
        Err(errors)
    }
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let mut tag: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--tag" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    err_line(&format!("missing value for --tag\n{USAGE}"));
                    return ExitCode::from(2);
                };
                tag = Some(val.clone());
            }
            arg if arg.starts_with("--tag=") => {
                tag = Some(arg["--tag=".len()..].to_owned());
            }
            other => {
                err_line(&format!("unexpected argument '{other}'\n{USAGE}"));
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let cargo_text = match fs::read_to_string(root.join("Cargo.toml")) {
        Ok(t) => t,
        Err(e) => {
            err_line(&format!("FAIL: cannot read Cargo.toml: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let version = parse_cargo_workspace_version(&cargo_text);

    match verify_version(version.as_deref(), tag.as_deref()) {
        Ok(v) => {
            if let Some(t) = tag {
                out_line(&format!("version ok: v{v} (matches {t})"));
            } else {
                out_line(&format!("version ok: v{v}"));
            }
            ExitCode::SUCCESS
        }
        Err(errs) => {
            for e in errs {
                err_line(&format!("FAIL: {e}"));
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_versions() {
        assert_eq!(
            parse_cargo_workspace_version(
                "[workspace.package]\nedition = \"2024\"\nversion = \"1.2.3\"\n"
            ),
            Some("1.2.3".to_owned())
        );
        assert_eq!(
            parse_cargo_workspace_version("[package]\nversion = \"0.1.0\"\n"),
            None
        );
        assert_eq!(
            verify_version(Some("0.1.0"), Some("v0.1.0")).unwrap(),
            "0.1.0"
        );
        assert!(verify_version(Some("0.1.0"), Some("v0.2.0")).is_err());
        assert!(verify_version(None, None).is_err());
    }
}
