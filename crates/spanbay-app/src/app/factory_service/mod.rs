//! Store-aware entity factories (`mock_server_new`, `flow_new`) and UUID-based entity ids.
//!
//! Pure entity defaults and list helpers live in `spanbay_model::factories`; mock route helpers
//! live in `spanbay_workbench::mock::routes`.

mod defaults;
#[cfg(test)]
mod tests;

pub(crate) use defaults::{first_free_port, port_is_bindable};
pub use defaults::{flow_new, mock_server_new};

/// Collision-resistant `<prefix>_<random UUID v4>` entity id generator.
#[must_use]
pub fn prefixed_uuid_id(prefix: &str) -> String {
    spanbay_base::id::prefixed_uuid(prefix)
}
