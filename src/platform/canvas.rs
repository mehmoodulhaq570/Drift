//! Safe Direct2D/DirectWrite drawing for the browser chrome (ADR 0001). Coordinates are DIPs:
//! the render target runs at the window's DPI, so callers never scale by hand.

use std::cell::{Cell, RefCell};

use windows::{
    Win32::{
        Foundation::{D2DERR_RECREATE_TARGET, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::{BOOL, HSTRING, Result, w},
};
use windows_numerics::Vector2;

use super::window;
use crate::models::{Color, RectF};

pub struct Canvas {
    hwnd: HWND,
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    round: ID2D1StrokeStyle,
    /// Decodes favicons; `None` if WIC is unavailable (favicons then fall back to a glyph).
    wic: Option<IWICImagingFactory>,
    target: Option<Target>,
    /// Bumped whenever the render target is recreated, invalidating cached bitmaps.
    generation: Cell<u64>,
}

/// A decoded image (premultiplied BGRA, owned pixels), drawn as a Direct2D bitmap that is
/// created on first use for the current render target.
pub struct Image {
    pixels: IWICBitmap,
    bitmap: RefCell<Option<(u64, ID2D1Bitmap)>>,
}

/// Device-dependent resources; recreated after `D2DERR_RECREATE_TARGET` (e.g. a GPU reset).
struct Target {
    rt: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Semibold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Leading,
    Center,
}

/// A single-line text style: vertically centered, ellipsis when it doesn't fit.
#[derive(Clone)]
pub struct TextFormat(IDWriteTextFormat);

/// One segment of a path, in DIPs.
#[derive(Clone, Copy, Debug)]
pub enum PathOp {
    Move(f32, f32),
    Line(f32, f32),
    /// Circular arc to the point, clockwise when `clockwise`.
    Arc {
        x: f32,
        y: f32,
        radius: f32,
        clockwise: bool,
        large: bool,
    },
    Close,
}

impl Canvas {
    pub fn new(hwnd: HWND) -> Result<Self> {
        // SAFETY: factory creation only needs COM, which the UI thread initialised.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )?;
            let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
            Ok(Self {
                hwnd,
                d2d,
                dwrite,
                round,
                wic,
                target: None,
                generation: Cell::new(0),
            })
        }
    }

    /// Width of `text` in `format` on one line, in DIPs, outside a paint (layout).
    pub fn measure(&self, text: &str, format: &TextFormat) -> f32 {
        measure(&self.dwrite, text, format)
    }

    /// Creates a text style using the first installed family in `families`.
    pub fn text_format(
        &self,
        families: &[&str],
        size: f32,
        weight: Weight,
        align: Align,
    ) -> Result<TextFormat> {
        let family = families
            .iter()
            .copied()
            .find(|f| self.font_exists(f))
            .or(families.last().copied())
            .unwrap_or("Segoe UI");
        let weight = match weight {
            Weight::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            Weight::Semibold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
        };
        // SAFETY: strings outlive the calls; the format is configured before it is shared.
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                &HSTRING::from(family),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetTextAlignment(match align {
                Align::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            })?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &ellipsis,
            )?;
            Ok(TextFormat(format))
        }
    }

    fn font_exists(&self, family: &str) -> bool {
        let mut collection = None;
        let mut index = 0;
        let mut exists = BOOL::default();
        // SAFETY: out-pointers reference valid locals; the name outlives the call.
        unsafe {
            self.dwrite
                .GetSystemFontCollection(&mut collection, false)
                .is_ok()
                && collection.is_some_and(|c| {
                    c.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists)
                        .is_ok()
                        && exists.as_bool()
                })
        }
    }

    /// Call on `WM_SIZE`.
    pub fn resize(&mut self) {
        if let Some(t) = &self.target {
            let size = pixel_size(self.hwnd);
            // SAFETY: valid render target; the size is at least 1×1.
            if unsafe { t.rt.Resize(&size) }.is_err() {
                self.target = None;
            }
        }
    }

    /// Call on `WM_DPICHANGED`.
    pub fn set_dpi(&mut self, dpi: u32) {
        if let Some(t) = &self.target {
            // SAFETY: valid render target.
            unsafe { t.rt.SetDpi(dpi as f32, dpi as f32) };
        }
    }

    /// Draws one frame. A lost device is recreated on the next paint.
    pub fn draw(&mut self, paint: impl FnOnce(&Frame)) -> Result<()> {
        if self.target.is_none() {
            self.target = Some(self.create_target()?);
        }
        let Some(target) = &self.target else {
            return Ok(());
        };
        let frame = Frame {
            rt: &target.rt,
            brush: &target.brush,
            d2d: &self.d2d,
            dwrite: &self.dwrite,
            round: &self.round,
            generation: self.generation.get(),
        };
        // SAFETY: BeginDraw/EndDraw are paired on the thread that owns the target.
        unsafe { target.rt.BeginDraw() };
        paint(&frame);
        // SAFETY: closes the BeginDraw above.
        match unsafe { target.rt.EndDraw(None, None) } {
            Err(e) if e.code() == D2DERR_RECREATE_TARGET => {
                self.target = None;
                window::invalidate(self.hwnd, None);
                Ok(())
            }
            other => other,
        }
    }

    /// Decodes a PNG (or any WIC format) into owned pixels; `None` if it can't be decoded.
    pub fn decode_image(&self, bytes: &[u8]) -> Option<Image> {
        let wic = self.wic.as_ref()?;
        // SAFETY: the stream reads `bytes` only during this call: the bitmap is created with
        // CacheOnLoad, copying the pixels before `bytes` can go away.
        unsafe {
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = wic
                .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let converter = wic.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;
            let pixels = wic
                .CreateBitmapFromSource(&converter, WICBitmapCacheOnLoad)
                .ok()?;
            Some(Image {
                pixels,
                bitmap: RefCell::new(None),
            })
        }
    }

    fn create_target(&self) -> Result<Target> {
        self.generation.set(self.generation.get() + 1);
        let dpi = window::dpi(self.hwnd) as f32;
        // SAFETY: hwnd is valid and the property structs are fully initialised.
        unsafe {
            let rt = self.d2d.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        // Premultiplied alpha lets Mica show through transparent pixels.
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: self.hwnd,
                    pixelSize: pixel_size(self.hwnd),
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                },
            )?;
            // ClearType needs an opaque background; the chrome draws over Mica.
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&d2d_color(Color::TRANSPARENT), None)?;
            Ok(Target { rt, brush })
        }
    }
}

fn pixel_size(hwnd: HWND) -> D2D_SIZE_U {
    let (w, h) = window::client_size(hwnd);
    D2D_SIZE_U {
        width: w.max(1) as u32,
        height: h.max(1) as u32,
    }
}

fn d2d_color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn rounded(r: RectF, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: radius,
        radiusY: radius,
    }
}

fn ellipse(center: (f32, f32), radius: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: point(center.0, center.1),
        radiusX: radius,
        radiusY: radius,
    }
}

const fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// Drawing operations valid between `BeginDraw` and `EndDraw`. Failures to build a path only
/// skip that shape; they never abort the frame.
pub struct Frame<'a> {
    rt: &'a ID2D1HwndRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
    d2d: &'a ID2D1Factory,
    dwrite: &'a IDWriteFactory,
    round: &'a ID2D1StrokeStyle,
    generation: u64,
}

impl Frame<'_> {
    fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: valid brush owned by the current target.
        unsafe { self.brush.SetColor(&d2d_color(color)) };
        self.brush
    }

    pub fn clear(&self, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw.
        unsafe { self.rt.Clear(Some(&d2d_color(color))) };
    }

    /// Width of `text` in `format` on one line, in DIPs (0 if it can't be measured).
    pub fn measure(&self, text: &str, format: &TextFormat) -> f32 {
        measure(self.dwrite, text, format)
    }

    pub fn fill_circle(&self, center: (f32, f32), radius: f32, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw; the ellipse outlives the call.
        unsafe {
            self.rt
                .FillEllipse(&ellipse(center, radius), self.brush(color))
        };
    }

    /// Draws an image scaled into `r`.
    pub fn image(&self, image: &Image, r: RectF, opacity: f32) {
        let mut cached = image.bitmap.borrow_mut();
        if cached.as_ref().is_none_or(|(g, _)| *g != self.generation) {
            // SAFETY: inside BeginDraw/EndDraw; the WIC bitmap is premultiplied BGRA.
            *cached = unsafe { self.rt.CreateBitmapFromWicBitmap(&image.pixels, None) }
                .ok()
                .map(|bitmap| (self.generation, bitmap));
        }
        if let Some((_, bitmap)) = cached.as_ref() {
            // SAFETY: inside BeginDraw/EndDraw; the bitmap belongs to this render target.
            unsafe {
                self.rt.DrawBitmap(
                    bitmap,
                    Some(&d2d_rect(r)),
                    opacity,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                )
            };
        }
    }

    pub fn fill_rect(&self, r: RectF, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw; the rect outlives the call.
        unsafe { self.rt.FillRectangle(&d2d_rect(r), self.brush(color)) };
    }

    pub fn fill_rounded(&self, r: RectF, radius: f32, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw; the rect outlives the call.
        unsafe {
            self.rt
                .FillRoundedRectangle(&rounded(r, radius), self.brush(color))
        };
    }

    /// Strokes a rounded rectangle's outline, centered on its edge.
    pub fn stroke_rounded(&self, r: RectF, radius: f32, width: f32, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw; the rect outlives the call.
        unsafe {
            self.rt
                .DrawRoundedRectangle(&rounded(r, radius), self.brush(color), width, None)
        };
    }

    /// A line with round caps.
    pub fn line(&self, from: (f32, f32), to: (f32, f32), width: f32, color: Color) {
        // SAFETY: inside BeginDraw/EndDraw.
        unsafe {
            self.rt.DrawLine(
                point(from.0, from.1),
                point(to.0, to.1),
                self.brush(color),
                width,
                self.round,
            )
        };
    }

    pub fn text(&self, text: &str, format: &TextFormat, r: RectF, color: Color) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: inside BeginDraw/EndDraw; the string and rect outlive the call.
        unsafe {
            self.rt.DrawText(
                &wide,
                &format.0,
                &d2d_rect(r),
                self.brush(color),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
    }

    /// Strokes a path with round caps and joins.
    /// Fills a closed path.
    pub fn fill_path(&self, ops: &[PathOp], color: Color) {
        if let Some(geometry) = self.geometry(ops, true) {
            // SAFETY: inside BeginDraw/EndDraw; the geometry is complete.
            unsafe { self.rt.FillGeometry(&geometry, self.brush(color), None) };
        }
    }

    pub fn stroke_path(&self, ops: &[PathOp], width: f32, color: Color) {
        if let Some(geometry) = self.geometry(ops, false) {
            // SAFETY: inside BeginDraw/EndDraw; the geometry is complete.
            unsafe {
                self.rt
                    .DrawGeometry(&geometry, self.brush(color), width, self.round)
            };
        }
    }

    /// A circular arc of `sweep_deg` degrees starting at `start_deg` (0° = 12 o'clock, clockwise).
    pub fn arc(
        &self,
        center: (f32, f32),
        radius: f32,
        start_deg: f32,
        sweep_deg: f32,
        width: f32,
        color: Color,
    ) {
        let at = |deg: f32| {
            let rad = deg.to_radians();
            (center.0 + radius * rad.sin(), center.1 - radius * rad.cos())
        };
        let (sx, sy) = at(start_deg);
        let (ex, ey) = at(start_deg + sweep_deg);
        self.stroke_path(
            &[
                PathOp::Move(sx, sy),
                PathOp::Arc {
                    x: ex,
                    y: ey,
                    radius,
                    clockwise: true,
                    large: sweep_deg > 180.0,
                },
            ],
            width,
            color,
        );
    }

    fn geometry(&self, ops: &[PathOp], filled: bool) -> Option<ID2D1PathGeometry> {
        let begin = if filled {
            D2D1_FIGURE_BEGIN_FILLED
        } else {
            D2D1_FIGURE_BEGIN_HOLLOW
        };
        // SAFETY: the sink is used only until Close(); figures are begun before segments are
        // added and ended before the next Move.
        unsafe {
            let geometry = self.d2d.CreatePathGeometry().ok()?;
            let sink = geometry.Open().ok()?;
            let mut open = false;
            for op in ops {
                match *op {
                    PathOp::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(point(x, y), begin);
                        open = true;
                    }
                    PathOp::Line(x, y) if open => sink.AddLine(point(x, y)),
                    PathOp::Arc {
                        x,
                        y,
                        radius,
                        clockwise,
                        large,
                    } if open => sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: point(x, y),
                        size: D2D_SIZE_F {
                            width: radius,
                            height: radius,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: if clockwise {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large {
                            D2D1_ARC_SIZE_LARGE
                        } else {
                            D2D1_ARC_SIZE_SMALL
                        },
                    }),
                    PathOp::Close if open => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    _ => {}
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close().ok()?;
            Some(geometry)
        }
    }
}

/// Width of `text` in `format` on one line, in DIPs (0 if it can't be measured).
fn measure(dwrite: &IDWriteFactory, text: &str, format: &TextFormat) -> f32 {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut metrics = DWRITE_TEXT_METRICS::default();
    // SAFETY: the string outlives the call; metrics is a valid out-pointer.
    unsafe {
        match dwrite.CreateTextLayout(&wide, &format.0, f32::MAX, f32::MAX) {
            Ok(layout) if layout.GetMetrics(&mut metrics).is_ok() => {
                metrics.widthIncludingTrailingWhitespace
            }
            _ => 0.0,
        }
    }
}
