//! What a window shows: the live HyperGlass of `rf-glass` behind, and in front of it a transparent Direct2D picture.

use rf_glass::{GlassEffects, GlassOptions, GlassState, LookParams};
use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::look::Color;

/// The glass of one window.
pub struct Glass {
    id: isize,
    attached: bool,
}

impl Glass {
    pub fn new(hwnd: HWND) -> Glass {
        Glass { id: hwnd.0 as isize, attached: false }
    }

    /// Gives the window its glass, or changes the glass it has.
    pub fn cut(&mut self, dark: bool, radius_px: f32, look: LookParams) {
        let options = GlassOptions { radius_px: Some(radius_px), cut_corners: true, ..GlassOptions::window(dark) };
        rf_glass::set_look(look);
        if self.attached {
            rf_glass::set_options(self.id, options);
        } else {
            self.attached = rf_glass::attach_with(self.id, options);
        }
    }

    pub fn remove(&mut self) {
        rf_glass::detach(self.id);
        self.attached = false;
    }

    pub fn set_opacity(&self, opacity: f32) {
        if self.attached {
            rf_glass::set_effects(self.id, GlassEffects { opacity, ..GlassEffects::default() });
        }
    }

    pub fn state(&self) -> GlassState {
        rf_glass::state(self.id)
    }

    pub fn running(&self) -> bool {
        self.attached && self.state() == GlassState::Running
    }

    /// How bright the picture behind the glass is, 0 to 1.
    pub fn luma(&self) -> Option<f32> {
        rf_glass::backdrop_luma(self.id)
    }

    /// The window has just been shown: its glass draws a fresh picture.
    pub fn shown(&self) {
        rf_glass::shown(self.id);
    }

    pub fn pointer_over(&self) {
        rf_glass::pointer_over(self.id);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
}

/// How a piece of text is set. The size is in device px.
#[derive(Clone, Copy)]
pub struct Type {
    pub size: f32,
    pub bold: bool,
    pub align: Align,
    pub wrap: bool,
}

impl Type {
    pub const fn new(size: f32) -> Type {
        Type { size, bold: false, align: Align::Left, wrap: false }
    }

    pub const fn bold(self) -> Type {
        Type { bold: true, ..self }
    }

    pub const fn align(self, align: Align) -> Type {
        Type { align, ..self }
    }

    pub const fn wrap(self) -> Type {
        Type { wrap: true, ..self }
    }
}

/// DirectWrite, which measures without a window.
pub struct Fonts {
    write: IDWriteFactory,
    symbols: HSTRING,
}

impl Fonts {
    pub fn new() -> Result<Fonts> {
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            // Windows 10 has the same symbols under the older name.
            let (mut fonts, mut at, mut has) = (None, 0, BOOL(0));
            write.GetSystemFontCollection(&mut fonts, false)?;
            if let Some(f) = fonts {
                f.FindFamilyName(w!("Segoe Fluent Icons"), &mut at, &mut has)?;
            }
            let symbols = HSTRING::from(if has.as_bool() { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
            Ok(Fonts { write, symbols })
        }
    }

    fn layout(&self, text: &str, font: &HSTRING, t: Type, width: f32, height: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let weight = if t.bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let format = self.write.CreateTextFormat(font, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, t.size, w!(""))?;
            format.SetWordWrapping(if t.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            let dots = self.write.CreateEllipsisTrimmingSign(&format)?;
            format.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?;
            format.SetParagraphAlignment(if t.wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER })?;
            format.SetTextAlignment(match t.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            })?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            self.write.CreateTextLayout(&wide, &format, width.max(0.0), height.max(0.0))
        }
    }

    /// How wide a line is, in the unit of the size.
    pub fn measure(&self, text: &str, font: &str, t: Type) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        match self.layout(text, &HSTRING::from(font), t, 10_000.0, 100.0) {
            Ok(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => m.widthIncludingTrailingWhitespace,
            _ => 0.0,
        }
    }
}

/// The picture in front of one window's glass.
pub struct Canvas {
    /// The graphics device, shared by the windows' canvases.
    dxgi: IDXGIDevice,
    d2d: ID2D1DeviceContext,
    factory: ID2D1Factory,
    round_caps: ID2D1StrokeStyle,
    swap: IDXGISwapChain1,
    comp: IDCompositionDevice,
    opacity: IDCompositionEffectGroup,
    // (held: the picture goes with them)
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub fonts: Fonts,
    size: (u32, u32),
}

impl Canvas {
    /// A canvas for this window, on the graphics device of `other` when there is one.
    pub fn new(hwnd: HWND, other: Option<&Canvas>) -> Result<Canvas> {
        unsafe {
            let device = |kind| {
                let mut d3d: Option<ID3D11Device> = None;
                D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None)?;
                d3d.ok_or_else(windows::core::Error::empty)
            };
            let dxgi: IDXGIDevice = match other {
                Some(o) => o.dxgi.clone(),
                None => device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| device(D3D_DRIVER_TYPE_WARP))?.cast()?,
            };
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 1,
                Height: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let maker: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let swap = maker.CreateSwapChainForComposition(&dxgi, &desc, None)?;
            let d2d = D2D1CreateDevice(&dxgi, None)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let factory = d2d.GetFactory()?;
            let round_caps = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 1.0, ..Default::default() },
                None,
            )?;
            // The glass is a second target of the same window, behind this one (`topmost` is false there).
            let comp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = comp.CreateTargetForHwnd(hwnd, true)?;
            let visual = comp.CreateVisual()?;
            let opacity = comp.CreateEffectGroup()?;
            visual.SetEffect(&opacity)?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            Ok(Canvas { dxgi, d2d, factory, round_caps, swap, comp, opacity, _target: target, _visual: visual, fonts: Fonts::new()?, size: (1, 1) })
        }
    }

    /// Fades the whole picture without drawing it again.
    pub fn set_opacity(&self, opacity: f32) -> Result<()> {
        unsafe {
            self.opacity.SetOpacity2(opacity)?;
            self.comp.Commit()
        }
    }

    pub fn render(&mut self, (width, height): (u32, u32), draw: impl FnOnce(&Self) -> Result<()>) -> Result<()> {
        unsafe {
            if self.size != (width, height) {
                self.d2d.SetTarget(None);
                self.swap.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
                self.size = (width, height);
            }
            let surface: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let target = self.d2d.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.d2d.SetTarget(&target);
            self.d2d.BeginDraw();
            self.d2d.Clear(None);
            let drawn = draw(self);
            let ended = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None);
            drawn.and(ended)?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            self.comp.Commit()
        }
    }

    fn brush(&self, c: Color) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.d2d.CreateSolidColorBrush(&D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }, None) }
    }

    /// Draws only inside the box, whose edges are whole pixels.
    pub fn clipped(&self, r: Box2, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe {
            self.d2d.PushAxisAlignedClip(&r.rounded(0.0).rect, D2D1_ANTIALIAS_MODE_ALIASED);
            let drawn = draw();
            self.d2d.PopAxisAlignedClip();
            drawn
        }
    }

    pub fn fill(&self, r: Box2, radius: f32, c: Color) -> Result<()> {
        unsafe { self.d2d.FillRoundedRectangle(&r.rounded(radius), &self.brush(c)?) };
        Ok(())
    }

    /// An outline inside the box.
    pub fn outline(&self, r: Box2, radius: f32, line: f32, c: Color) -> Result<()> {
        let h = line / 2.0;
        let inner = Box2 { x: r.x + h, y: r.y + h, w: r.w - line, h: r.h - line };
        unsafe { self.d2d.DrawRoundedRectangle(&inner.rounded((radius - h).max(0.0)), &self.brush(c)?, line, None) };
        Ok(())
    }

    pub fn circle(&self, x: f32, y: f32, r: f32, c: Color) -> Result<()> {
        unsafe { self.d2d.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: r, radiusY: r }, &self.brush(c)?) };
        Ok(())
    }

    pub fn text(&self, text: &str, font: &str, t: Type, r: Box2, c: Color) -> Result<()> {
        self.set(text, &HSTRING::from(font), t, r, c)
    }

    /// A symbol of the system's icon font in the middle of the box.
    pub fn symbol(&self, glyph: &str, size: f32, r: Box2, c: Color) -> Result<()> {
        self.set(glyph, &self.fonts.symbols, Type::new(size).align(Align::Center), r, c)
    }

    fn set(&self, text: &str, font: &HSTRING, t: Type, r: Box2, c: Color) -> Result<()> {
        let layout = self.fonts.layout(text, font, t, r.w, r.h)?;
        unsafe { self.d2d.DrawTextLayout(Vector2 { X: r.x, Y: r.y }, &layout, &self.brush(c)?, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        Ok(())
    }

    /// Draws in the 18 x 18 field of an icon whose top left is at (x, y), `size` px wide.
    fn icon(&self, x: f32, y: f32, size: f32, draw: impl FnOnce() -> Result<()>) -> Result<()> {
        let k = size / 18.0;
        unsafe {
            self.d2d.SetTransform(&Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y });
            let drawn = draw();
            self.d2d.SetTransform(&Matrix3x2::identity());
            drawn
        }
    }

    fn path(&self, from: Vector2, closed: bool, build: impl FnOnce(&ID2D1GeometrySink)) -> Result<ID2D1PathGeometry> {
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(from, D2D1_FIGURE_BEGIN_HOLLOW);
            build(&sink);
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close()?;
            Ok(path)
        }
    }

    pub fn calendar_icon(&self, x: f32, y: f32, size: f32, c: Color) -> Result<()> {
        self.icon(x, y, size, || {
            let brush = self.brush(c)?;
            let line = |x0, y0, x1, y1| unsafe {
                self.d2d.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &brush, 1.4, &self.round_caps);
            };
            self.outline(Box2 { x: 1.8, y: 2.8, w: 14.4, h: 13.6 }, 3.2, 1.4, c)?;
            line(2.5, 7.1, 15.5, 7.1);
            line(5.8, 1.4, 5.8, 4.2);
            line(12.2, 1.4, 12.2, 4.2);
            for (x, y) in [(5.8, 10.0), (9.0, 10.0), (12.2, 10.0), (5.8, 13.0), (9.0, 13.0)] {
                self.circle(x, y, 0.95, c)?;
            }
            Ok(())
        })
    }

    /// A chat bubble with a telephone receiver in it.
    pub fn chat_icon(&self, x: f32, y: f32, size: f32, c: Color) -> Result<()> {
        self.icon(x, y, size, || {
            let brush = self.brush(c)?;
            let v = |x: f32, y: f32| Vector2 { X: x, Y: y };
            let on = |degrees: f32| v(9.4 + 7.2 * degrees.to_radians().cos(), 8.6 + 7.2 * degrees.to_radians().sin());
            let bubble = self.path(on(158.0), true, |s| unsafe {
                s.AddArc(&D2D1_ARC_SEGMENT { point: on(112.0), size: D2D_SIZE_F { width: 7.2, height: 7.2 }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_LARGE });
                s.AddLine(v(1.8, 16.4));
            })?;
            let receiver = self.path(v(7.0, 6.1), false, |s| unsafe {
                s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(6.9, 8.9), point2: v(9.1, 11.1), point3: v(11.9, 11.0) });
            })?;
            unsafe {
                self.d2d.DrawGeometry(&bubble, &brush, 1.4, &self.round_caps);
                self.d2d.DrawGeometry(&receiver, &brush, 1.5, &self.round_caps);
            }
            self.circle(7.1, 6.3, 1.25, c)?;
            self.circle(11.7, 10.9, 1.25, c)
        })
    }
}

/// A rectangle by its corner and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Box2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Box2 {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Box2 {
        Box2 { x, y, w, h }
    }

    pub fn scaled(self, k: f32) -> Box2 {
        Box2 { x: self.x * k, y: self.y * k, w: self.w * k, h: self.h * k }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }

    fn rounded(self, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }, radiusX: radius, radiusY: radius }
    }
}
