//! Extensible language registry for SpanBay code editors, response viewers, diffs, and
//! live settings previews.
//!
//! Centralizes every Tree-sitter grammar compiled into `gpui-kit` plus custom runtime query
//! registrations (`graphql` highlight query and `xml` alias over `html`) so no view hardcodes
//! raw highlighter strings or silently drops highlighting.

use std::sync::OnceLock;

use gpui_kit::SharedString;
use gpui_kit::component::highlighter::LanguageRegistry;
use spanbay_desktop::core::model::RawLanguage;
use spanbay_desktop::core::response_viewer::ResponseBodyFormat;

/// Tree-sitter highlight query for `tree-sitter-graphql` (shipped without a built-in query in
/// `gpui-component 0.11.0`).
const GRAPHQL_HIGHLIGHTS_SCM: &str = r#"
(comment) @comment
(string_value) @string
(int_value) @number
(float_value) @number
(boolean_value) @boolean
(null_value) @constant
(variable) @variable.special
(named_type (name) @type)
(directive (name) @attribute)
(operation_type) @keyword
(field (name) @property)
(argument (name) @attribute)
(object_field (name) @property)
(fragment_name (name) @function)
(operation_definition (name) @function)

[
  "fragment"
  "on"
  "type"
  "input"
  "enum"
  "interface"
  "union"
  "scalar"
  "schema"
  "extend"
  "implements"
  "directive"
  "repeatable"
] @keyword

[
  "{"
  "}"
  "("
  ")"
  "["
  "]"
] @punctuation.bracket

[
  ":"
  "="
  "!"
  "@"
  "|"
  "&"
  "..."
] @operator
"#;

/// Canonical code/payload language supported by SpanBay's unified code component.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CodeLanguage {
    #[default]
    Json,
    Xml,
    Html,
    Yaml,
    Toml,
    JavaScript,
    TypeScript,
    Rust,
    Python,
    Sql,
    Bash,
    GraphQl,
    Css,
    Markdown,
    Diff,
    Plain,
}

impl CodeLanguage {
    /// Quick-access languages shown as top pills in the Settings unified live preview.
    pub const PREVIEW_QUICK: [Self; 6] = [
        Self::Json,
        Self::Xml,
        Self::JavaScript,
        Self::Rust,
        Self::Sql,
        Self::Diff,
    ];

    /// All 14 highlighted languages selectable in the Settings unified live preview dropdown.
    pub const PREVIEW_ALL: [Self; 14] = [
        Self::Json,
        Self::Xml,
        Self::Html,
        Self::Yaml,
        Self::Toml,
        Self::JavaScript,
        Self::TypeScript,
        Self::Rust,
        Self::Python,
        Self::Sql,
        Self::Bash,
        Self::GraphQl,
        Self::Css,
        Self::Diff,
    ];

    /// Stable machine identifier (lowercase).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Xml => "xml",
            Self::Html => "html",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Sql => "sql",
            Self::Bash => "bash",
            Self::GraphQl => "graphql",
            Self::Css => "css",
            Self::Markdown => "markdown",
            Self::Diff => "diff",
            Self::Plain => "text",
        }
    }

    /// Full human-readable display name shown in pickers and headers.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Xml => "XML",
            Self::Html => "HTML",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::Sql => "SQL",
            Self::Bash => "Shell / Bash",
            Self::GraphQl => "GraphQL",
            Self::Css => "CSS",
            Self::Markdown => "Markdown",
            Self::Diff => "Diff",
            Self::Plain => "Plain Text",
        }
    }

    /// Compact label for segmented quick-pick tabs.
    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::JavaScript => "JS",
            Self::TypeScript => "TS",
            Self::Bash => "Shell",
            Self::Plain => "Text",
            _ => self.label(),
        }
    }

    /// Tree-sitter language name passed to `gpui-kit` `EditorState` / `TextView`.
    /// Ensures custom highlight queries (`graphql`, `xml`) are registered once.
    #[must_use]
    pub fn highlighter_name(self) -> &'static str {
        ensure_custom_grammars_registered();
        match self {
            Self::Json => "json",
            Self::Xml => "xml",
            Self::Html => "html",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Sql => "sql",
            Self::Bash => "bash",
            Self::GraphQl => "graphql",
            Self::Css => "css",
            Self::Markdown => "markdown",
            Self::Diff => "diff",
            Self::Plain => "plain",
        }
    }

    /// Resolves a [`CodeLanguage`] from an id or common file/fence alias.
    #[must_use]
    pub fn from_id(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "json" | "jsonc" => Self::Json,
            "xml" | "svg" => Self::Xml,
            "html" | "htm" => Self::Html,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            "javascript" | "js" | "mjs" | "cjs" => Self::JavaScript,
            "typescript" | "ts" | "tsx" => Self::TypeScript,
            "rust" | "rs" => Self::Rust,
            "python" | "py" => Self::Python,
            "sql" => Self::Sql,
            "bash" | "sh" | "shell" | "zsh" | "curl" | "dotenv" | "env" => Self::Bash,
            "graphql" | "gql" => Self::GraphQl,
            "css" | "scss" => Self::Css,
            "markdown" | "md" | "mdx" => Self::Markdown,
            "diff" | "patch" => Self::Diff,
            _ => Self::Plain,
        }
    }

    /// Maps a [`ResponseBodyFormat`] to a [`CodeLanguage`].
    #[must_use]
    pub const fn from_response_format(format: ResponseBodyFormat) -> Self {
        match format {
            ResponseBodyFormat::Json => Self::Json,
            ResponseBodyFormat::Xml => Self::Xml,
            ResponseBodyFormat::Html => Self::Html,
            ResponseBodyFormat::Yaml => Self::Yaml,
            ResponseBodyFormat::Text | ResponseBodyFormat::Hex | ResponseBodyFormat::Base64 => {
                Self::Plain
            }
        }
    }

    /// Maps a request [`RawLanguage`] to a [`CodeLanguage`].
    #[must_use]
    pub const fn from_raw_language(lang: RawLanguage) -> Self {
        match lang {
            RawLanguage::Xml => Self::Xml,
            RawLanguage::Html => Self::Html,
            RawLanguage::Javascript => Self::JavaScript,
            RawLanguage::Text => Self::Plain,
        }
    }
}

/// Registers SpanBay's custom Tree-sitter highlight extensions (`graphql` highlight query and
/// `xml` alias over `html`) into `gpui-kit`'s global [`LanguageRegistry`] once per process.
pub fn ensure_custom_grammars_registered() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let reg = LanguageRegistry::singleton();
        if let Some(mut gql) = reg.language("graphql")
            && gql.highlights.is_empty()
        {
            gql.highlights = SharedString::from(GRAPHQL_HIGHLIGHTS_SCM);
            reg.register("graphql", &gql);
        }
        if reg.language("xml").is_none()
            && let Some(mut html) = reg.language("html")
        {
            html.name = SharedString::from("xml");
            reg.register("xml", &html);
        }
    });
}
