//! Assertions other crates' tests share. Behind the `test-support` feature, never in a release
//! build.

use std::collections::HashSet;
use std::fmt::Debug;

use serde::Serialize;

/// Every variant's text `name` parses back to it, the names are distinct, and a non-name parses
/// to nothing: the stored (or wire) text of an enum stays one-to-one with its variants.
pub fn assert_names_round_trip<T: Copy + PartialEq + Debug>(
    all: impl IntoIterator<Item = T>,
    name: impl Fn(T) -> &'static str,
    parse: impl Fn(&str) -> Option<T>,
) {
    let mut seen = HashSet::new();
    for variant in all {
        let text = name(variant);
        assert!(seen.insert(text), "{variant:?}: `{text}` is used twice");
        assert_eq!(parse(text), Some(variant), "`{text}`");
    }
    assert_eq!(parse("\u{0}not a name"), None);
}

/// Every variant serializes (serde) to exactly its text `name`, so the hand-written name and the
/// serde rename cannot drift apart.
pub fn assert_serde_names<T: Copy + Serialize + Debug>(
    all: impl IntoIterator<Item = T>,
    name: impl Fn(T) -> &'static str,
) {
    for variant in all {
        assert_eq!(
            serde_json::to_value(variant).ok(),
            Some(serde_json::Value::from(name(variant))),
            "{variant:?}"
        );
    }
}
