//! Stub for the unused optional `gpui-fast` backend of `gpui-kit`.
//!
//! SpanBay builds `gpui-kit` on the `gpui-pre` (`gpui 0.3.0`) backend and never enables the
//! `gpui-fast` feature. Cargo still resolves optional dependencies unconditionally, and
//! `gpui-fast 0.1.23` requires `icu_properties ^2.4.0` while `boa_engine 0.22.0` /
//! `boa_parser 0.22.0` pin `icu_properties ~2.3.0`.
#![forbid(unsafe_code)]
