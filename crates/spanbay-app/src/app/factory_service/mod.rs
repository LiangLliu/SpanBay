//! Store-aware entity factories (`mock_server_new`, `flow_new`).
//!
//! Pure entity defaults and list helpers live in `spanbay_model::factories`; mock route helpers
//! live in `spanbay_workbench::mock::routes`.

mod defaults;
#[cfg(test)]
mod tests;

pub(crate) use defaults::{first_free_port, port_is_bindable};
pub use defaults::{flow_new, mock_server_new};
