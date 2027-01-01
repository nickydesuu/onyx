//! The background of a bar: glass, tint and border, able to morph between a
//! floating pill and a full-width strip. Windows animates all of it.

use crate::{push, resize, Gfx, Rect, Rgba};
use windows::{
    core::{h, Interface, Result, HSTRING},
    UI::{Color, Composition::*},
};
use windows_numerics::{Vector2, Vector3};

pub struct Shape {
    pub visual: ContainerVisual,
    sheets: ContainerVisual,
    /// The blurred view of what is behind, and its size.
    glass: Option<(SpriteVisual, Vector2)>,
    /// Both the clip and the border follow it, so they cannot drift apart.
    outline: CompositionRoundedRectangleGeometry,
}

/// How long a morph takes at normal speed.
pub const MORPH_MS: i64 = 460;

impl Gfx {
    /// `w` and `h` are the largest size it will ever take, in pixels.
    pub fn shape(&self, w: f32, h: f32, tint: Rgba, glass: bool, line: Rgba, thickness: f32) -> Result<Shape> {
        let c = &self.compositor;
        let visual = c.CreateContainerVisual()?;
        let sheets = c.CreateContainerVisual()?;
        let mut list = Vec::new();
        if glass {
            list.push(self.glass()?);
        }
        list.push(self.solid(tint)?);
        let blur = glass.then(|| (list[0].clone(), Vector2 { X: w, Y: h }));
        for sheet in &list {
            resize(sheet, w, h)?;
            push(&sheets, sheet)?;
        }
        let outline = c.CreateRoundedRectangleGeometry()?;
        sheets.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
        push(&visual, &sheets)?;

        let stroke = c.CreateSpriteShapeWithGeometry(&outline)?;
        stroke.SetStrokeBrush(&self.color_brush(line)?)?;
        stroke.SetStrokeThickness(thickness)?;
        let border = c.CreateShapeVisual()?;
        resize(&border, w, h)?;
        border.Shapes()?.Append(&stroke)?;
        push(&visual, &border)?;
        Ok(Shape { visual, sheets, glass: blur, outline })
    }

    /// Windows can leave the blur with the picture of a window that is no longer
    /// there. While the glass changes it looks again, so this stretches it for a
    /// moment, past the edge where it is not seen.
    pub fn stir(&self, s: &Shape) -> Result<()> {
        let Some((glass, size)) = &s.glass else { return Ok(()) };
        let a = self.compositor.CreateVector2KeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, *size)?;
        a.InsertKeyFrame(0.5, Vector2 { X: size.X, Y: size.Y + 4.0 })?;
        a.InsertKeyFrame(1.0, *size)?;
        // Longer than the animation of a window that closes or minimises.
        a.SetDuration(windows::Foundation::TimeSpan { Duration: 7_000_000 })?;
        glass.StartAnimation(h!("Size"), &a)
    }

    /// Light falling on the glass from above. `w` and `h` as in `shape`.
    pub fn shine(&self, s: &Shape, w: f32, h: f32) -> Result<()> {
        let c = &self.compositor;
        let brush = c.CreateLinearGradientBrush()?;
        brush.SetStartPoint(Vector2 { X: 0.5, Y: 0.0 })?;
        brush.SetEndPoint(Vector2 { X: 0.5, Y: 1.0 })?;
        for (at, a) in [(0.0, 70), (0.12, 34), (0.55, 10), (1.0, 26)] {
            let white = Color { A: a, R: 255, G: 255, B: 255 };
            brush.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, white)?)?;
        }
        let v = c.CreateSpriteVisual()?;
        v.SetBrush(&brush)?;
        resize(&v, w, h)?;
        push(&s.sheets, &v)
    }

    /// Moves to `r` (pixels). The border sits half a line inside.
    pub fn morph(&self, s: &Shape, r: Rect, radius: f32, animate: bool) -> Result<()> {
        let offset = Vector2 { X: r.x + 0.5, Y: r.y + 0.5 };
        let size = Vector2 { X: r.w - 1.0, Y: r.h - 1.0 };
        let corner = Vector2 { X: radius, Y: radius };
        let o = &s.outline;
        if !animate || self.time_scale == 0.0 {
            for p in [h!("Offset"), h!("Size"), h!("CornerRadius")] {
                o.StopAnimation(p)?;
            }
            o.SetOffset(offset)?;
            o.SetSize(size)?;
            return o.SetCornerRadius(corner);
        }
        let go = |p: &HSTRING, to: Vector2| {
            let a = self.compositor.CreateVector2KeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, to, &self.ease()?)?;
            a.SetDuration(self.millis(MORPH_MS))?;
            o.StartAnimation(p, &a)
        };
        go(h!("Offset"), offset)?;
        go(h!("Size"), size)?;
        go(h!("CornerRadius"), corner)
    }

    /// Same motion as `morph`, for what rides on the shape.
    pub fn glide(&self, v: &impl Interface, x: f32, y: f32, animate: bool) -> Result<()> {
        if !animate || self.time_scale == 0.0 {
            v.cast::<Visual>()?.StopAnimation(h!("Offset"))?;
            return crate::place(v, x, y);
        }
        let a = self.compositor.CreateVector3KeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { X: x.round(), Y: y.round(), Z: 0.0 }, &self.ease()?)?;
        a.SetDuration(self.millis(MORPH_MS))?;
        v.cast::<Visual>()?.StartAnimation(h!("Offset"), &a)
    }

    /// Leaves quickly and settles slowly, without bouncing.
    fn ease(&self) -> Result<CubicBezierEasingFunction> {
        self.compositor.CreateCubicBezierEasingFunction(Vector2 { X: 0.3, Y: 0.9 }, Vector2 { X: 0.25, Y: 1.0 })
    }
}
