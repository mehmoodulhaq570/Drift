/// A key press with its modifier state. `key` is a Windows virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyChord {
    pub key: u32,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What the engine should do with a key pressed while web content has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyDisposition {
    /// Not ours; the page gets it.
    Ignore,
    /// Tell the browser, but let the page see the key too (e.g. Esc).
    Notify,
    /// Tell the browser and hide the key from the page.
    Consume,
}
