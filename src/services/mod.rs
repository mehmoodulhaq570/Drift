//! Browser services that do their work off the UI thread: the session writer and the service
//! worker, which owns `drift.db` (history, bookmarks, zoom levels).

pub mod bookmarks;
pub mod downloads;
pub mod history;
pub mod session_writer;
pub mod worker;
pub mod zoom;
