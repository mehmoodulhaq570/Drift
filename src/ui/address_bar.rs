//! Native single-line EDIT used as the address bar. A native control gives IME, selection,
//! clipboard and screen-reader support for free (ADR 0001).

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        Graphics::Gdi::{
            CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, DEFAULT_CHARSET, DeleteObject,
            FF_SWISS, FW_NORMAL, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::{EM_SETCUEBANNER, EM_SETMARGINS, EM_SETSEL},
            Input::KeyboardAndMouse::{GetFocus, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Result, w},
};

use super::layout::scale;
use crate::models::Rect;

const FONT_SIZE_DIP: i32 = 14;
const TEXT_MARGIN_DIP: i32 = 8;

pub struct AddressBar {
    hwnd: HWND,
    font: HFONT,
}

impl AddressBar {
    pub fn create(parent: HWND, dpi: u32) -> Result<Self> {
        // SAFETY: standard child-control creation on the UI thread; strings are static.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?.into();
            CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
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
        // SAFETY: the cue text is a static wide string; the control copies it.
        unsafe {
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
        };
        bar.set_dpi(dpi);
        Ok(bar)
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
            let margin = scale(TEXT_MARGIN_DIP, dpi) as isize;
            SendMessageW(
                self.hwnd,
                EM_SETMARGINS,
                Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
                Some(LPARAM(margin | (margin << 16))),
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
        // SAFETY: the HSTRING outlives the call.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(text)) };
    }

    pub fn has_focus(&self) -> bool {
        // SAFETY: GetFocus has no preconditions.
        unsafe { GetFocus() == self.hwnd }
    }

    pub fn focus_and_select_all(&self) {
        // SAFETY: hwnd is our child control.
        unsafe {
            let _ = SetFocus(Some(self.hwnd));
            SendMessageW(self.hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
}

impl Drop for AddressBar {
    fn drop(&mut self) {
        if !self.font.is_invalid() {
            // SAFETY: the font is owned by self; the control is destroyed with its parent.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.font.0)) };
        }
    }
}
