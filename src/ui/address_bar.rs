//! Native single-line EDIT used to edit the address. A native control gives IME, selection,
//! clipboard and screen-reader support for free (ADR 0001). It is borderless and shown inside the
//! Direct2D address pill only while editing; otherwise the pill draws the site chip.

use std::cell::RefCell;

use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, WPARAM},
        Graphics::Gdi::{
            CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush, DEFAULT_CHARSET,
            DeleteObject, FF_SWISS, FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect,
            OUT_DEFAULT_PRECIS, SetBkColor, SetTextColor,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_GETSEL, EM_SCROLLCARET, EM_SETCUEBANNER, EM_SETMARGINS, EM_SETSEL},
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Result, w},
};

use super::{layout::scale, theme::Palette};
use crate::models::{Color, Rect};

const FONT_SIZE_DIP: i32 = 14;

pub struct AddressBar {
    hwnd: HWND,
    font: HFONT,
    background: HBRUSH,
    colors: (COLORREF, COLORREF),
    /// The last text Drift put in the field itself, until the user changes it: its change
    /// notification isn't typing.
    set_by_drift: RefCell<Option<String>>,
}

/// GDI color for an opaque token color.
fn colorref(c: Color) -> COLORREF {
    let channel = |v: f32| (v * 255.0).round() as u32;
    COLORREF(channel(c.r) | (channel(c.g) << 8) | (channel(c.b) << 16))
}

impl AddressBar {
    pub fn create(parent: HWND, dpi: u32, palette: &Palette) -> Result<Self> {
        // SAFETY: standard child-control creation on the UI thread; strings are static.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?.into();
            CreateWindowExW(
                // Layered (opaque): GDI writes zero alpha, which DWM would composite as
                // see-through over the Mica frame. A layered child gets its own opaque surface.
                WS_EX_LAYERED,
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                Some(instance),
                None,
            )?
        };
        // SAFETY: hwnd is our new control; the cue text is a static wide string it copies.
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            SendMessageW(
                hwnd,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(w!("Search or enter address").as_ptr() as isize)),
            );
        }
        let mut bar = Self {
            hwnd,
            font: HFONT::default(),
            background: HBRUSH::default(),
            colors: (COLORREF::default(), COLORREF::default()),
            set_by_drift: RefCell::new(None),
        };
        bar.set_dpi(dpi);
        bar.set_palette(palette);
        Ok(bar)
    }

    /// Colors the field from the theme.
    pub fn set_palette(&mut self, palette: &Palette) {
        self.colors = (colorref(palette.text_primary), colorref(palette.input));
        // SAFETY: the new brush is owned by self; the old one is deleted after replacement and
        // the control repaints with the new one.
        unsafe {
            let brush = CreateSolidBrush(self.colors.1);
            let old = std::mem::replace(&mut self.background, brush);
            if !old.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    /// Answers `WM_CTLCOLOREDIT` for this control: sets text colors and returns the background.
    pub fn ctl_color(&self, hdc: HDC) -> HBRUSH {
        // SAFETY: hdc is the control's device context for the current paint.
        unsafe {
            SetTextColor(hdc, self.colors.0);
            SetBkColor(hdc, self.colors.1);
        }
        self.background
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Recreates the font for a new DPI.
    pub fn set_dpi(&mut self, dpi: u32) {
        // SAFETY: the new font is owned by self and the old one is deleted only after the
        // control has switched to the new one.
        unsafe {
            let font = CreateFontW(
                -scale(FONT_SIZE_DIP, dpi),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                FF_SWISS.0 as u32,
                w!("Segoe UI"),
            );
            SendMessageW(
                self.hwnd,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
            // The pill provides the padding.
            SendMessageW(
                self.hwnd,
                EM_SETMARGINS,
                Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
                Some(LPARAM(0)),
            );
            let old = std::mem::replace(&mut self.font, font);
            if !old.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(old.0));
            }
        }
    }

    pub fn set_bounds(&self, r: Rect) {
        // SAFETY: hwnd is our child control.
        let _ = unsafe { MoveWindow(self.hwnd, r.x, r.y, r.width, r.height, true) };
    }

    pub fn text(&self) -> String {
        // SAFETY: the buffer is sized from GetWindowTextLengthW (+1 for the terminator).
        unsafe {
            let len = GetWindowTextLengthW(self.hwnd).max(0) as usize;
            let mut buf = vec![0u16; len + 1];
            let copied = GetWindowTextW(self.hwnd, &mut buf).max(0) as usize;
            String::from_utf16_lossy(&buf[..copied])
        }
    }

    pub fn set_text(&self, text: &str) {
        *self.set_by_drift.borrow_mut() = Some(text.to_owned());
        // SAFETY: the HSTRING outlives the call.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(text)) };
    }

    /// The selection as (start, end) in UTF-16 units; equal when it's just the caret.
    pub fn selection(&self) -> (usize, usize) {
        let (mut start, mut end) = (0u32, 0u32);
        // SAFETY: EM_GETSEL writes two DWORDs through the pointers, which outlive the call.
        unsafe {
            SendMessageW(
                self.hwnd,
                EM_GETSEL,
                Some(WPARAM(&mut start as *mut u32 as usize)),
                Some(LPARAM(&mut end as *mut u32 as isize)),
            );
        }
        (start as usize, end as usize)
    }

    /// Replaces the text and selects from `from` (UTF-16 units) to the end, with the caret at
    /// `from`: typing replaces the selected rest (inline completion). `from` = length puts the
    /// caret at the end.
    pub fn set_text_selecting_from(&self, text: &str, from: usize) {
        self.set_text(text);
        let len = text.encode_utf16().count();
        // SAFETY: hwnd is our child control.
        unsafe {
            SendMessageW(
                self.hwnd,
                EM_SETSEL,
                Some(WPARAM(len)),
                Some(LPARAM(from.min(len) as isize)),
            );
            SendMessageW(self.hwnd, EM_SCROLLCARET, None, None);
        }
    }

    /// Whether `text` (the field's text after a change notification) was put there by Drift
    /// rather than typed. Forgets Drift's text once the user has changed it.
    pub fn is_set_by_drift(&self, text: &str) -> bool {
        let mut set = self.set_by_drift.borrow_mut();
        if set.as_deref() == Some(text) {
            return true;
        }
        *set = None;
        false
    }

    pub fn has_focus(&self) -> bool {
        // SAFETY: GetFocus has no preconditions.
        unsafe { GetFocus() == self.hwnd }
    }

    /// Shown while editing, hidden otherwise (the pill draws the address then).
    pub fn set_visible(&self, visible: bool) {
        // SAFETY: hwnd is our child control.
        let _ = unsafe { ShowWindow(self.hwnd, if visible { SW_SHOWNA } else { SW_HIDE }) };
    }

    pub fn focus_and_select_all(&self) {
        self.set_visible(true);
        // SAFETY: hwnd is our child control.
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
            // Select all with the caret at the start (anchor = end), so the field scrolls to show
            // the beginning of the URL rather than keeping a stale scroll position.
            SendMessageW(self.hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
            SendMessageW(self.hwnd, EM_SCROLLCARET, None, None);
            let len = GetWindowTextLengthW(self.hwnd).max(0) as usize;
            SendMessageW(self.hwnd, EM_SETSEL, Some(WPARAM(len)), Some(LPARAM(0)));
        }
    }
}

impl Drop for AddressBar {
    fn drop(&mut self) {
        for object in [HGDIOBJ(self.font.0), HGDIOBJ(self.background.0)] {
            if !object.is_invalid() {
                // SAFETY: font and brush are owned by self; the control dies with its parent.
                let _ = unsafe { DeleteObject(object) };
            }
        }
    }
}
