//! Request editing helpers: [`draft`] normalisation and [`effective_auth`] resolution.
//!
//! URL/query/path-variable sync lives in [`spanbay_model::url_sync`]; AI API mode rules live in
//! [`spanbay_model::ai_request`].

mod draft;
mod effective_auth;

pub use draft::draft_normalize;
pub use effective_auth::{
    AuthPreview, AuthPreviewLocation, AuthSource, EffectiveAuth, EffectiveAuthInput,
    request_effective_auth,
};

#[cfg(test)]
mod tests;
