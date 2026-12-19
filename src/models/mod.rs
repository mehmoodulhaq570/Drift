//! Plain data types shared across layers. Nothing here touches Windows or WebView2.

mod download;
mod geometry;
mod ids;
mod import;
mod keys;
mod navigation;
mod permission;
mod preferences;
mod process;
mod resource;
mod session;
pub mod zoom;

pub use download::{
    DownloadError, DownloadId, DownloadState, file_name, is_dangerous, unconfirmed_path,
};
pub use geometry::{Color, Rect, RectF};
pub use ids::TabId;
pub use import::ImportBrowser;
pub use keys::{KeyChord, KeyDisposition};
pub use navigation::{LoadOutcome, NavError, VisitSource};
pub use permission::{PermissionKind, PermissionState, origin_label, origin_of};
pub use preferences::{ClearData, SearchProvider, Startup, Theme, TrackingPrevention};
pub use process::{EngineProcess, ProcessKind};
pub use resource::{ResourceMode, ResourcePreferences, url_host};
pub use session::{Session, SessionTab};
