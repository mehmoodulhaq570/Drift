//! Browser application core: commands, the dispatcher that turns commands and engine events into
//! tab state and engine calls, address-bar input resolution, shortcuts and error pages.
//! No Windows or WebView2 calls here — the engine is reached through the `Engine` trait — so
//! everything is unit-tested, the dispatcher with a fake engine.

pub mod bookmarks_page;
pub mod commands;
pub mod crash;
pub mod dispatcher;
pub mod downloads;
pub mod downloads_page;
pub mod error_page;
pub mod history_page;
pub mod navigation;
pub mod permissions;
pub mod settings_page;
pub mod shortcuts;
pub mod suggest;
