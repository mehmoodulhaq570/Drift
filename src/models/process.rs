//! Processes in the engine's process group, described without engine types.

/// What a process in the group does (Chromium's process model).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProcessKind {
    /// `drift.exe` itself: the window, the native chrome and the app state.
    Host,
    /// The engine's main (browser) process.
    Browser,
    /// Web pages.
    Renderer,
    Gpu,
    /// Network, storage, audio and other services.
    Utility,
    Other,
}

/// One process of the engine's group, as the engine reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EngineProcess {
    pub pid: u32,
    pub kind: ProcessKind,
}
