//! Browser services that do their work off the UI thread: the session writer and the service
//! worker, which owns `drift.db` (history).

pub mod history;
pub mod session_writer;
pub mod worker;
