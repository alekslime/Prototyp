//! Layers panel (left) and properties panel (right), drawn with Vello + Parley.
//! Hit-testing, field editing and drawing all share the same layout functions.
use std::collections::HashSet;

use frame_core::{Attr, Editor, Mods, Node, NodeId, NodeKind, Prop, Rgba, Vec2};
use vello::kurbo::{Affine, BezPath, Ellipse, Rect, RoundedRect, Shape, Stroke};
use vello::peniko::{Brush, Color, Fill};
use vello::Scene;
use winit::keyboard::{Key, NamedKey};

use crate::render::col;
use crate::text::TextCtx;
use crate::ui::ACCENT;

pub const LEFT_W: f64 = 240.0;
pub const RIGHT_W: f64 = 240.0;
const HEADER_H: f64 = 36.0;
const ROW_H: f64 = 28.0;
const FIELD_H: f64 = 24.0;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::new([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
}
const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::new([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a])
}
const PANEL_BG: Color = rgb(44, 44, 44);
const BORDER: Color = rgb(68, 68, 68);
const FIELD_BG: Color = rgb(56, 56, 56);
const TEXT: Color = rgba(255, 255, 255, 0.9);
const DIM: Color = rgba(255, 255, 255, 0.5);
const SEL_BG: Color = rgba(13, 153, 255, 0.35);
const HOVER_BG: Color = rgba(255, 255, 255, 0.06);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    X,
    Y,
    W,
    H,
    Radius,
    Clip,
    Fill,
    Stroke,
    StrokeW,
}

impl Field {
    fn prop(self) -> Option<Prop> {
        match self {
            Field::X => Some(Prop::X),
            Field::Y => Some(Prop::Y),
            Field::W => Some(Prop::W),
            Field::H => Some(Prop::H),
            Field::Radius => Some(Prop::Radius),
            Field::StrokeW => Some(Prop::StrokeWidth),
            Field::Fill | Field::Stroke | Field::Clip => None,
        }
    }
    fn is_color(self) -> bool {
        matches!(self, Field::Fill | Field::Stroke)
    }
    fn label(self) -> &'static str {
        match self {
            Field::X => "X",
            Field::Y => "Y",
            Field::W | Field::StrokeW => "W",
            Field::H => "H",
            Field::Radius => "R",
            Field::Clip => "Clip",
            Field::Fill | Field::Stroke => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelHit {
    None,
    Layer(NodeId),
    /// The expand/collapse triangle of a frame or group row.
    Arrow(NodeId),
    Field(Field),
}

struct Editing {
    field: Field,
    buf: String,
    /// Freshly opened: the whole value is "selected", so the next key replaces it.
    fresh: bool,
}

#[derive(Default)]
pub struct PanelState {
    pub layer_scroll: f64,
    collapsed: HashSet<NodeId>,
    editing: Option<Editing>,
}

/// Flattened, visible layer rows, topmost first: `(id, depth)`.
fn rows(ed: &Editor, st: &PanelState) -> Vec<(NodeId, usize)> {
    fn rec(ed: &Editor, st: &PanelState, id: NodeId, depth: usize, out: &mut Vec<(NodeId, usize)>) {
        let Some(n) = ed.doc.get(id) else { return };
        out.push((id, depth));
        if n.kind.is_container() && !st.collapsed.contains(&id) {
            for &c in n.children.iter().rev() {
                rec(ed, st, c, depth + 1, out);
            }
        }
    }
    let mut out = vec![];
    for &r in ed.doc.roots().iter().rev() {
        rec(ed, st, r, 0, &mut out);
    }
    out
}

const INDENT: f64 = 14.0;

// ---------------------------------------------------------------- layout

pub fn over_panel(vp: Vec2, p: Vec2) -> bool {
    p.x < LEFT_W || p.x >= vp.x - RIGHT_W
}

fn single(ed: &Editor) -> Option<&Node> {
    if ed.selection.len() == 1 {
        ed.doc.get(ed.selection[0])
    } else {
        None
    }
}

fn field_boxes(vp: Vec2, ed: &Editor) -> Vec<(Field, Rect)> {
    let Some(n) = single(ed) else { return vec![] };
    let ca = vp.x - RIGHT_W + 12.0;
    let cb = ca + 112.0;
    let (half, full) = (104.0, 216.0);
    let b = |x: f64, y: f64, w: f64| Rect::new(x, y, x + w, y + FIELD_H);
    let mut v = vec![
        (Field::X, b(ca, 44.0, half)),
        (Field::Y, b(cb, 44.0, half)),
        (Field::W, b(ca, 76.0, half)),
        (Field::H, b(cb, 76.0, half)),
    ];
    match n.kind {
        NodeKind::Frame { .. } => {
            v.push((Field::Radius, b(ca, 108.0, half)));
            v.push((Field::Clip, b(cb, 108.0, half)));
        }
        NodeKind::Rect { .. } => v.push((Field::Radius, b(ca, 108.0, half))),
        NodeKind::Ellipse | NodeKind::Group => {}
    }
    if n.kind.has_paint() {
        v.push((Field::Fill, b(ca, 168.0, full)));
        v.push((Field::Stroke, b(ca, 228.0, half)));
        v.push((Field::StrokeW, b(cb, 228.0, half)));
    }
    v
}

pub fn hit(vp: Vec2, p: Vec2, ed: &Editor, st: &PanelState) -> PanelHit {
    if p.x < LEFT_W {
        if p.y >= HEADER_H {
            let idx = ((p.y - HEADER_H + st.layer_scroll) / ROW_H).floor();
            let rows = rows(ed, st);
            if idx >= 0.0 && (idx as usize) < rows.len() {
                let (id, depth) = rows[idx as usize];
                let is_container = ed.doc.get(id).map_or(false, |n| n.kind.is_container());
                let ax = 6.0 + depth as f64 * INDENT;
                if is_container && p.x >= ax && p.x <= ax + 14.0 {
                    return PanelHit::Arrow(id);
                }
                return PanelHit::Layer(id);
            }
        }
        return PanelHit::None;
    }
    if p.x >= vp.x - RIGHT_W {
        for (f, r) in field_boxes(vp, ed) {
            if p.x >= r.x0 && p.x <= r.x1 && p.y >= r.y0 && p.y <= r.y1 {
                return PanelHit::Field(f);
            }
        }
    }
    PanelHit::None
}

// ---------------------------------------------------------------- editing

fn fmt_num(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{}", r)
    }
}

fn value_string(n: &Node, f: Field) -> String {
    match f {
        Field::X => fmt_num(n.x),
        Field::Y => fmt_num(n.y),
        Field::W => fmt_num(n.w),
        Field::H => fmt_num(n.h),
        Field::Radius => match n.kind {
            NodeKind::Rect { radius } | NodeKind::Frame { radius, .. } => fmt_num(radius),
            _ => "0".into(),
        },
        Field::Clip => match n.kind {
            NodeKind::Frame { clip, .. } => clip.to_string(),
            _ => "false".into(),
        },
        Field::Fill => n.fill.to_hex(),
        Field::Stroke => n.stroke.map(|(c, _)| c.to_hex()).unwrap_or_else(|| "none".into()),
        Field::StrokeW => fmt_num(n.stroke.map(|(_, w)| w).unwrap_or(0.0)),
    }
}

fn apply(ed: &mut Editor, f: Field, buf: &str) {
    if ed.selection.len() != 1 {
        return;
    }
    let id = ed.selection[0];
    match f {
        Field::Fill => {
            if let Some(c) = Rgba::from_hex(buf) {
                ed.doc.set_fill(id, c);
            }
        }
        Field::Stroke => {
            if let Some(c) = Rgba::from_hex(buf) {
                ed.doc.set_stroke_color(id, c);
            }
        }
        _ => {
            if let (Some(p), Ok(v)) = (f.prop(), buf.trim().parse::<f64>()) {
                ed.edit_prop(id, p, v);
            }
        }
    }
}

impl PanelState {
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn scroll_layers(&mut self, dy: f64, vp: Vec2, ed: &Editor) {
        let count = rows(ed, self).len();
        let max = (count as f64 * ROW_H - (vp.y - HEADER_H)).max(0.0);
        self.layer_scroll = (self.layer_scroll - dy).clamp(0.0, max);
    }

    pub fn toggle_collapsed(&mut self, id: NodeId) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
    }

    /// Click on a field: checkboxes toggle immediately, everything else starts editing.
    pub fn activate(&mut self, f: Field, ed: &mut Editor) {
        if f == Field::Clip {
            if let Some(n) = single(ed) {
                if let NodeKind::Frame { clip, .. } = n.kind {
                    let id = n.id;
                    ed.doc.set(id, Attr::Clip(!clip));
                }
            }
        } else {
            self.begin_edit(f, ed);
        }
    }

    fn begin_edit(&mut self, f: Field, ed: &Editor) {
        let Some(n) = single(ed) else { return };
        let mut buf = value_string(n, f);
        if buf == "none" {
            buf = "000000".into();
        }
        self.editing = Some(Editing { field: f, buf, fresh: true });
    }

    pub fn commit(&mut self, ed: &mut Editor) {
        if let Some(e) = self.editing.take() {
            apply(ed, e.field, &e.buf);
        }
    }

    pub fn key(&mut self, key: &Key, mods: Mods, ed: &mut Editor) {
        match key {
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Tab) => self.commit(ed),
            Key::Named(NamedKey::Escape) => self.editing = None,
            Key::Named(NamedKey::Backspace) => {
                if let Some(e) = &mut self.editing {
                    if e.fresh {
                        e.buf.clear();
                        e.fresh = false;
                    } else {
                        e.buf.pop();
                    }
                }
            }
            Key::Named(NamedKey::ArrowUp) | Key::Named(NamedKey::ArrowDown) => {
                let Some(e) = &mut self.editing else { return };
                if e.field.prop().is_none() {
                    return;
                }
                let mag = if mods.shift { 10.0 } else { 1.0 };
                let dir = if matches!(key, Key::Named(NamedKey::ArrowUp)) { 1.0 } else { -1.0 };
                if let Ok(v) = e.buf.trim().parse::<f64>() {
                    e.buf = fmt_num(v + mag * dir);
                    e.fresh = true;
                    apply(ed, e.field, &e.buf);
                }
            }
            Key::Character(c) if !mods.ctrl => {
                let Some(e) = &mut self.editing else { return };
                for ch in c.chars() {
                    let ok = if e.field.is_color() {
                        ch.is_ascii_hexdigit() || ch == '#'
                    } else {
                        ch.is_ascii_digit() || ch == '.' || ch == '-'
                    };
                    if !ok {
                        continue;
                    }
                    if e.fresh {
                        e.buf.clear();
                        e.fresh = false;
                    }
                    if e.field.is_color() && ch != '#' && e.buf.trim_start_matches('#').len() >= 6 {
                        continue;
                    }
                    e.buf.push(ch);
                }
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- drawing

fn fill(scene: &mut Scene, root: Affine, c: Color, shape: &impl Shape) {
    scene.fill(Fill::NonZero, root, &Brush::Solid(c), None, shape);
}

fn layer_icon(scene: &mut Scene, root: Affine, kind: NodeKind, cx: f64, cy: f64, c: Color) {
    let b = Brush::Solid(c);
    let s = Stroke::new(1.2);
    match kind {
        NodeKind::Rect { .. } => {
            scene.stroke(&s, root, &b, None, &RoundedRect::new(cx - 6.0, cy - 5.0, cx + 6.0, cy + 5.0, 1.5))
        }
        NodeKind::Ellipse => scene.stroke(&s, root, &b, None, &Ellipse::new((cx, cy), (6.0, 5.0), 0.0)),
        NodeKind::Frame { .. } => {
            let mut p = BezPath::new();
            for dx in [-2.5, 2.5] {
                p.move_to((cx + dx, cy - 6.0));
                p.line_to((cx + dx, cy + 6.0));
            }
            for dy in [-2.5, 2.5] {
                p.move_to((cx - 6.0, cy + dy));
                p.line_to((cx + 6.0, cy + dy));
            }
            scene.stroke(&s, root, &b, None, &p);
        }
        NodeKind::Group => {
            scene.stroke(&s, root, &b, None, &Rect::new(cx - 6.0, cy - 5.0, cx + 2.0, cy + 2.0));
            scene.stroke(&s, root, &b, None, &Rect::new(cx - 2.0, cy - 2.0, cx + 6.0, cy + 5.0));
        }
    }
}

fn arrow(scene: &mut Scene, root: Affine, x: f64, cy: f64, open: bool, c: Color) {
    let mut p = BezPath::new();
    if open {
        p.move_to((x + 3.0, cy - 2.0));
        p.line_to((x + 11.0, cy - 2.0));
        p.line_to((x + 7.0, cy + 3.0));
    } else {
        p.move_to((x + 5.0, cy - 4.0));
        p.line_to((x + 5.0, cy + 4.0));
        p.line_to((x + 10.0, cy));
    }
    p.close_path();
    scene.fill(Fill::NonZero, root, &Brush::Solid(c), None, &p);
}

pub fn draw(scene: &mut Scene, root: Affine, vp: Vec2, ed: &Editor, st: &PanelState, text: &mut TextCtx) {
    draw_left(scene, root, vp, ed, st, text);
    draw_right(scene, root, vp, ed, st, text);
}

fn draw_left(scene: &mut Scene, root: Affine, vp: Vec2, ed: &Editor, st: &PanelState, text: &mut TextCtx) {
    fill(scene, root, PANEL_BG, &Rect::new(0.0, 0.0, LEFT_W, vp.y));

    for (i, (id, depth)) in rows(ed, st).into_iter().enumerate() {
        let Some(node) = ed.doc.get(id) else { continue };
        let y = HEADER_H + i as f64 * ROW_H - st.layer_scroll;
        if y + ROW_H < HEADER_H || y > vp.y {
            continue;
        }
        let selected = ed.selection.contains(&node.id);
        let row = Rect::new(0.0, y, LEFT_W - 1.0, y + ROW_H);
        if selected {
            fill(scene, root, SEL_BG, &row);
        } else if ed.hover == Some(node.id) {
            fill(scene, root, HOVER_BG, &row);
        }
        let ind = depth as f64 * INDENT;
        if node.kind.is_container() {
            arrow(scene, root, 6.0 + ind, y + ROW_H * 0.5, !st.collapsed.contains(&id), DIM);
        }
        layer_icon(scene, root, node.kind, 28.0 + ind, y + ROW_H * 0.5, if selected { TEXT } else { DIM });
        text.draw(scene, root, &node.name, 11.0, TEXT, 44.0 + ind, y, Some(ROW_H));
    }

    // Header drawn after rows so scrolled rows slide under it.
    fill(scene, root, PANEL_BG, &Rect::new(0.0, 0.0, LEFT_W, HEADER_H));
    fill(scene, root, BORDER, &Rect::new(0.0, HEADER_H - 1.0, LEFT_W, HEADER_H));
    text.draw(scene, root, "Layers", 11.0, TEXT, 12.0, 0.0, Some(HEADER_H));
    fill(scene, root, BORDER, &Rect::new(LEFT_W - 1.0, 0.0, LEFT_W, vp.y));
}

fn draw_right(scene: &mut Scene, root: Affine, vp: Vec2, ed: &Editor, st: &PanelState, text: &mut TextCtx) {
    let x0 = vp.x - RIGHT_W;
    fill(scene, root, PANEL_BG, &Rect::new(x0, 0.0, vp.x, vp.y));
    fill(scene, root, BORDER, &Rect::new(x0, 0.0, x0 + 1.0, vp.y));
    fill(scene, root, BORDER, &Rect::new(x0, HEADER_H - 1.0, vp.x, HEADER_H));
    text.draw(scene, root, "Design", 11.0, TEXT, x0 + 12.0, 0.0, Some(HEADER_H));

    match ed.selection.len() {
        0 => {
            text.draw(scene, root, "Nothing selected", 11.0, DIM, x0 + 12.0, 44.0, Some(FIELD_H));
        }
        1 => {
            if let Some(node) = single(ed) {
                if node.kind.has_paint() {
                    text.draw(scene, root, "Fill", 11.0, DIM, x0 + 12.0, 148.0, Some(16.0));
                    text.draw(scene, root, "Stroke", 11.0, DIM, x0 + 12.0, 208.0, Some(16.0));
                }
                for (f, r) in field_boxes(vp, ed) {
                    draw_field(scene, root, text, node, f, r, st);
                }
            }
        }
        n => {
            let msg = format!("{n} layers selected");
            text.draw(scene, root, &msg, 11.0, DIM, x0 + 12.0, 44.0, Some(FIELD_H));
        }
    }

    let zoom = format!("{}%", (ed.camera.zoom * 100.0).round() as i64);
    text.draw(scene, root, &zoom, 11.0, DIM, x0 + 12.0, vp.y - 32.0, Some(20.0));
}

fn draw_field(scene: &mut Scene, root: Affine, text: &mut TextCtx, node: &Node, f: Field, r: Rect, st: &PanelState) {
    let editing = st.editing.as_ref().filter(|e| e.field == f);
    let rr = RoundedRect::from_rect(r, 4.0);
    fill(scene, root, FIELD_BG, &rr);
    if editing.is_some() {
        scene.stroke(&Stroke::new(1.0), root, &Brush::Solid(ACCENT), None, &rr);
    }

    if f == Field::Clip {
        let on = matches!(node.kind, NodeKind::Frame { clip: true, .. });
        let bx = RoundedRect::new(r.x0 + 7.0, r.y0 + 5.0, r.x0 + 21.0, r.y0 + 19.0, 3.0);
        if on {
            fill(scene, root, ACCENT, &bx);
            let mut tick = BezPath::new();
            tick.move_to((r.x0 + 10.0, r.y0 + 12.5));
            tick.line_to((r.x0 + 13.5, r.y0 + 15.5));
            tick.line_to((r.x0 + 18.5, r.y0 + 9.0));
            scene.stroke(&Stroke::new(1.5), root, &Brush::Solid(Color::new([1.0, 1.0, 1.0, 1.0])), None, &tick);
        } else {
            scene.stroke(&Stroke::new(1.0), root, &Brush::Solid(DIM), None, &bx);
        }
        text.draw(scene, root, "Clip", 11.0, TEXT, r.x0 + 28.0, r.y0, Some(FIELD_H));
        return;
    }

    let swatch = match f {
        Field::Fill => Some(node.fill),
        Field::Stroke => node.stroke.map(|(c, _)| c),
        _ => None,
    };
    let tx = if f.is_color() {
        let sw = RoundedRect::new(r.x0 + 6.0, r.y0 + 5.0, r.x0 + 20.0, r.y0 + 19.0, 3.0);
        match swatch {
            Some(c) => fill(scene, root, col(c), &sw),
            None => scene.stroke(&Stroke::new(1.0), root, &Brush::Solid(DIM), None, &sw),
        }
        r.x0 + 28.0
    } else {
        text.draw(scene, root, f.label(), 11.0, DIM, r.x0 + 8.0, r.y0, Some(FIELD_H));
        r.x0 + 26.0
    };

    let value = match editing {
        Some(e) => e.buf.clone(),
        None => value_string(node, f),
    };
    let color = if editing.is_none() && value == "none" { DIM } else { TEXT };

    if let Some(e) = editing {
        let w = text.measure(&value, 11.0) as f64;
        if e.fresh {
            fill(scene, root, SEL_BG, &Rect::new(tx - 1.0, r.y0 + 4.0, tx + w + 1.0, r.y1 - 4.0));
        } else {
            fill(scene, root, ACCENT, &Rect::new(tx + w + 1.0, r.y0 + 5.0, tx + w + 2.0, r.y1 - 5.0));
        }
    }
    text.draw(scene, root, &value, 11.0, color, tx, r.y0, Some(FIELD_H));
}
