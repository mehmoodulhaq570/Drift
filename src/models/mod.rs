//! Plain data types shared across layers. Nothing here touches Windows or WebView2.

mod geometry;
mod ids;
mod keys;
mod navigation;
mod process;
mod resource;
mod session;

pub use geometry::{Color, Rect, RectF};
pub use ids::TabId;
pub use keys::{KeyChord, KeyDisposition};
pub use navigation::{LoadOutcome, NavError, VisitSource};
pub use process::{EngineProcess, ProcessKind};
pub use resource::{ResourceMode, ResourcePreferences, url_host};
pub use session::{Session, SessionTab};
