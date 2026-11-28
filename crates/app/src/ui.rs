//! Custom UI drawn directly with Vello (no egui). Step 1: just the bottom toolbar.
use crate::panels::{LEFT_W, RIGHT_W};
use frame_core::{Tool, Vec2};
use vello::kurbo::{Affine, BezPath, Ellipse, Rect, RoundedRect, Stroke};
use vello::peniko::{Brush, Color, Fill};
use vello::Scene;

pub const ACCENT: Color = Color::new([13.0 / 255.0, 153.0 / 255.0, 255.0 / 255.0, 1.0]);
const BAR_BG: Color = Color::new([44.0 / 255.0, 44.0 / 255.0, 44.0 / 255.0, 1.0]);
const WHITE: Color = Color::new([1.0, 1.0, 1.0, 1.0]);

const BTN: f64 = 36.0;
const GAP: f64 = 4.0;
const PAD: f64 = 6.0;
const TOOLS: [Tool; 4] = [Tool::Select, Tool::Frame, Tool::Rect, Tool::Ellipse];

fn layout(viewport: Vec2) -> (Rect, [(Tool, Rect); 4]) {
    let n = TOOLS.len() as f64;
    let w = n * BTN + (n - 1.0) * GAP + 2.0 * PAD;
    let h = BTN + 2.0 * PAD;
    let x = (LEFT_W + (viewport.x - LEFT_W - RIGHT_W - w) * 0.5).round();
    let y = (viewport.y - h - 20.0).round();
    let bar = Rect::new(x, y, x + w, y + h);
    let btn = |i: usize| {
        let bx = x + PAD + i as f64 * (BTN + GAP);
        (TOOLS[i], Rect::new(bx, y + PAD, bx + BTN, y + PAD + BTN))
    };
    (bar, [btn(0), btn(1), btn(2), btn(3)])
}

/// Which toolbar button (if any) is under `p`. Also swallows clicks on the bar padding
/// via `over_bar` so they don't fall through to the canvas.
pub fn hit(viewport: Vec2, p: Vec2) -> Option<Tool> {
    let (_, btns) = layout(viewport);
    btns.iter()
        .find(|(_, r)| p.x >= r.x0 && p.x <= r.x1 && p.y >= r.y0 && p.y <= r.y1)
        .map(|(t, _)| *t)
}

pub fn over_bar(viewport: Vec2, p: Vec2) -> bool {
    let (bar, _) = layout(viewport);
    p.x >= bar.x0 && p.x <= bar.x1 && p.y >= bar.y0 && p.y <= bar.y1
}

pub fn draw(scene: &mut Scene, root: Affine, viewport: Vec2, active: Tool) {
    let (bar, btns) = layout(viewport);
    scene.fill(
        Fill::NonZero,
        root,
        &Brush::Solid(BAR_BG),
        None,
        &RoundedRect::from_rect(bar, 10.0),
    );
    let stroke = Stroke::new(1.5);
    for (tool, r) in btns {
        let is_active = tool == active;
        if is_active {
            scene.fill(
                Fill::NonZero,
                root,
                &Brush::Solid(ACCENT),
                None,
                &RoundedRect::from_rect(r, 6.0),
            );
        }
        let (cx, cy) = ((r.x0 + r.x1) * 0.5, (r.y0 + r.y1) * 0.5);
        let white = Brush::Solid(WHITE);
        match tool {
            Tool::Select => {
                let mut p = BezPath::new();
                let pts = [
                    (-5.0, -8.0),
                    (-5.0, 6.0),
                    (-1.5, 2.5),
                    (2.0, 9.0),
                    (4.5, 8.0),
                    (1.0, 1.5),
                    (6.0, 1.5),
                ];
                p.move_to((cx + pts[0].0, cy + pts[0].1));
                for (dx, dy) in &pts[1..] {
                    p.line_to((cx + dx, cy + dy));
                }
                p.close_path();
                scene.fill(Fill::NonZero, root, &white, None, &p);
            }
            Tool::Frame => {
                // '#' glyph
                let mut p = BezPath::new();
                for dx in [-3.0, 3.0] {
                    p.move_to((cx + dx, cy - 7.0));
                    p.line_to((cx + dx, cy + 7.0));
                }
                for dy in [-3.0, 3.0] {
                    p.move_to((cx - 7.0, cy + dy));
                    p.line_to((cx + 7.0, cy + dy));
                }
                scene.stroke(&stroke, root, &white, None, &p);
            }
            Tool::Rect => {
                let shape = Rect::new(cx - 7.0, cy - 6.0, cx + 7.0, cy + 6.0);
                scene.stroke(&stroke, root, &white, None, &shape);
            }
            Tool::Ellipse => {
                let shape = Ellipse::new((cx, cy), (8.0, 6.5), 0.0);
                scene.stroke(&stroke, root, &white, None, &shape);
            }
        }
    }
}
