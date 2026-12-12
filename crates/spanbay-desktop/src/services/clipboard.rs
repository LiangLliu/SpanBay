//! Pure-Rust OS clipboard helper backed by `arboard`.

use std::sync::{Mutex, PoisonError};

#[cfg(target_os = "macos")]
use arboard::SetExtApple as _;
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "android", target_os = "emscripten"))
))]
use arboard::SetExtLinux as _;
#[cfg(windows)]
use arboard::SetExtWindows as _;
use spanbay_core::error::AppError;

/// One clipboard for the life of the process: on X11/Wayland the owning process serves the
/// contents, so a `Clipboard` dropped right after a write can take the copy with it.
static CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

/// Writes plain UTF-8 text to the OS clipboard.
///
/// # Errors
/// [`AppError::Io`] when the OS clipboard cannot be opened or written; the next call reopens it.
pub fn set_text(text: &str) -> Result<(), AppError> {
    write(|clipboard| clipboard.set_text(text.to_owned()))
}

/// Writes a secret, asking clipboard-history tools (macOS pasteboard managers, Linux
/// managers honouring the hint, Windows history) not to keep it.
///
/// # Errors
/// As [`set_text`].
pub fn set_secret_text(secret: &str) -> Result<(), AppError> {
    write(|clipboard| clipboard.set().exclude_from_history().text(secret))
}

fn write(
    set: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
) -> Result<(), AppError> {
    let mut slot = CLIPBOARD.lock().unwrap_or_else(PoisonError::into_inner);
    let mut clipboard = match slot.take() {
        Some(clipboard) => clipboard,
        None => arboard::Clipboard::new()
            .map_err(|error| AppError::io(format!("clipboard unavailable: {error}")))?,
    };
    set(&mut clipboard)
        .map_err(|error| AppError::io(format!("clipboard write failed: {error}")))?;
    // Kept only after a successful write: a broken connection is reopened on the next copy.
    *slot = Some(clipboard);
    Ok(())
}
