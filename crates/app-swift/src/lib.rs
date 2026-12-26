//! The static library the macOS app links: the logic layer's uniffi exports and the terminal's C
//! interface in one archive, so both share one copy of every crate. Feature `mock` adds `App::mock`
//! for Debug and Perf builds; `cli` builds `uniffi-bindgen` at the locked uniffi version.

pub use rokan_app;
pub use rokan_term::ffi;
