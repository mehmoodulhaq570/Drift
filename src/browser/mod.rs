//! Browser application core: commands, address-bar input resolution and shortcuts.
//! Pure logic only — no Windows or WebView2 calls — so everything here is unit-tested.

pub mod commands;
pub mod navigation;
pub mod shortcuts;
