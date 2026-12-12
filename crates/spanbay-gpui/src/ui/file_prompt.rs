//! Native open/save/folder prompts through GPUI's asynchronous platform dialogs, so the UI thread
//! keeps drawing while the OS sheet is open. Views pass the same `FilePickerSpec` /
//! `SaveFileSpec` they used before; the chosen path arrives in a callback on the view. A platform
//! failure (no portal, sandbox denial) surfaces as an error toast; a cancel stays silent.
//!
//! GPUI's prompts (`prompt_for_new_path(dir, name)` / `PathPromptOptions`) take no extension
//! filters or save-sheet title: filters only document intent and every caller still validates
//! what it reads.

use std::path::{Path, PathBuf};

use gpui_kit::{App, AsyncApp, Context, PathPromptOptions, SharedString, Window};
use spanbay_desktop::services::{FilePickerSpec, SaveFileSpec};
use spanbay_desktop::state::ToastKind;

/// Directory the save sheet opens in: the spec's, else the user's home directory.
fn start_dir(starting: Option<PathBuf>) -> PathBuf {
    starting
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Unwraps a prompt result: `Some(path)` on confirm, toasts platform errors, `None` otherwise.
fn chosen<T, E: std::fmt::Display, C>(
    res: Result<Result<Option<T>, E>, C>,
    cx: &AsyncApp,
) -> Option<T> {
    match res {
        Ok(Ok(found)) => found,
        Ok(Err(err)) => {
            cx.update(|cx: &mut App| {
                let msg = super::i18n::tr(cx).common().file_dialog_failed(&err);
                super::feedback::push_toast(ToastKind::Error, msg, cx);
                cx.refresh_windows();
            });
            None
        }
        // Sender dropped: the platform closed the prompt without an answer.
        Err(_) => None,
    }
}

fn first(paths: Vec<PathBuf>) -> Option<PathBuf> {
    paths.into_iter().next()
}

/// Asks for a destination file; `on_path` runs on the view only when the user confirms.
pub fn prompt_save_file<V: 'static>(
    cx: &mut Context<V>,
    spec: SaveFileSpec,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Context<V>) + 'static,
) {
    let dir = start_dir(spec.starting_dir);
    let rx = cx.prompt_for_new_path(Path::new(&dir), spec.file_name.as_deref());
    cx.spawn(async move |weak, cx| {
        if let Some(path) = chosen(rx.await, cx) {
            let _ = weak.update(cx, |view, cx| on_path(view, path, cx));
        }
    })
    .detach();
}

fn prompt_paths<V: 'static>(
    cx: &mut Context<V>,
    options: PathPromptOptions,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Context<V>) + 'static,
) {
    let rx = cx.prompt_for_paths(options);
    cx.spawn(async move |weak, cx| {
        if let Some(path) = chosen(rx.await, cx).and_then(first) {
            let _ = weak.update(cx, |view, cx| on_path(view, path, cx));
        }
    })
    .detach();
}

/// [`prompt_save_file`] whose callback also gets the view's window (for widget updates).
pub fn prompt_save_file_in<V: 'static>(
    window: &Window,
    cx: &mut Context<V>,
    spec: SaveFileSpec,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
    let dir = start_dir(spec.starting_dir);
    let rx = cx.prompt_for_new_path(Path::new(&dir), spec.file_name.as_deref());
    cx.spawn_in(window, async move |weak, cx| {
        if let Some(path) = chosen(rx.await, cx) {
            let _ = weak.update_in(cx, |view, window, cx| on_path(view, path, window, cx));
        }
    })
    .detach();
}

/// [`prompt_pick_file`] whose callback also gets the view's window (for widget updates).
pub fn prompt_pick_file_in<V: 'static>(
    window: &Window,
    cx: &mut Context<V>,
    spec: FilePickerSpec,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Window, &mut Context<V>) + 'static,
) {
    let rx = cx.prompt_for_paths(file_options(spec));
    cx.spawn_in(window, async move |weak, cx| {
        if let Some(path) = chosen(rx.await, cx).and_then(first) {
            let _ = weak.update_in(cx, |view, window, cx| on_path(view, path, window, cx));
        }
    })
    .detach();
}

fn file_options(spec: FilePickerSpec) -> PathPromptOptions {
    PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: spec.title.map(SharedString::from),
    }
}

/// Asks for one existing file to open.
pub fn prompt_pick_file<V: 'static>(
    cx: &mut Context<V>,
    spec: FilePickerSpec,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Context<V>) + 'static,
) {
    prompt_paths(cx, file_options(spec), on_path);
}

/// Asks for one folder.
pub fn prompt_pick_folder<V: 'static>(
    cx: &mut Context<V>,
    title: Option<String>,
    on_path: impl FnOnce(&mut V, PathBuf, &mut Context<V>) + 'static,
) {
    let options = PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: title.map(SharedString::from),
    };
    prompt_paths(cx, options, on_path);
}
