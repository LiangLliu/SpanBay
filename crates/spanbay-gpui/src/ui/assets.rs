//! Embedded SpanBay application icon asset merged with `gpui-kit` Lucide icons.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Asset path for SpanBay's full-color Retina PNG application icon (`assets/icons/128x128@2x.png`).
pub const APP_ICON_PATH: &str = "icons/spanbay-app.png";

/// Raw PNG bytes for SpanBay's Retina application icon (also used for macOS Dock integration).
pub const APP_ICON_PNG_BYTES: &[u8] = include_bytes!("../../../../assets/icons/128x128@2x.png");

const CUSTOM_ASSET_PATHS: &[&str] = &[APP_ICON_PATH];

/// Composite GPUI [`AssetSource`] serving SpanBay's brand icons alongside `gpui-kit`'s full
/// Lucide icon catalog.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpanBayAssets;

impl AssetSource for SpanBayAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            APP_ICON_PATH => Ok(Some(Cow::Borrowed(APP_ICON_PNG_BYTES))),
            _ => gpui_kit::assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = gpui_kit::assets::AllAssets.list(path)?;
        for &custom in CUSTOM_ASSET_PATHS {
            if custom.starts_with(path) {
                items.push(SharedString::from(custom));
            }
        }
        Ok(items)
    }
}
