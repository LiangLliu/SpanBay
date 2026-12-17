//! Shared locale area specifications and identifier sanitization used by both
//! `crates/spanbay-desktop/build.rs` and `xtask/src/i18n.rs`.

pub(crate) struct AreaSpec {
    pub dir: &'static str,
    pub struct_name: &'static str,
    pub strip_prefix: Option<&'static str>,
}

pub(crate) const AREAS: &[AreaSpec] = &[
    AreaSpec {
        dir: "chat",
        struct_name: "Chat",
        strip_prefix: Some("chat."),
    },
    AreaSpec {
        dir: "common",
        struct_name: "Common",
        strip_prefix: Some("common."),
    },
    AreaSpec {
        dir: "environments",
        struct_name: "Environments",
        strip_prefix: Some("env."),
    },
    AreaSpec {
        dir: "exchange",
        struct_name: "Exchange",
        strip_prefix: Some("ex."),
    },
    AreaSpec {
        dir: "flows",
        struct_name: "Flows",
        strip_prefix: Some("flow."),
    },
    AreaSpec {
        dir: "history",
        struct_name: "History",
        strip_prefix: Some("hist."),
    },
    AreaSpec {
        dir: "mock",
        struct_name: "Mock",
        strip_prefix: Some("mock."),
    },
    AreaSpec {
        dir: "providers",
        struct_name: "Providers",
        strip_prefix: None,
    },
    AreaSpec {
        dir: "requests",
        struct_name: "Requests",
        strip_prefix: Some("req."),
    },
    AreaSpec {
        dir: "settings",
        struct_name: "Settings",
        strip_prefix: Some("set."),
    },
    AreaSpec {
        dir: "shared",
        struct_name: "Shared",
        strip_prefix: Some("field."),
    },
    AreaSpec {
        dir: "shell",
        struct_name: "Shell",
        strip_prefix: Some("shell."),
    },
    AreaSpec {
        dir: "usage",
        struct_name: "Usage",
        strip_prefix: None,
    },
    AreaSpec {
        dir: "utility",
        struct_name: "Utility",
        strip_prefix: Some("util."),
    },
];

/// Removes literal `{{...}}` template examples (e.g. `{{variable}}`) so placeholder checks only
/// inspect real `{name}` interpolation holes.
pub(crate) fn strip_double_brace_templates(value: &str) -> String {
    let bytes = value.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    while i < len {
        if bytes[i] == b'{' && i + 1 < len && bytes[i + 1] == b'{' {
            if let Some(rel_end) = value[i + 2..].find("}}") {
                i = i + 2 + rel_end + 2;
                continue;
            }
            i += 2;
            continue;
        }
        if let Some(ch) = value[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Converts a locale key suffix into its generated Rust method identifier.
pub(crate) fn to_snake_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    let chars: Vec<char> = raw.chars().collect();
    let mut prev_underscore = true;

    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_alphanumeric() {
            if !prev_underscore {
                out.push('_');
                prev_underscore = true;
            }
            continue;
        }
        if ch.is_ascii_uppercase() {
            let prev_is_lower_or_digit =
                idx > 0 && (chars[idx - 1].is_ascii_lowercase() || chars[idx - 1].is_ascii_digit());
            let prev_is_upper_and_next_lower = idx > 0
                && chars[idx - 1].is_ascii_uppercase()
                && idx + 1 < chars.len()
                && chars[idx + 1].is_ascii_lowercase();
            if !prev_underscore && (prev_is_lower_or_digit || prev_is_upper_and_next_lower) {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else {
            out.push(ch);
            prev_underscore = false;
        }
    }

    let trimmed = out.trim_matches('_');
    let mut s = if trimmed.is_empty() {
        "empty".to_owned()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("n_{trimmed}")
    } else {
        trimmed.to_owned()
    };
    if is_rust_keyword(&s) {
        s.push('_');
    }
    s
}

pub(crate) fn is_rust_keyword(s: &str) -> bool {
    matches!(
        s,
        "as" | "break"
            | "const"
            | "continue"
            | "crate"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "static"
            | "struct"
            | "super"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
            | "async"
            | "await"
            | "dyn"
            | "abstract"
            | "become"
            | "box"
            | "do"
            | "final"
            | "macro"
            | "override"
            | "priv"
            | "try"
            | "typeof"
            | "unsized"
            | "virtual"
            | "yield"
            | "gen"
    )
}
