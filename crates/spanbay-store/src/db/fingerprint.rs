//! FNV-1a schema DDL fingerprint shared between `spanbay-store` and `xtask`.

/// FNV-1a of `parts`, kept to 31 bits so it is a positive, non-zero `user_version`. Outside
/// quotes, `--` comments are skipped and whitespace only counts as one space between two
/// identifier characters, so layout edits keep the fingerprint. Written with `while` loops
/// because it must be a `const fn`.
#[must_use]
pub const fn fingerprint(parts: &[&str]) -> i64 {
    const fn mix(hash: u32, byte: u8) -> u32 {
        (hash ^ byte as u32).wrapping_mul(0x0100_0193)
    }
    const fn is_word(byte: u8) -> bool {
        byte.is_ascii_alphanumeric() || byte == b'_'
    }
    let mut hash: u32 = 0x811c_9dc5;
    let (mut in_quote, mut space, mut prev) = (false, false, 0u8);
    let mut part = 0;
    while part < parts.len() {
        let bytes = parts[part].as_bytes();
        let mut index = 0;
        while index < bytes.len() {
            let byte = bytes[index];
            index += 1;
            if !in_quote && byte == b'-' && index < bytes.len() && bytes[index] == b'-' {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                space = true;
                continue;
            }
            if !in_quote && byte.is_ascii_whitespace() {
                space = true;
                continue;
            }
            if space && is_word(prev) && is_word(byte) {
                hash = mix(hash, b' ');
            }
            space = false;
            prev = byte;
            if byte == b'\'' {
                in_quote = !in_quote;
            }
            hash = mix(hash, byte);
        }
        part += 1;
    }
    let value = (hash & 0x7fff_ffff) as i64;
    if value == 0 { 1 } else { value }
}
