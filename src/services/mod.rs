//! Browser services that do their work off the UI thread: the session writer and the service
//! worker, which owns `drift.db` (history, bookmarks, zoom levels, site permissions).

pub mod bookmarks;
pub mod downloads;
pub mod history;
pub mod import;
pub mod permissions;
pub mod session_writer;
pub mod worker;
pub mod zoom;
