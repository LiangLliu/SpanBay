use super::*;

#[test]
fn a_host_counts_only_when_a_trusted_source_named_it() {
    let mut seen = SeenHosts::default();
    seen.note_text("Read https://www.Docs.rs/serde and the guide at tokio.rs/tokio, please.");
    seen.note_url("https://search-result.example/a?b=c");
    for url in [
        "https://docs.rs/serde/latest",
        "http://tokio.rs/",
        "https://api.tokio.rs/x",
        "https://search-result.example/other",
    ] {
        assert!(seen.covers(url), "{url}");
    }
    // Never named, a look-alike suffix, a file name and a bare TLD do not count.
    seen.note_text("see notes.txt v1.2 and .com");
    for url in [
        "https://evil.example/?q=secret",
        "https://notdocs.rs/",
        "https://rs/",
        "https://notes.txt.evil.example/",
        "not a url",
    ] {
        assert!(!seen.covers(url), "{url}");
    }
}
