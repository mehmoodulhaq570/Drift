//! Spike A — custom window frame + Mica + Direct2D chrome + WebView2 content.
//!
//! Throwaway prototype for MVP 0. It answers: can we remove the standard title bar, draw our own
//! (tabs area + caption buttons) with Direct2D over a Mica backdrop, keep native resize, Aero Snap
//! and the Windows 11 Snap Layouts flyout, and host a WebView2 underneath?
//!
//! Run: `cargo run --example spike_a_frame [url]`

#![windows_subsystem = "windows"]

use std::cell::RefCell;

use webview2_com::{
    CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
            Dxgi::Common::*,
            Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT, ScreenToClient},
        },
        System::{Com::*, LibraryLoader::GetModuleHandleW, Registry::*},
        UI::{Controls::MARGINS, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

// Layout in DIPs.
const TITLEBAR_H: f32 = 40.0;
const CAPTION_BTN_W: f32 = 46.0;
const TAB_X: f32 = 44.0;
const TAB_W: f32 = 240.0;
const TAB_TOP: f32 = 6.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CaptionButton {
    Minimize,
    Maximize,
    Close,
}

struct Renderer {
    d2d: ID2D1Factory,
    target: Option<ID2D1HwndRenderTarget>,
    title_font: IDWriteTextFormat,
    icon_font: IDWriteTextFormat,
}

struct Spike {
    hwnd: HWND,
    renderer: Renderer,
    controller: Option<ICoreWebView2Controller>,
    webview: Option<ICoreWebView2>,
    title: String,
    hover: Option<CaptionButton>,
    pressed: Option<CaptionButton>,
    active: bool,
    dark: bool,
    mica: bool,
}

thread_local! {
    static STATE: RefCell<Option<Spike>> = const { RefCell::new(None) };
}

/// Runs `f` with the spike state if it is not already borrowed (re-entrant messages fall through).
fn with_state<R>(f: impl FnOnce(&mut Spike) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn main() -> Result<()> {
    let url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://www.wikipedia.org".to_owned());

    // SAFETY: called once on the main thread before any COM or window use.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }

    let hwnd = create_window()?;
    let renderer = Renderer::new()?;
    let dark = system_uses_dark_mode();
    let mica = apply_backdrop(hwnd, dark);

    STATE.with(|s| {
        *s.borrow_mut() = Some(Spike {
            hwnd,
            renderer,
            controller: None,
            webview: None,
            title: "New Tab".to_owned(),
            hover: None,
            pressed: None,
            active: true,
            dark,
            mica,
        });
    });

    // SAFETY: hwnd is a valid top-level window owned by this thread.
    unsafe {
        // Re-run WM_NCCALCSIZE now that the window exists so our frame takes effect.
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);
    }

    create_webview(hwnd, url)?;

    let mut msg = MSG::default();
    // SAFETY: standard Win32 message loop on the window's thread.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
    }
    Ok(())
}

fn create_window() -> Result<HWND> {
    // SAFETY: plain Win32 class registration and window creation with static strings.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("DriftSpikeA"),
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("DriftSpikeA"),
            w!("Drift — Spike A"),
            // No WS_SYSMENU: with it, DWM paints its own caption buttons under our glass frame.
            // We show the system menu ourselves (right-click title bar, Alt+Space).
            WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1280,
            800,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

fn system_uses_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: value/size point to valid locals of the declared size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// Extends the DWM frame over the whole client area and requests Mica. Returns whether Mica is on.
fn apply_backdrop(hwnd: HWND, dark: bool) -> bool {
    let dark_flag = BOOL::from(dark);
    let backdrop = DWMSBT_MAINWINDOW;
    // SAFETY: attribute pointers reference locals of the exact size passed.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_flag as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const _,
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok()
    }
}

fn dpi_scale(hwnd: HWND) -> f32 {
    // SAFETY: hwnd is a valid window.
    unsafe { GetDpiForWindow(hwnd) as f32 / 96.0 }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    // SAFETY: rc is a valid out-pointer.
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    (rc.right - rc.left, rc.bottom - rc.top)
}

/// Caption button rectangle in physical pixels (left, right); full title bar height.
fn caption_button_span(hwnd: HWND, button: CaptionButton) -> (i32, i32) {
    let scale = dpi_scale(hwnd);
    let (w, _) = client_size(hwnd);
    let bw = (CAPTION_BTN_W * scale).round() as i32;
    let index_from_right = match button {
        CaptionButton::Close => 1,
        CaptionButton::Maximize => 2,
        CaptionButton::Minimize => 3,
    };
    (w - bw * index_from_right, w - bw * (index_from_right - 1))
}

fn resize_border(hwnd: HWND) -> i32 {
    // SAFETY: hwnd is a valid window.
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

fn is_maximized(hwnd: HWND) -> bool {
    // SAFETY: hwnd is a valid window.
    unsafe { IsZoomed(hwnd).as_bool() }
}

fn hit_test_client(hwnd: HWND, x: i32, y: i32) -> u32 {
    let scale = dpi_scale(hwnd);
    let titlebar = (TITLEBAR_H * scale).round() as i32;
    if !is_maximized(hwnd) && y < resize_border(hwnd) {
        return HTTOP;
    }
    if y < titlebar {
        for (button, code) in [
            (CaptionButton::Close, HTCLOSE),
            (CaptionButton::Maximize, HTMAXBUTTON),
            (CaptionButton::Minimize, HTMINBUTTON),
        ] {
            let (l, r) = caption_button_span(hwnd, button);
            if x >= l && x < r {
                return code;
            }
        }
        return HTCAPTION;
    }
    HTCLIENT
}

fn show_system_menu(hwnd: HWND, x: i32, y: i32) {
    // Without WS_SYSMENU, GetSystemMenu returns null, so we build the window menu ourselves.
    // SAFETY: the menu is created, shown modally and destroyed on this thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let maximized = is_maximized(hwnd);
        let state = |enabled: bool| if enabled { MF_ENABLED } else { MF_GRAYED };
        for (id, label, enabled) in [
            (SC_RESTORE, w!("&Restore"), maximized),
            (SC_MOVE, w!("&Move"), !maximized),
            (SC_SIZE, w!("&Size"), !maximized),
            (SC_MINIMIZE, w!("Mi&nimize"), true),
            (SC_MAXIMIZE, w!("Ma&ximize"), !maximized),
        ] {
            let _ = AppendMenuW(menu, MF_STRING | state(enabled), id as usize, label);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, SC_CLOSE as usize, w!("&Close	Alt+F4"));
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        if cmd.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd.0 as usize), LPARAM(0));
        }
    }
}

fn button_for_hit(code: u32) -> Option<CaptionButton> {
    match code {
        HTMINBUTTON => Some(CaptionButton::Minimize),
        HTMAXBUTTON => Some(CaptionButton::Maximize),
        HTCLOSE => Some(CaptionButton::Close),
        _ => None,
    }
}

fn webview_bounds(hwnd: HWND) -> RECT {
    let (w, h) = client_size(hwnd);
    let top = (TITLEBAR_H * dpi_scale(hwnd)).round() as i32;
    RECT {
        left: 0,
        top,
        right: w,
        bottom: h.max(top),
    }
}

fn create_webview(hwnd: HWND, url: String) -> Result<()> {
    let user_data = std::env::var("LOCALAPPDATA")
        .map(|d| format!(r"{d}\Drift\Spikes\User Data"))
        .unwrap_or_default();
    let options: ICoreWebView2EnvironmentOptions = CoreWebView2EnvironmentOptions::default().into();

    let on_env = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, env: Option<ICoreWebView2Environment>| {
            result?;
            let env = env.ok_or_else(|| Error::from(E_POINTER))?;
            let on_controller = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |result, controller: Option<ICoreWebView2Controller>| {
                    result?;
                    let controller = controller.ok_or_else(|| Error::from(E_POINTER))?;
                    attach_controller(hwnd, controller, &url)
                },
            ));
            // SAFETY: called on the UI thread that owns hwnd; handler is a live COM object.
            unsafe { env.CreateCoreWebView2Controller(hwnd, &on_controller) }
        },
    ));

    // SAFETY: strings outlive the call; completion is delivered via this thread's message loop.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(user_data),
            &options,
            &on_env,
        )
    }
}

fn attach_controller(hwnd: HWND, controller: ICoreWebView2Controller, url: &str) -> Result<()> {
    // SAFETY: all calls happen on the UI thread that created the controller.
    unsafe {
        controller.SetBounds(webview_bounds(hwnd))?;
        controller.SetIsVisible(true)?;
        let webview = controller.CoreWebView2()?;

        let handler = DocumentTitleChangedEventHandler::create(Box::new(
            move |sender: Option<ICoreWebView2>, _| {
                if let Some(sender) = sender {
                    let mut raw = PWSTR::null();
                    sender.DocumentTitle(&mut raw)?;
                    let title = CoTaskMemPWSTR::from(raw).to_string();
                    let _ = SetWindowTextW(hwnd, &HSTRING::from(format!("{title} — Drift")));
                    with_state(|s| s.title = title);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                Ok(())
            },
        ));
        let mut token = 0i64;
        webview.add_DocumentTitleChanged(&handler, &mut token)?;
        webview.Navigate(&HSTRING::from(url))?;
        controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;

        with_state(|s| {
            s.controller = Some(controller);
            s.webview = Some(webview);
        });
    }
    Ok(())
}

impl Renderer {
    fn new() -> Result<Self> {
        // SAFETY: factory creation has no preconditions beyond COM being initialised.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let title_font = dwrite.CreateTextFormat(
                w!("Segoe UI Variable Text"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.0,
                w!("en-us"),
            )?;
            title_font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            title_font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let ellipsis = dwrite.CreateEllipsisTrimmingSign(&title_font)?;
            title_font.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &ellipsis,
            )?;

            let icon_family = if font_exists(&dwrite, w!("Segoe Fluent Icons")) {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe MDL2 Assets")
            };
            let icon_font = dwrite.CreateTextFormat(
                icon_family,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                10.0,
                w!("en-us"),
            )?;
            icon_font.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            icon_font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;

            Ok(Self {
                d2d,
                target: None,
                title_font,
                icon_font,
            })
        }
    }

    fn target(&mut self, hwnd: HWND) -> Result<&ID2D1HwndRenderTarget> {
        if self.target.is_none() {
            let (w, h) = client_size(hwnd);
            // SAFETY: hwnd is valid; property structs are fully initialised.
            let target = unsafe {
                let dpi = GetDpiForWindow(hwnd) as f32;
                let t = self.d2d.CreateHwndRenderTarget(
                    &D2D1_RENDER_TARGET_PROPERTIES {
                        r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                        },
                        dpiX: dpi,
                        dpiY: dpi,
                        ..Default::default()
                    },
                    &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                        hwnd,
                        pixelSize: D2D_SIZE_U {
                            width: w.max(1) as u32,
                            height: h.max(1) as u32,
                        },
                        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                    },
                )?;
                t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                t
            };
            self.target = Some(target);
        }
        // The branch above guarantees the target exists.
        Ok(self.target.as_ref().expect("render target just created"))
    }
}

fn font_exists(dwrite: &IDWriteFactory, family: PCWSTR) -> bool {
    let mut collection = None;
    // SAFETY: out-pointers reference valid locals.
    unsafe {
        if dwrite
            .GetSystemFontCollection(&mut collection, false)
            .is_err()
        {
            return false;
        }
        let Some(collection) = collection else {
            return false;
        };
        let mut index = 0;
        let mut exists = BOOL::default();
        collection
            .FindFamilyName(family, &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
    }
}

fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

impl Spike {
    fn paint(&mut self) -> Result<()> {
        let hwnd = self.hwnd;
        let (w, _) = client_size(hwnd);
        let scale = dpi_scale(hwnd);
        let width = w as f32 / scale;
        let (dark, mica, active, hover, pressed) =
            (self.dark, self.mica, self.active, self.hover, self.pressed);
        let title: Vec<u16> = self.title.encode_utf16().collect();

        let text = if dark { 0xFFFFFF } else { 0x1A1A1A };
        let text_alpha = if active { 1.0 } else { 0.45 };
        let base = if mica {
            rgba(0, 0.0)
        } else if dark {
            rgba(0x202020, 1.0)
        } else {
            rgba(0xF3F3F3, 1.0)
        };
        let tab_bg = if dark {
            rgba(0xFFFFFF, 0.06)
        } else {
            rgba(0xFFFFFF, 0.7)
        };

        let (title_font, icon_font) = (
            self.renderer.title_font.clone(),
            self.renderer.icon_font.clone(),
        );
        let target = self.renderer.target(hwnd)?;
        // SAFETY: drawing calls on a valid render target between BeginDraw/EndDraw.
        let end = unsafe {
            target.BeginDraw();
            target.Clear(Some(&base));

            // App mark.
            let accent = target.CreateSolidColorBrush(&rgba(0x3B82F6, 1.0), None)?;
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 14.0,
                        top: 12.0,
                        right: 30.0,
                        bottom: 28.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                },
                &accent,
            );

            // Mock active tab: rounded top, flush with the content below.
            let tab_brush = target.CreateSolidColorBrush(&tab_bg, None)?;
            let tab = D2D_RECT_F {
                left: TAB_X,
                top: TAB_TOP,
                right: TAB_X + TAB_W,
                bottom: TITLEBAR_H + 8.0,
            };
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: tab,
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &tab_brush,
            );
            let text_brush = target.CreateSolidColorBrush(&rgba(text, text_alpha), None)?;
            target.DrawText(
                &title,
                &title_font,
                &D2D_RECT_F {
                    left: tab.left + 12.0,
                    top: TAB_TOP,
                    right: tab.right - 12.0,
                    bottom: TITLEBAR_H,
                },
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );

            // Caption buttons.
            let max_glyph = if is_maximized(hwnd) {
                "\u{E923}"
            } else {
                "\u{E922}"
            };
            for (i, (button, glyph)) in [
                (CaptionButton::Close, "\u{E8BB}"),
                (CaptionButton::Maximize, max_glyph),
                (CaptionButton::Minimize, "\u{E921}"),
            ]
            .into_iter()
            .enumerate()
            {
                let right = width - CAPTION_BTN_W * i as f32;
                let rect = D2D_RECT_F {
                    left: right - CAPTION_BTN_W,
                    top: 0.0,
                    right,
                    bottom: TITLEBAR_H,
                };
                let is_close = button == CaptionButton::Close;
                let highlight = match (hover == Some(button), pressed == Some(button)) {
                    (_, true) if is_close => Some(rgba(0xC42B1C, 0.9)),
                    (true, _) if is_close => Some(rgba(0xC42B1C, 1.0)),
                    (_, true) => Some(rgba(text, 0.04)),
                    (true, _) => Some(rgba(text, 0.06)),
                    _ => None,
                };
                if let Some(color) = highlight {
                    let b = target.CreateSolidColorBrush(&color, None)?;
                    target.FillRectangle(&rect, &b);
                }
                let glyph_color = if is_close && highlight.is_some() {
                    rgba(0xFFFFFF, 1.0)
                } else {
                    rgba(text, text_alpha)
                };
                let b = target.CreateSolidColorBrush(&glyph_color, None)?;
                let glyph: Vec<u16> = glyph.encode_utf16().collect();
                target.DrawText(
                    &glyph,
                    &icon_font,
                    &rect,
                    &b,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            target.EndDraw(None, None)
        };
        if let Err(e) = end {
            if e.code() == D2DERR_RECREATE_TARGET {
                self.renderer.target = None;
            } else {
                return Err(e);
            }
        }
        Ok(())
    }

    fn layout(&mut self) {
        let (w, h) = client_size(self.hwnd);
        if let Some(t) = &self.renderer.target {
            // SAFETY: valid render target; size is non-negative.
            let _ = unsafe {
                t.Resize(&D2D_SIZE_U {
                    width: w.max(1) as u32,
                    height: h.max(1) as u32,
                })
            };
        }
        if let Some(c) = &self.controller {
            // SAFETY: UI-thread call on a live controller.
            let _ = unsafe { c.SetBounds(webview_bounds(self.hwnd)) };
        }
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: every branch only touches hwnd and message parameters as documented for `msg`.
    unsafe {
        match msg {
            WM_NCCALCSIZE if wparam.0 != 0 => {
                // Let Windows compute the standard frame, then give the top back to the client:
                // keeps native left/right/bottom resize borders and the DWM shadow.
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let top = params.rgrc[0].top;
                let r = DefWindowProcW(hwnd, msg, wparam, lparam);
                if r.0 != 0 {
                    return r;
                }
                params.rgrc[0].top = top;
                if is_maximized(hwnd) {
                    // A maximized window overhangs the monitor by the frame thickness.
                    params.rgrc[0].top += resize_border(hwnd);
                }
                LRESULT(0)
            }
            WM_NCHITTEST => {
                let r = DefWindowProcW(hwnd, msg, wparam, lparam);
                if r.0 as u32 != HTCLIENT {
                    return r;
                }
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                LRESULT(hit_test_client(hwnd, pt.x, pt.y) as isize)
            }
            WM_NCMOUSEMOVE => {
                let hover = button_for_hit(wparam.0 as u32);
                let changed = with_state(|s| {
                    let changed = s.hover != hover;
                    s.hover = hover;
                    changed
                })
                .unwrap_or(false);
                if hover.is_some() {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_NCMOUSELEAVE => {
                with_state(|s| {
                    s.hover = None;
                    s.pressed = None;
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_NCLBUTTONDOWN if button_for_hit(wparam.0 as u32).is_some() => {
                // Swallow so Windows doesn't draw a classic caption button; we act on button-up.
                with_state(|s| s.pressed = button_for_hit(wparam.0 as u32));
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_NCLBUTTONUP if button_for_hit(wparam.0 as u32).is_some() => {
                let up = button_for_hit(wparam.0 as u32);
                let pressed = with_state(|s| s.pressed.take()).flatten();
                let _ = InvalidateRect(Some(hwnd), None, false);
                if pressed == up {
                    match up {
                        Some(CaptionButton::Minimize) => {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                        }
                        Some(CaptionButton::Maximize) => {
                            let cmd = if is_maximized(hwnd) {
                                SW_RESTORE
                            } else {
                                SW_MAXIMIZE
                            };
                            let _ = ShowWindow(hwnd, cmd);
                        }
                        Some(CaptionButton::Close) => {
                            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                        None => {}
                    }
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                let active = (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE;
                with_state(|s| s.active = active);
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_SIZE => {
                with_state(Spike::layout);
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_MOVE | WM_MOVING => {
                with_state(|s| {
                    if let Some(c) = &s.controller {
                        let _ = c.NotifyParentWindowPositionChanged();
                    }
                });
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as f32;
                with_state(|s| {
                    if let Some(t) = &s.renderer.target {
                        t.SetDpi(dpi, dpi);
                    }
                });
                let rc = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    rc.left,
                    rc.top,
                    rc.right - rc.left,
                    rc.bottom - rc.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                let dark = system_uses_dark_mode();
                let mica = apply_backdrop(hwnd, dark);
                with_state(|s| {
                    s.dark = dark;
                    s.mica = mica;
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_NCRBUTTONUP if wparam.0 as u32 == HTCAPTION => {
                show_system_menu(
                    hwnd,
                    (lparam.0 & 0xFFFF) as i16 as i32,
                    ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                );
                LRESULT(0)
            }
            WM_SYSCOMMAND
                if (wparam.0 & 0xFFF0) as u32 == SC_KEYMENU && lparam.0 == ' ' as isize =>
            {
                let mut rc = RECT::default();
                let _ = GetWindowRect(hwnd, &mut rc);
                show_system_menu(
                    hwnd,
                    rc.left + resize_border(hwnd),
                    rc.top + (TITLEBAR_H * dpi_scale(hwnd)) as i32,
                );
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                if let Some(Err(e)) = with_state(Spike::paint) {
                    eprintln!("paint failed: {e}");
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_CLOSE => {
                // Close the controller explicitly so the WebView2 process group shuts down.
                let controller = with_state(|s| {
                    s.webview = None;
                    s.controller.take()
                })
                .flatten();
                if let Some(c) = controller {
                    let _ = c.Close();
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                STATE.with(|s| s.borrow_mut().take());
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
