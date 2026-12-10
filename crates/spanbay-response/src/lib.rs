#![forbid(unsafe_code)]

//! Stateless response-body formatting and JSONPath evaluation.
//!
//! * [`response_viewer`]: one body view format (JSON, XML, HTML, YAML, Hex, Base64) and the one
//!   JSONPath dialect that the response filter, request assertions, Flow extractions, Mock rules
//!   and balance queries share.
//!
//! Has no workspace dependencies and no runtime state; every crate from `spanbay-model` up may
//! depend on it.

pub mod response_viewer;
