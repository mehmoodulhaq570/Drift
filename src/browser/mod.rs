//! Browser application core: commands, the dispatcher that turns commands and engine events into
//! tab state and engine calls, address-bar input resolution, shortcuts and error pages.
//! No Windows or WebView2 calls here — the engine is reached through the `Engine` trait — so
//! everything is unit-tested, the dispatcher with a fake engine.

pub mod commands;
pub mod dispatcher;
pub mod error_page;
pub mod history_page;
pub mod navigation;
pub mod shortcuts;
pub mod suggest;
