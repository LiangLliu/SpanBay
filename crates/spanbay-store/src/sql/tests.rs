//! The shared SQL helpers.

use super::*;

#[test]
fn like_escaping_prefixes_backslash_percent_and_underscore() {
    assert_eq!(escape_like(r"a\b%c_d"), r"a\\b\%c\_d");
    assert_eq!(escape_like("plain é"), "plain é");
}
