use crate::doc::{Document, Node, NodeId, NodeKind};
use crate::geom::{Rect, Vec2};

/// Screen-space radius (logical px) within which a resize handle is grabbed.
pub const HANDLE_HIT_RADIUS: f64 = 7.0;
/// Size a click-without-drag shape gets (Figma does the same: 100x100).
pub const DEFAULT_SHAPE_SIZE: f64 = 100.0;
pub const DEFAULT_FRAME_SIZE: (f64, f64) = (300.0, 200.0);
/// Top-level frame title hit area (screen px): height and max width.
pub const TITLE_H: f64 = 22.0;
pub const TITLE_MAX_W: f64 = 160.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Screen position of world origin (logical px).
    pub pan: Vec2,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        Self { pan: Vec2::ZERO, zoom: 1.0 }
    }
}

impl Camera {
    pub fn to_screen(&self, w: Vec2) -> Vec2 {
        w * self.zoom + self.pan
    }
    pub fn to_world(&self, s: Vec2) -> Vec2 {
        (s - self.pan) * (1.0 / self.zoom)
    }
    /// Zoom keeping the world point under `anchor` (screen) fixed.
    pub fn zoom_at(&mut self, anchor: Vec2, factor: f64) {
        let before = self.to_world(anchor);
        self.zoom = (self.zoom * factor).clamp(0.02, 256.0);
        let after = self.to_screen(before);
        self.pan = self.pan + (anchor - after);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Frame,
    Rect,
    Ellipse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Mods {
    pub shift: bool,
    /// Ctrl on Win/Linux, Cmd on macOS.
    pub ctrl: bool,
    /// Select through groups (Ctrl/Cmd-click or a double-click).
    pub deep: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    NW,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
}

impl Handle {
    pub const ALL: [Handle; 8] = [
        Handle::NW,
        Handle::N,
        Handle::NE,
        Handle::E,
        Handle::SE,
        Handle::S,
        Handle::SW,
        Handle::W,
    ];

    /// (dx, dy): which edges this handle moves. -1 = left/top edge, +1 = right/bottom edge.
    fn dir(self) -> (i8, i8) {
        match self {
            Handle::NW => (-1, -1),
            Handle::N => (0, -1),
            Handle::NE => (1, -1),
            Handle::E => (1, 0),
            Handle::SE => (1, 1),
            Handle::S => (0, 1),
            Handle::SW => (-1, 1),
            Handle::W => (-1, 0),
        }
    }

    /// Position of this handle on `r`.
    pub fn point(self, r: Rect) -> Vec2 {
        let (dx, dy) = self.dir();
        let x = match dx {
            -1 => r.x,
            1 => r.right(),
            _ => r.x + r.w * 0.5,
        };
        let y = match dy {
            -1 => r.y,
            1 => r.bottom(),
            _ => r.y + r.h * 0.5,
        };
        Vec2::new(x, y)
    }
}

/// Resize `orig` by dragging `handle` by `delta`. Dragging past the opposite edge
/// flips the rect (same as Figma) rather than going negative.
pub fn resize_rect(orig: Rect, handle: Handle, delta: Vec2) -> Rect {
    let (dx, dy) = handle.dir();
    let (mut l, mut r, mut t, mut b) = (orig.x, orig.right(), orig.y, orig.bottom());
    match dx {
        -1 => l += delta.x,
        1 => r += delta.x,
        _ => {}
    }
    match dy {
        -1 => t += delta.y,
        1 => b += delta.y,
        _ => {}
    }
    Rect::from_points(Vec2::new(l, t), Vec2::new(r, b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorHint {
    Default,
    Grab,
    Grabbing,
    Crosshair,
    Move,
    ResizeNS,
    ResizeEW,
    ResizeNWSE,
    ResizeNESW,
}

enum Drag {
    None,
    Pan { last: Vec2 },
    /// `origins` are in each node's parent space.
    Move { start: Vec2, origins: Vec<(NodeId, Vec2)>, moved: bool },
    /// `orig` is in the node's parent space.
    Resize { id: NodeId, handle: Handle, orig: Rect, start: Vec2 },
    Create { id: NodeId, start: Vec2 },
    Marquee { start: Vec2, cur: Vec2, base: Vec<NodeId> },
}

pub struct Editor {
    pub doc: Document,
    pub camera: Camera,
    pub tool: Tool,
    pub selection: Vec<NodeId>,
    pub hover: Option<NodeId>,
    drag: Drag,
    space_down: bool,
    pointer: Vec2,
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            camera: Camera::default(),
            tool: Tool::Select,
            selection: vec![],
            hover: None,
            drag: Drag::None,
            space_down: false,
            pointer: Vec2::ZERO,
        }
    }

    // ---------- queries used by the renderer ----------

    /// Union of the selection's absolute rects.
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.selection
            .iter()
            .filter_map(|id| self.doc.abs_rect(*id))
            .reduce(|a, b| a.union(&b))
    }

    /// Marquee rect in world space while a marquee drag is active.
    pub fn marquee_rect(&self) -> Option<Rect> {
        match &self.drag {
            Drag::Marquee { start, cur, .. } => Some(Rect::from_points(*start, *cur)),
            _ => None,
        }
    }

    /// Resize handles only show for a single selected node.
    pub fn handles_visible(&self) -> bool {
        self.selection.len() == 1 && !matches!(self.drag, Drag::Move { .. } | Drag::Marquee { .. })
    }

    pub fn handle_at(&self, screen: Vec2) -> Option<Handle> {
        if self.selection.len() != 1 {
            return None;
        }
        let r = self.doc.abs_rect(self.selection[0])?;
        Handle::ALL.into_iter().find(|h| {
            (self.camera.to_screen(h.point(r)) - screen).len() <= HANDLE_HIT_RADIUS
        })
    }

    /// Screen-space rect of a top-level frame's title label hit area.
    pub fn title_rect(&self, id: NodeId) -> Option<Rect> {
        let n = self.doc.get(id)?;
        if n.parent.is_some() || !matches!(n.kind, NodeKind::Frame { .. }) {
            return None;
        }
        let s = self.camera.to_screen(Vec2::new(n.x, n.y));
        let w = (n.w * self.camera.zoom).min(TITLE_MAX_W);
        Some(Rect::new(s.x, s.y - TITLE_H, w, TITLE_H))
    }

    /// What's under a screen point: canvas shapes first, then top-level frame titles.
    pub fn hit(&self, screen: Vec2, deep: bool) -> Option<NodeId> {
        let w = self.camera.to_world(screen);
        if let Some(id) = self.doc.hit_test(w, deep) {
            return Some(id);
        }
        self.doc
            .roots()
            .iter()
            .rev()
            .copied()
            .find(|&id| self.title_rect(id).map_or(false, |r| r.contains(screen)))
    }

    pub fn cursor_hint(&self) -> CursorHint {
        match &self.drag {
            Drag::Pan { .. } => return CursorHint::Grabbing,
            Drag::Resize { handle, .. } => return handle_cursor(*handle),
            Drag::Move { .. } => return CursorHint::Move,
            Drag::Create { .. } => return CursorHint::Crosshair,
            _ => {}
        }
        if self.space_down {
            return CursorHint::Grab;
        }
        match self.tool {
            Tool::Frame | Tool::Rect | Tool::Ellipse => CursorHint::Crosshair,
            Tool::Select => match self.handle_at(self.pointer) {
                Some(h) => handle_cursor(h),
                None => CursorHint::Default,
            },
        }
    }

    // ---------- selection helpers ----------

    /// Drop missing nodes and nodes whose ancestor is also selected.
    pub fn normalize_selection(&mut self) {
        let sel = self.selection.clone();
        self.selection.retain(|&id| {
            self.doc.get(id).is_some() && !sel.iter().any(|&o| o != id && self.doc.is_ancestor(o, id))
        });
    }

    pub fn select_only(&mut self, id: NodeId) {
        self.selection = vec![id];
    }

    pub fn toggle_select(&mut self, id: NodeId) {
        if let Some(i) = self.selection.iter().position(|&s| s == id) {
            self.selection.remove(i);
        } else {
            self.selection.push(id);
            self.normalize_selection();
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
        self.tool = Tool::Select;
    }

    /// Nearest enclosing frame (skipping groups) or `None` for the page.
    fn frame_of(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.doc.get(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            let n = self.doc.get(p)?;
            if matches!(n.kind, NodeKind::Frame { .. }) {
                return Some(p);
            }
            cur = n.parent;
        }
        None
    }

    // ---------- input ----------

    pub fn pointer_down(&mut self, p: Vec2, button: Button, mods: Mods) {
        self.pointer = p;
        if button == Button::Middle || (button == Button::Left && self.space_down) {
            self.drag = Drag::Pan { last: p };
            return;
        }
        if button != Button::Left {
            return;
        }
        let w = self.camera.to_world(p);
        match self.tool {
            Tool::Select => {
                if let Some(handle) = self.handle_at(p) {
                    let id = self.selection[0];
                    if let Some(n) = self.doc.get(id) {
                        self.drag = Drag::Resize { id, handle, orig: n.rect(), start: w };
                        return;
                    }
                }
                match self.hit(p, mods.deep) {
                    Some(id) => {
                        if mods.shift {
                            if self.selection.contains(&id) {
                                self.toggle_select(id); // shift-click toggles off
                                return;
                            }
                            self.toggle_select(id);
                        } else if !self.selection.contains(&id) {
                            self.selection = vec![id];
                        }
                        let origins = self
                            .selection
                            .iter()
                            .filter_map(|&s| self.doc.get(s).map(|n| (s, Vec2::new(n.x, n.y))))
                            .collect();
                        self.drag = Drag::Move { start: w, origins, moved: false };
                    }
                    None => {
                        let base = if mods.shift {
                            self.selection.clone()
                        } else {
                            self.selection.clear();
                            vec![]
                        };
                        self.drag = Drag::Marquee { start: w, cur: w, base };
                    }
                }
            }
            Tool::Frame | Tool::Rect | Tool::Ellipse => {
                let kind = match self.tool {
                    Tool::Frame => NodeKind::Frame { radius: 0.0, clip: true },
                    Tool::Rect => NodeKind::Rect { radius: 0.0 },
                    _ => NodeKind::Ellipse,
                };
                // New shapes land in the deepest frame under the cursor.
                let parent = self.doc.container_at(w, &[]);
                let o = parent
                    .and_then(|pid| self.doc.abs_rect(pid))
                    .map(|r| Vec2::new(r.x, r.y))
                    .unwrap_or(Vec2::ZERO);
                let id = self.doc.add(Node::new(kind, w.x - o.x, w.y - o.y, 0.0, 0.0), parent);
                self.selection = vec![id];
                self.hover = None;
                self.drag = Drag::Create { id, start: w };
            }
        }
    }

    pub fn pointer_move(&mut self, p: Vec2) {
        self.pointer = p;
        let w = self.camera.to_world(p);
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        self.drag = match drag {
            Drag::None => {
                self.hover = if self.tool == Tool::Select && self.handle_at(p).is_none() {
                    self.hit(p, false)
                } else {
                    None
                };
                Drag::None
            }
            Drag::Pan { last } => {
                self.camera.pan = self.camera.pan + (p - last);
                Drag::Pan { last: p }
            }
            Drag::Move { start, origins, moved } => {
                let d = w - start;
                let moved = moved || d.len() > 0.0;
                for (id, o) in &origins {
                    // Skip nodes that travel with a selected ancestor.
                    if origins.iter().any(|(a, _)| a != id && self.doc.is_ancestor(*a, *id)) {
                        continue;
                    }
                    self.doc.set(*id, crate::doc::Attr::X(o.x + d.x));
                    self.doc.set(*id, crate::doc::Attr::Y(o.y + d.y));
                }
                Drag::Move { start, origins, moved }
            }
            Drag::Resize { id, handle, orig, start } => {
                let r = resize_rect(orig, handle, w - start);
                self.doc.set_rect(id, r);
                Drag::Resize { id, handle, orig, start }
            }
            Drag::Create { id, start } => {
                let o = self.doc.parent_origin(id);
                self.doc.set_rect(id, Rect::from_points(start - o, w - o));
                Drag::Create { id, start }
            }
            Drag::Marquee { start, base, .. } => {
                let m = Rect::from_points(start, w);
                let mut sel = base.clone();
                for id in self.doc.marquee_hits(m) {
                    if !sel.contains(&id) {
                        sel.push(id);
                    }
                }
                self.selection = sel;
                self.normalize_selection();
                Drag::Marquee { start, cur: w, base }
            }
        };
    }

    pub fn pointer_up(&mut self, p: Vec2) {
        self.pointer = p;
        let drag = std::mem::replace(&mut self.drag, Drag::None);
        match drag {
            Drag::Create { id, start } => {
                let o = self.doc.parent_origin(id);
                let is_frame = matches!(self.doc.get(id).map(|n| n.kind), Some(NodeKind::Frame { .. }));
                if let Some(n) = self.doc.get(id) {
                    // Click without drag => default-sized shape centered on the cursor.
                    if n.w < 2.0 && n.h < 2.0 {
                        let (w, h) = if is_frame {
                            DEFAULT_FRAME_SIZE
                        } else {
                            (DEFAULT_SHAPE_SIZE, DEFAULT_SHAPE_SIZE)
                        };
                        self.doc
                            .set_rect(id, Rect::new(start.x - o.x - w * 0.5, start.y - o.y - h * 0.5, w, h));
                    }
                }
                self.tool = Tool::Select;
            }
            Drag::Move { origins, moved, .. } if moved => {
                let ids: Vec<NodeId> = origins.iter().map(|(i, _)| *i).collect();
                for &id in &ids {
                    if ids.iter().any(|&a| a != id && self.doc.is_ancestor(a, id)) {
                        continue;
                    }
                    let old_parent = self.doc.get(id).and_then(|n| n.parent);
                    // Drop target: the frame under the node's center (never inside the moved set).
                    if let Some(r) = self.doc.abs_rect(id) {
                        let target = self.doc.container_at(r.center(), &ids);
                        if target != self.frame_of(id) {
                            self.doc.reparent(id, target);
                        }
                    }
                    self.doc.refit_ancestors(id);
                    self.doc.refit_from(old_parent);
                }
                self.normalize_selection();
            }
            Drag::Resize { id, .. } => self.doc.refit_ancestors(id),
            _ => {}
        }
    }

    /// `delta` in logical px, winit convention (positive y = wheel forward/up).
    /// `zoom = true` for ctrl/cmd+wheel and browser pinch gestures.
    pub fn wheel(&mut self, p: Vec2, delta: Vec2, zoom: bool) {
        if zoom {
            self.camera.zoom_at(p, (delta.y * 0.01).exp());
        } else {
            self.camera.pan = self.camera.pan + delta;
        }
    }

    pub fn set_space(&mut self, down: bool) {
        self.space_down = down;
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.tool = tool;
    }

    // ---------- history ----------

    pub fn is_dragging(&self) -> bool {
        !matches!(self.drag, Drag::None)
    }

    /// Call after every input event: when no gesture is in progress, everything applied
    /// since the last call becomes one undo step.
    pub fn settle(&mut self) {
        if !self.is_dragging() {
            self.doc.commit_tx();
        }
    }

    pub fn undo(&mut self) {
        if self.is_dragging() {
            return;
        }
        if let Some(touched) = self.doc.undo() {
            self.select_touched(touched);
        }
    }

    pub fn redo(&mut self) {
        if self.is_dragging() {
            return;
        }
        if let Some(touched) = self.doc.redo() {
            self.select_touched(touched);
        }
    }

    fn select_touched(&mut self, touched: Vec<NodeId>) {
        let mut sel: Vec<NodeId> = vec![];
        for id in touched {
            if self.doc.get(id).is_some() && !sel.contains(&id) {
                sel.push(id);
            }
        }
        self.selection = sel;
        self.normalize_selection();
        self.hover = None;
    }

    // ---------- commands ----------

    pub fn delete_selection(&mut self) {
        let ids = std::mem::take(&mut self.selection);
        let parents: Vec<Option<NodeId>> = ids.iter().map(|&i| self.doc.get(i).and_then(|n| n.parent)).collect();
        for id in ids {
            self.doc.remove(id);
        }
        for p in parents {
            self.doc.refit_from(p);
        }
        self.hover = None;
    }

    pub fn group_selection(&mut self, as_frame: bool) {
        let ids = self.selection.clone();
        if let Some(g) = self.doc.group(&ids, as_frame) {
            self.selection = vec![g];
        }
    }

    pub fn ungroup_selection(&mut self) {
        let mut out = vec![];
        for id in std::mem::take(&mut self.selection) {
            let kids = self.doc.ungroup(id);
            if kids.is_empty() {
                out.push(id); // wasn't a container: keep it selected
            } else {
                out.extend(kids);
            }
        }
        self.selection = out;
    }

    /// Edit a numeric property of the single selected node, keeping group bounds correct.
    pub fn edit_prop(&mut self, id: NodeId, prop: crate::doc::Prop, v: f64) {
        self.doc.set_prop(id, prop, v);
        self.doc.refit_ancestors(id);
    }
}

fn handle_cursor(h: Handle) -> CursorHint {
    match h {
        Handle::N | Handle::S => CursorHint::ResizeNS,
        Handle::E | Handle::W => CursorHint::ResizeEW,
        Handle::NW | Handle::SE => CursorHint::ResizeNWSE,
        Handle::NE | Handle::SW => CursorHint::ResizeNESW,
    }
}
