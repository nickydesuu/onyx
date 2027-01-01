//! Drawing and animation on top of Windows.UI.Composition and Direct2D.
//!
//! Animations run inside the Windows compositor, not in this process, so an
//! idle bar executes no code at all.

pub mod icons;
pub mod shape;

use windows::{
    core::{h, w, Interface, Result, HSTRING, PCWSTR},
    Foundation::{Size, TimeSpan},
    Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat},
    System::DispatcherQueueController,
    UI::{
        Color,
        Composition::{Desktop::DesktopWindowTarget, *},
    },
    Win32::{
        Foundation::{HMODULE, HWND, POINT},
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_SDK_VERSION,
            },
            DirectWrite::*,
            Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH},
            Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice},
        },
        System::WinRT::{
            Composition::*, CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE,
            DQTYPE_THREAD_CURRENT,
        },
    },
};
use windows_numerics::{Matrix3x2, Vector2, Vector3};

pub use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1 as Bitmap;
pub use windows::UI::Composition::{ContainerVisual, SpriteVisual};

pub type Rgba = (f32, f32, f32, f32);

#[derive(Clone, Copy, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
pub struct Font {
    pub size: f32,
    pub semibold: bool,
    pub align: Align,
}

pub struct Gfx {
    compositor: Compositor,
    device: CompositionGraphicsDevice,
    d2d: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    /// Multiplies animation durations; 0 applies changes at once.
    pub time_scale: f32,
    /// Font family of every text; empty for the one of Windows 11.
    pub font: HSTRING,
    /// Colors are written as if everything were white over black. These are
    /// what white and black turn into, with the same transparency.
    pub ink: (f32, f32, f32),
    pub paper: (f32, f32, f32),
    _queue: DispatcherQueueController,
}

/// A window's visual tree. Dropping it blanks the window.
pub struct Scene {
    _target: DesktopWindowTarget,
    pub root: ContainerVisual,
}

/// A sprite showing a bitmap surface that can be redrawn.
pub struct Layer {
    pub visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    scale: f32,
}

impl Gfx {
    /// The calling thread must have COM initialised and pump messages.
    pub fn new() -> Result<Self> {
        unsafe {
            let queue = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_NONE,
            })?;
            let compositor = Compositor::new()?;
            let d3d = d3d_device(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| d3d_device(D3D_DRIVER_TYPE_WARP))?;
            let d2d_device = D2D1CreateDevice(&d3d.cast::<IDXGIDevice>()?, None)?;
            let d2d = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let device = compositor.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d_device)?;
            let dwrite = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                compositor,
                device,
                d2d,
                dwrite,
                time_scale: 1.0,
                font: HSTRING::new(),
                ink: (1.0, 1.0, 1.0),
                paper: (0.0, 0.0, 0.0),
                _queue: queue,
            })
        }
    }

    pub fn scene(&self, hwnd: HWND) -> Result<Scene> {
        let on = 1i32;
        unsafe {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as *const _, 4);
            let target = self.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)?;
            let root = self.compositor.CreateContainerVisual()?;
            target.SetRoot(&root)?;
            Ok(Scene { _target: target, root })
        }
    }

    pub fn container(&self) -> Result<ContainerVisual> {
        self.compositor.CreateContainerVisual()
    }

    /// Blurred view of whatever is behind the window.
    pub fn glass(&self) -> Result<SpriteVisual> {
        let v = self.compositor.CreateSpriteVisual()?;
        v.SetBrush(&self.compositor.CreateHostBackdropBrush()?)?;
        Ok(v)
    }

    pub fn solid(&self, color: Rgba) -> Result<SpriteVisual> {
        let v = self.compositor.CreateSpriteVisual()?;
        v.SetBrush(&self.color_brush(color)?)?;
        Ok(v)
    }

    fn themed(&self, (r, g, b, a): Rgba) -> Rgba {
        let (r, g, b) = match (r, g, b) {
            (1.0, 1.0, 1.0) => self.ink,
            (0.0, 0.0, 0.0) => self.paper,
            other => other,
        };
        (r, g, b, a)
    }

    fn color_brush(&self, color: Rgba) -> Result<CompositionColorBrush> {
        let (r, g, b, a) = self.themed(color);
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        self.compositor.CreateColorBrushWithColor(Color { A: c(a), R: c(r), G: c(g), B: c(b) })
    }

    pub fn round_clip(&self, v: &ContainerVisual, w: f32, h: f32, radius: f32) -> Result<()> {
        let r = Vector2 { X: radius, Y: radius };
        v.SetClip(&self.compositor.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, r, r, r, r)?)
    }

    /// `w` and `h` are in 96-dpi units; `scale` converts them to pixels.
    pub fn layer(&self, w: f32, h: f32, scale: f32) -> Result<Layer> {
        // A hair less, so that rounding errors do not add a pixel.
        let up = |v: f32| (v * scale - 0.01).ceil().max(1.0);
        let (w, h) = (up(w), up(h));
        let surface = self.device.CreateDrawingSurface(
            Size { Width: w, Height: h },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        let visual = self.compositor.CreateSpriteVisual()?;
        visual.SetSize(Vector2 { X: w, Y: h })?;
        visual.SetBrush(&self.compositor.CreateSurfaceBrushWithSurface(&surface)?)?;
        Ok(Layer { visual, surface, scale })
    }

    pub fn draw(&self, layer: &Layer, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        unsafe {
            let target: ICompositionDrawingSurfaceInterop = layer.surface.cast()?;
            let mut at = POINT::default();
            let ctx: ID2D1DeviceContext = target.BeginDraw(None, &mut at)?;
            ctx.SetTransform(&Matrix3x2 {
                M11: layer.scale,
                M12: 0.0,
                M21: 0.0,
                M22: layer.scale,
                M31: at.x as f32,
                M32: at.y as f32,
            });
            ctx.Clear(Some(&D2D1_COLOR_F::default()));
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let drawn = f(&Canvas { ctx: &ctx, gfx: self });
            target.EndDraw()?;
            drawn
        }
    }

    /// Draws in memory instead of on the screen: premultiplied BGRA.
    pub fn snapshot(&self, w: f32, h: f32, scale: f32, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<(u32, u32, Vec<u8>)> {
        let size = D2D_SIZE_U { width: (w * scale).ceil() as u32, height: (h * scale).ceil() as u32 };
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
        let new = |options| unsafe {
            let how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: format,
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: options,
                ..Default::default()
            };
            self.d2d.CreateBitmap(size, None, 0, &how)
        };
        unsafe {
            let target = new(D2D1_BITMAP_OPTIONS_TARGET)?;
            let copy = new(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW)?;
            self.d2d.SetTarget(&target);
            self.d2d.BeginDraw();
            self.d2d.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 });
            self.d2d.Clear(Some(&D2D1_COLOR_F::default()));
            self.d2d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let drawn = f(&Canvas { ctx: &self.d2d, gfx: self });
            let ended = self.d2d.EndDraw(None, None);
            self.d2d.SetTarget(None);
            drawn.and(ended)?;
            copy.CopyFromBitmap(None, &target, None)?;
            let map = copy.Map(D2D1_MAP_OPTIONS_READ)?;
            let row = size.width as usize * 4;
            let mut out = Vec::with_capacity(row * size.height as usize);
            for y in 0..size.height as usize {
                out.extend_from_slice(std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), row));
            }
            copy.Unmap()?;
            Ok((size.width, size.height, out))
        }
    }

    /// `pixels` is premultiplied BGRA, top row first.
    pub fn bitmap(&self, pixels: &[u8], width: u32, height: u32) -> Result<Bitmap> {
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        unsafe {
            self.d2d.CreateBitmap(D2D_SIZE_U { width, height }, Some(pixels.as_ptr() as *const _), width * 4, &props)
        }
    }

    pub fn text_width(&self, text: &str, font: Font) -> f32 {
        let run = || unsafe {
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let layout = self.dwrite.CreateTextLayout(&utf16, &self.format(font)?, 10_000.0, 100.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Result::Ok(m.widthIncludingTrailingWhitespace)
        };
        run().unwrap_or(0.0)
    }

    fn format(&self, font: Font) -> Result<IDWriteTextFormat> {
        let own = PCWSTR(self.font.as_ptr());
        let family = if self.font.is_empty() { w!("Segoe UI Variable Text") } else { own };
        unsafe { format_in(&self.dwrite, family, font) }
    }

    /// Scales a delay that has to match an animation.
    pub fn after(&self, ms: u32) -> u32 {
        ((ms as f32 * self.time_scale) as u32).max(1)
    }

    pub fn spring_scale(&self, v: &impl Interface, to: f32) -> Result<()> {
        if self.time_scale == 0.0 {
            return set_scale(v, to);
        }
        let v = &v.cast()?;
        self.spring(v, h!("Scale.X"), to, 0.6, 45)?;
        self.spring(v, h!("Scale.Y"), to, 0.6, 45)
    }

    pub fn spring_offset(&self, v: &impl Interface, x: f32, y: f32) -> Result<()> {
        if self.time_scale == 0.0 {
            return place(v, x, y);
        }
        let (x, y) = (x.round(), y.round());
        let v = &v.cast()?;
        self.spring(v, h!("Offset.X"), x, 0.86, 48)?;
        self.spring(v, h!("Offset.Y"), y, 0.86, 48)
    }

    // One axis at a time: windows-rs can box an f32 but not a Vector3.
    fn spring(
        &self,
        v: &CompositionObject,
        prop: &windows::core::HSTRING,
        to: f32,
        damping: f32,
        ms: i64,
    ) -> Result<()> {
        use windows::Foundation::{IReference, PropertyValue};
        let a = self.compositor.CreateSpringScalarAnimation()?;
        a.SetFinalValue(&PropertyValue::CreateSingle(to)?.cast::<IReference<f32>>()?)?;
        a.SetDampingRatio(damping)?;
        a.SetPeriod(self.millis(ms))?;
        v.StartAnimation(prop, &a)
    }
    pub fn fade(&self, v: &impl Interface, to: f32, ms: i64) -> Result<()> {
        let v: Visual = v.cast()?;
        if self.time_scale == 0.0 {
            v.StopAnimation(h!("Opacity"))?;
            return v.SetOpacity(to);
        }
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1.0, to)?;
        a.SetDuration(self.millis(ms))?;
        v.StartAnimation(h!("Opacity"), &a)
    }

    /// Stretches `v` from `from` (0 to 1) to its whole width in `left`, or
    /// leaves it still. Windows moves it, so it costs nothing here.
    pub fn fill_up(&self, v: &SpriteVisual, from: f32, left: Option<std::time::Duration>) -> Result<()> {
        v.StopAnimation(h!("Scale.X"))?;
        v.SetScale(Vector3 { X: from, Y: 1.0, Z: 1.0 })?;
        let Some(left) = left.filter(|l| !l.is_zero()) else { return Ok(()) };
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        let steady = self.compositor.CreateLinearEasingFunction()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &steady)?;
        a.SetDuration(TimeSpan { Duration: (left.as_nanos() / 100) as i64 })?;
        v.StartAnimation(h!("Scale.X"), &a)
    }

    fn millis(&self, ms: i64) -> TimeSpan {
        TimeSpan { Duration: (ms as f32 * 10_000.0 * self.time_scale) as i64 }
    }
}

/// Whether dark symbols are easier to see on it than white ones.
pub fn is_bright((r, g, b, _): Rgba) -> bool {
    0.299 * r + 0.587 * g + 0.114 * b > 0.72
}

/// Moves without animating, cancelling any animation in progress. It always
/// ends on a whole pixel: in between, Windows blurs what is drawn on it.
pub fn place(v: &impl Interface, x: f32, y: f32) -> Result<()> {
    let v: Visual = v.cast()?;
    v.StopAnimation(h!("Offset.X"))?;
    v.StopAnimation(h!("Offset.Y"))?;
    v.SetOffset(Vector3 { X: x.round(), Y: y.round(), Z: 0.0 })
}

pub fn set_scale(v: &impl Interface, s: f32) -> Result<()> {
    let v: Visual = v.cast()?;
    v.StopAnimation(h!("Scale.X"))?;
    v.StopAnimation(h!("Scale.Y"))?;
    v.SetScale(Vector3 { X: s, Y: s, Z: 1.0 })
}

pub fn resize(v: &impl Interface, w: f32, h: f32) -> Result<()> {
    let v: Visual = v.cast()?;
    v.SetSize(Vector2 { X: w, Y: h })
}

pub fn center(v: &impl Interface, x: f32, y: f32) -> Result<()> {
    let v: Visual = v.cast()?;
    v.SetCenterPoint(Vector3 { X: x, Y: y, Z: 0.0 })
}

/// Adds `child` in front of the existing children.
pub fn push(parent: &ContainerVisual, child: &impl Interface) -> Result<()> {
    parent.Children()?.InsertAtTop(&child.cast::<Visual>()?)
}

unsafe fn d3d_device(kind: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    unsafe {
        D3D11CreateDevice(
            None,
            kind,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?
    };
    Ok(device.expect("D3D11CreateDevice succeeded"))
}


unsafe fn format_in(dwrite: &IDWriteFactory, family: windows::core::PCWSTR, font: Font) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = dwrite.CreateTextFormat(
            family,
            None,
            if font.semibold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL },
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            font.size,
            w!(""),
        )?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetTextAlignment(match font.align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        })?;
        let sign = dwrite.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(
            &DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() },
            &sign,
        )?;
        Ok(f)
    }
}

/// Immediate drawing in 96-dpi units.
pub struct Canvas<'a> {
    ctx: &'a ID2D1DeviceContext,
    gfx: &'a Gfx,
}

impl Canvas<'_> {
    fn brush(&self, color: Rgba) -> Result<ID2D1SolidColorBrush> {
        let (r, g, b, a) = self.gfx.themed(color);
        unsafe { self.ctx.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a }, None) }
    }

    pub fn fill(&self, r: Rect, radius: f32, color: Rgba) -> Result<()> {
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillRoundedRectangle(&rr, &self.brush(color)?) };
        Ok(())
    }

    /// One-unit line just inside `r`.
    pub fn stroke(&self, r: Rect, radius: f32, color: Rgba) -> Result<()> {
        let inner = Rect::new(r.x + 0.5, r.y + 0.5, r.w - 1.0, r.h - 1.0);
        let rr = D2D1_ROUNDED_RECT { rect: inner.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.ctx.DrawRoundedRectangle(&rr, &self.brush(color)?, 1.0, None) };
        Ok(())
    }

    /// Circle line of `width`, inside `r`.
    pub fn ring(&self, r: Rect, width: f32, color: Rgba) -> Result<()> {
        let radius = (r.w - width) / 2.0;
        let center = Vector2 { X: r.x + r.w / 2.0, Y: r.y + r.h / 2.0 };
        let ellipse = D2D1_ELLIPSE { point: center, radiusX: radius, radiusY: radius };
        unsafe { self.ctx.DrawEllipse(&ellipse, &self.brush(color)?, width, None) };
        Ok(())
    }

    /// With round ends.
    pub fn line(&self, a: (f32, f32), b: (f32, f32), width: f32, color: Rgba) -> Result<()> {
        let point = |p: (f32, f32)| Vector2 { X: p.0, Y: p.1 };
        unsafe { self.ctx.DrawLine(point(a), point(b), &self.brush(color)?, width, &self.round_ends()?) };
        Ok(())
    }

    /// Part of a circle line inside `r`, clockwise from the top. `part` goes
    /// from 0 to 1.
    pub fn arc(&self, r: Rect, width: f32, part: f32, color: Rgba) -> Result<()> {
        let part = part.clamp(0.0, 1.0);
        if part > 0.995 {
            return self.ring(r, width, color);
        }
        let radius = (r.w - width) / 2.0;
        let (x, y, a) = (r.x + r.w / 2.0, r.y + r.h / 2.0, part * std::f32::consts::TAU);
        unsafe {
            let path = self.ctx.GetFactory()?.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(Vector2 { X: x, Y: y - radius }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: x + a.sin() * radius, Y: y - a.cos() * radius },
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if part > 0.5 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            self.ctx.DrawGeometry(&path, &self.brush(color)?, width, &self.round_ends()?);
        }
        Ok(())
    }

    fn round_ends(&self) -> Result<ID2D1StrokeStyle> {
        let how = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            ..Default::default()
        };
        unsafe { self.ctx.GetFactory()?.CreateStrokeStyle(&how, None) }
    }

    /// Text in several lines, from the top.
    pub fn paragraph(&self, text: &str, r: Rect, font: Font, color: Rgba) -> Result<()> {
        let format = self.gfx.format(font)?;
        unsafe {
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        }
        self.draw_text(text, format, r, color)
    }

    /// On whole pixels, so that it stays sharp.
    pub fn image(&self, bmp: &Bitmap, r: Rect) {
        unsafe {
            let mut t = Matrix3x2::default();
            self.ctx.GetTransform(&mut t);
            let x = |v: f32| ((v * t.M11 + t.M31).round() - t.M31) / t.M11;
            let y = |v: f32| ((v * t.M22 + t.M32).round() - t.M32) / t.M22;
            let (left, top) = (x(r.x), y(r.y));
            let r = Rect::new(left, top, x(r.x + r.w) - left, y(r.y + r.h) - top);
            self.ctx.DrawBitmap(bmp, Some(&r.d2d()), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None)
        };
    }

    /// Runs `f` without letting it draw outside `r`.
    pub fn clipped(&self, r: Rect, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        unsafe { self.ctx.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        let done = f(self);
        unsafe { self.ctx.PopAxisAlignedClip() };
        done
    }

    /// Runs `f` with everything moved by `x` and `y`.
    pub fn shifted(&self, x: f32, y: f32, f: impl FnOnce(&Canvas) -> Result<()>) -> Result<()> {
        unsafe {
            let mut before = Matrix3x2::default();
            self.ctx.GetTransform(&mut before);
            let moved = Matrix3x2 { M31: before.M31 + x * before.M11, M32: before.M32 + y * before.M22, ..before };
            self.ctx.SetTransform(&moved);
            let done = f(self);
            self.ctx.SetTransform(&before);
            done
        }
    }

    /// Fills `r` with the middle of the picture, without stretching it.
    pub fn picture(&self, bmp: &Bitmap, r: Rect, radius: f32, opacity: f32) -> Result<()> {
        unsafe {
            let size = bmp.GetSize();
            let k = (r.w / size.width).max(r.h / size.height);
            let place = Matrix3x2 {
                M11: k,
                M12: 0.0,
                M21: 0.0,
                M22: k,
                M31: r.x + (r.w - size.width * k) / 2.0,
                M32: r.y + (r.h - size.height * k) / 2.0,
            };
            let how = D2D1_BITMAP_BRUSH_PROPERTIES1 {
                extendModeX: D2D1_EXTEND_MODE_CLAMP,
                extendModeY: D2D1_EXTEND_MODE_CLAMP,
                interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
            };
            let brush = self.ctx.CreateBitmapBrush(bmp, Some(&how), Some(&D2D1_BRUSH_PROPERTIES { opacity, transform: place }))?;
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.ctx.FillRoundedRectangle(&rr, &brush);
        }
        Ok(())
    }

    pub fn text(&self, text: &str, r: Rect, font: Font, color: Rgba) -> Result<()> {
        self.draw_text(text, self.gfx.format(font)?, r, color)
    }

    /// A character of the Windows 11 icon font.
    pub fn symbol(&self, c: char, r: Rect, font: Font, color: Rgba) -> Result<()> {
        let format = unsafe { format_in(&self.gfx.dwrite, w!("Segoe Fluent Icons"), font)? };
        self.draw_text(c.encode_utf8(&mut [0; 4]), format, r, color)
    }

    fn draw_text(&self, text: &str, format: IDWriteTextFormat, r: Rect, color: Rgba) -> Result<()> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            self.ctx.DrawText(
                &utf16,
                &format,
                &r.d2d(),
                &self.brush(color)?,
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
        Ok(())
    }
}
