//! Editor state -> Vello scene. World content uses the camera transform; overlays
//! (selection, handles, marquee, frame titles, panels, toolbar) are drawn in screen
//! space so they stay crisp at any zoom.
use crate::panels::{self, PanelState};
use crate::text::TextCtx;
use crate::ui::{self, ACCENT};
use frame_core::{Camera, Editor, Handle, NodeId, NodeKind, Rect as FRect, Rgba, Vec2};
use vello::kurbo::{Affine, Rect, RoundedRect, Shape, Stroke};
use vello::peniko::{Brush, Color, Fill};
use vello::Scene;

pub fn col(c: Rgba) -> Color {
    Color::new([c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, c.a as f32 / 255.0])
}

fn screen_rect(cam: &Camera, r: FRect) -> Rect {
    let a = cam.to_screen(Vec2::new(r.x, r.y));
    let b = cam.to_screen(Vec2::new(r.right(), r.bottom()));
    Rect::new(a.x, a.y, b.x, b.y)
}

pub fn canvas_color() -> Color {
    Color::new([229.0 / 255.0, 229.0 / 255.0, 229.0 / 255.0, 1.0])
}

pub fn build(
    scene: &mut Scene,
    ed: &Editor,
    viewport: Vec2,
    dpr: f64,
    text: &mut TextCtx,
    panel_state: &PanelState,
) {
    scene.reset();
    let root = Affine::scale(dpr);
    let cam = ed.camera;
    let world = root * Affine::translate((cam.pan.x, cam.pan.y)) * Affine::scale(cam.zoom);

    // ---- scene graph ----
    for &id in ed.doc.roots() {
        draw_node(scene, ed, id, Vec2::ZERO, world);
    }

    // ---- top-level frame titles (screen space, constant size) ----
    for &id in ed.doc.roots() {
        let Some(n) = ed.doc.get(id) else { continue };
        if !matches!(n.kind, NodeKind::Frame { .. }) {
            continue;
        }
        let s = cam.to_screen(Vec2::new(n.x, n.y));
        let lit = ed.selection.contains(&id) || ed.hover == Some(id);
        let c = if lit { ACCENT } else { Color::new([0.42, 0.42, 0.42, 1.0]) };
        text.draw(scene, root, &n.name, 11.0, c, s.x, s.y - 20.0, Some(18.0));
    }

    // ---- overlays (screen space) ----
    let accent = Brush::Solid(ACCENT);
    let thin = Stroke::new(1.0);
    let abs_screen = |id: NodeId| ed.doc.abs_rect(id).map(|r| screen_rect(&cam, r));

    if let Some(id) = ed.hover {
        if !ed.selection.contains(&id) {
            if let Some(r) = abs_screen(id) {
                scene.stroke(&thin, root, &accent, None, &r);
            }
        }
    }

    for &id in &ed.selection {
        if let Some(r) = abs_screen(id) {
            scene.stroke(&thin, root, &accent, None, &r);
        }
    }

    if let Some(b) = ed.selection_bounds() {
        if ed.selection.len() > 1 {
            scene.stroke(&thin, root, &accent, None, &screen_rect(&cam, b));
        }
        if ed.handles_visible() {
            let white = Brush::Solid(Color::new([1.0, 1.0, 1.0, 1.0]));
            for h in Handle::ALL {
                let p = cam.to_screen(h.point(b));
                let sq = Rect::new(p.x - 4.0, p.y - 4.0, p.x + 4.0, p.y + 4.0);
                scene.fill(Fill::NonZero, root, &white, None, &sq);
                scene.stroke(&thin, root, &accent, None, &sq);
            }
        }
    }

    if let Some(m) = ed.marquee_rect() {
        let r = screen_rect(&cam, m);
        let tint = Brush::Solid(Color::new([13.0 / 255.0, 153.0 / 255.0, 1.0, 0.1]));
        scene.fill(Fill::NonZero, root, &tint, None, &r);
        scene.stroke(&thin, root, &accent, None, &r);
    }

    ui::draw(scene, root, viewport, ed.tool);
    panels::draw(scene, root, viewport, ed, panel_state, text);
}

/// Recursive paint. `origin` is the absolute top-left of the parent's coordinate space.
fn draw_node(scene: &mut Scene, ed: &Editor, id: NodeId, origin: Vec2, world: Affine) {
    let Some(n) = ed.doc.get(id) else { return };
    let r = FRect::new(origin.x + n.x, origin.y + n.y, n.w, n.h);
    let child_origin = Vec2::new(r.x, r.y);
    let fill = Brush::Solid(col(n.fill));
    match n.kind {
        NodeKind::Group => {
            for &c in &n.children {
                draw_node(scene, ed, c, child_origin, world);
            }
        }
        NodeKind::Frame { radius, clip } => {
            let rad = radius.min(r.w * 0.5).min(r.h * 0.5);
            let shape = RoundedRect::new(r.x, r.y, r.right(), r.bottom(), rad);
            paint(scene, world, &shape, &fill, n.stroke);
            if clip {
                scene.push_clip_layer(Fill::NonZero, world, &shape);
            }
            for &c in &n.children {
                draw_node(scene, ed, c, child_origin, world);
            }
            if clip {
                scene.pop_layer();
            }
        }
        NodeKind::Rect { radius } => {
            let rad = radius.min(r.w * 0.5).min(r.h * 0.5);
            let shape = RoundedRect::new(r.x, r.y, r.right(), r.bottom(), rad);
            paint(scene, world, &shape, &fill, n.stroke);
        }
        NodeKind::Ellipse => {
            let c = r.center();
            let shape = vello::kurbo::Ellipse::new((c.x, c.y), (r.w * 0.5, r.h * 0.5), 0.0);
            paint(scene, world, &shape, &fill, n.stroke);
        }
    }
}

fn paint(scene: &mut Scene, tf: Affine, shape: &impl Shape, fill: &Brush, stroke: Option<(Rgba, f64)>) {
    scene.fill(Fill::NonZero, tf, fill, None, shape);
    if let Some((c, w)) = stroke {
        scene.stroke(&Stroke::new(w), tf, &Brush::Solid(col(c)), None, shape);
    }
}
