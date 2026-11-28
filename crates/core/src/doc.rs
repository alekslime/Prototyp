//! Scene graph + operation log.
//!
//! The document is a tree: `roots` (the page) hold top-level nodes in paint order
//! (last = topmost). Every node's `x, y` are relative to its parent's top-left, so
//! moving a frame/group moves its subtree for free. Frames can clip their children;
//! groups are transparent containers whose bounds are derived from their children.
//!
//! All mutations go through [`Op`]s. Local ops are queued in `outbox` so a sync layer
//! (see the `frame-sync` crate, backed by Loro) can replicate them; remote ops are
//! applied with [`Document::apply_remote`], which doesn't re-queue.
use std::collections::HashMap;

use crate::geom::{Rect, Vec2};

pub type NodeId = u64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parses `RGB` or `RRGGBB`, with or without a leading `#`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches('#');
        if !s.is_ascii() {
            return None;
        }
        let p = |h: &str| u8::from_str_radix(h, 16).ok();
        match s.len() {
            6 => Some(Rgba::rgb(p(&s[0..2])?, p(&s[2..4])?, p(&s[4..6])?)),
            3 => {
                let d = |i: usize| p(&s[i..i + 1]).map(|v| v * 17);
                Some(Rgba::rgb(d(0)?, d(1)?, d(2)?))
            }
            _ => None,
        }
    }

    /// Uppercase `RRGGBB` (alpha is not part of the hex field yet).
    pub fn to_hex(&self) -> String {
        format!("{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Numeric properties editable from the properties panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    X,
    Y,
    W,
    H,
    Radius,
    StrokeWidth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeKind {
    /// Container with its own coordinate space; optionally clips children.
    Frame { radius: f64, clip: bool },
    /// Transparent container; bounds follow its children.
    Group,
    Rect { radius: f64 },
    Ellipse,
}

impl NodeKind {
    pub fn is_container(&self) -> bool {
        matches!(self, NodeKind::Frame { .. } | NodeKind::Group)
    }
    pub fn has_paint(&self) -> bool {
        !matches!(self, NodeKind::Group)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub name: String,
    pub kind: NodeKind,
    /// Relative to the parent's top-left.
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub fill: Rgba,
    pub stroke: Option<(Rgba, f64)>,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
}

impl Node {
    pub fn new(kind: NodeKind, x: f64, y: f64, w: f64, h: f64) -> Self {
        let (name, fill) = match kind {
            NodeKind::Frame { .. } => ("Frame", Rgba::rgb(255, 255, 255)),
            NodeKind::Group => ("Group", Rgba::rgb(217, 217, 217)),
            NodeKind::Rect { .. } => ("Rectangle", Rgba::rgb(217, 217, 217)),
            NodeKind::Ellipse => ("Ellipse", Rgba::rgb(217, 217, 217)),
        };
        Self {
            id: 0, // assigned by Document::add
            name: name.to_string(),
            kind,
            x,
            y,
            w,
            h,
            fill,
            stroke: None,
            parent: None,
            children: vec![],
        }
    }

    /// Rect in the parent's coordinate space.
    pub fn rect(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
}

/// Hit-test `p` against `n`'s own shape given its absolute rect.
fn shape_contains(kind: NodeKind, r: Rect, p: Vec2) -> bool {
    if !r.contains(p) {
        return false;
    }
    match kind {
        NodeKind::Ellipse => {
            let c = r.center();
            let (rx, ry) = (r.w * 0.5, r.h * 0.5);
            if rx == 0.0 || ry == 0.0 {
                return false;
            }
            let (dx, dy) = ((p.x - c.x) / rx, (p.y - c.y) / ry);
            dx * dx + dy * dy <= 1.0
        }
        _ => true,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Attr {
    X(f64),
    Y(f64),
    W(f64),
    H(f64),
    Radius(f64),
    Fill(Rgba),
    Stroke(Option<(Rgba, f64)>),
    Name(String),
    Clip(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// `node.parent`/`node.children` are ignored; `parent`/`index` decide placement.
    Insert { node: Node, parent: Option<NodeId>, index: usize },
    /// Removes the node and its whole subtree.
    Remove { id: NodeId },
    Move { id: NodeId, parent: Option<NodeId>, index: usize },
    Set { id: NodeId, attr: Attr },
}

/// One undo step: groups of inverse ops in the order they were recorded. Undoing replays
/// the groups in reverse; each group is applied in order (a removed subtree is restored
/// parent-first).
type Entry = Vec<Vec<Op>>;

const HISTORY_LIMIT: usize = 200;

#[derive(Clone, Debug, Default)]
struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
    /// Inverses of the gesture currently in progress.
    pending: Entry,
}

#[derive(Clone, Debug)]
pub struct Document {
    nodes: HashMap<NodeId, Node>,
    roots: Vec<NodeId>,
    next_counter: u64,
    client: u32,
    /// Local ops not yet handed to the sync layer.
    pub outbox: Vec<Op>,
    history: History,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            nodes: HashMap::new(),
            roots: vec![],
            next_counter: 1,
            client: 0,
            outbox: vec![],
            history: History::default(),
        }
    }

    /// Ids minted locally are `(client << 32) | counter`, so peers never collide.
    /// Use a 31-bit value (it is stored as a hex string in the CRDT).
    pub fn set_client(&mut self, client: u32) {
        self.client = client & 0x7FFF_FFFF;
    }

    pub fn fresh_id(&mut self) -> NodeId {
        let id = ((self.client as u64) << 32) | self.next_counter;
        self.next_counter += 1;
        id
    }

    // ------------------------------------------------------------ queries

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    /// Children in paint order (last = topmost). `None` = page roots.
    pub fn children_of(&self, parent: Option<NodeId>) -> &[NodeId] {
        match parent {
            None => &self.roots,
            Some(p) => self.get(p).map(|n| n.children.as_slice()).unwrap_or(&[]),
        }
    }

    pub fn index_in_parent(&self, id: NodeId) -> Option<usize> {
        let n = self.get(id)?;
        self.children_of(n.parent).iter().position(|&c| c == id)
    }

    /// Absolute top-left of the parent's coordinate space.
    pub fn parent_origin(&self, id: NodeId) -> Vec2 {
        let mut o = Vec2::ZERO;
        let mut cur = self.get(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            let Some(pn) = self.get(p) else { break };
            o = o + Vec2::new(pn.x, pn.y);
            cur = pn.parent;
        }
        o
    }

    pub fn abs_rect(&self, id: NodeId) -> Option<Rect> {
        let n = self.get(id)?;
        let o = self.parent_origin(id);
        Some(Rect::new(o.x + n.x, o.y + n.y, n.w, n.h))
    }

    pub fn is_ancestor(&self, anc: NodeId, of: NodeId) -> bool {
        let mut cur = self.get(of).and_then(|n| n.parent);
        while let Some(p) = cur {
            if p == anc {
                return true;
            }
            cur = self.get(p).and_then(|n| n.parent);
        }
        false
    }

    /// Pre-order walk, bottom-to-top paint order.
    pub fn walk(&self, mut f: impl FnMut(&Node, usize)) {
        fn rec(d: &Document, id: NodeId, depth: usize, f: &mut dyn FnMut(&Node, usize)) {
            if let Some(n) = d.get(id) {
                f(n, depth);
                for &c in &n.children {
                    rec(d, c, depth + 1, f);
                }
            }
        }
        for &r in &self.roots {
            rec(self, r, 0, &mut f);
        }
    }

    /// Stable text dump (structure + props) for tests and debugging.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        self.walk(|n, depth| {
            let kind = match n.kind {
                NodeKind::Frame { radius, clip } => format!("frame r={radius} clip={clip}"),
                NodeKind::Group => "group".to_string(),
                NodeKind::Rect { radius } => format!("rect r={radius}"),
                NodeKind::Ellipse => "ellipse".to_string(),
            };
            let stroke = match n.stroke {
                Some((c, w)) => format!("{}@{}", c.to_hex(), w),
                None => "-".into(),
            };
            out.push_str(&format!(
                "{}{} #{:x} [{}] ({},{} {}x{}) fill={} stroke={}\n",
                "  ".repeat(depth),
                n.name,
                n.id,
                kind,
                n.x,
                n.y,
                n.w,
                n.h,
                n.fill.to_hex(),
                stroke
            ));
        });
        out
    }

    // ------------------------------------------------------------ hit testing

    /// Topmost node under absolute point `p`. Unless `deep`, a hit inside a group
    /// resolves to the outermost group (frames are not climbed through).
    pub fn hit_test(&self, p: Vec2, deep: bool) -> Option<NodeId> {
        for &r in self.roots.iter().rev() {
            if let Some(h) = self.hit_in(r, Vec2::ZERO, p) {
                return Some(if deep { h } else { self.climb_groups(h) });
            }
        }
        None
    }

    fn climb_groups(&self, mut id: NodeId) -> NodeId {
        while let Some(pid) = self.get(id).and_then(|n| n.parent) {
            match self.get(pid).map(|n| n.kind) {
                Some(NodeKind::Group) => id = pid,
                _ => break,
            }
        }
        id
    }

    fn hit_in(&self, id: NodeId, origin: Vec2, p: Vec2) -> Option<NodeId> {
        let n = self.get(id)?;
        let r = Rect::new(origin.x + n.x, origin.y + n.y, n.w, n.h);
        let child_origin = Vec2::new(r.x, r.y);
        match n.kind {
            NodeKind::Group => n.children.iter().rev().find_map(|&c| self.hit_in(c, child_origin, p)),
            NodeKind::Frame { clip, .. } => {
                if clip && !r.contains(p) {
                    return None; // clipped away: invisible, so unhittable
                }
                if let Some(h) = n.children.iter().rev().find_map(|&c| self.hit_in(c, child_origin, p)) {
                    return Some(h);
                }
                // Top-level frames are selected through their title, not their body,
                // otherwise you could never marquee-select or pan across one.
                if n.parent.is_some() && r.contains(p) {
                    Some(id)
                } else {
                    None
                }
            }
            _ => shape_contains(n.kind, r, p).then_some(id),
        }
    }

    /// Deepest frame containing `p`, ignoring `exclude` and their subtrees.
    pub fn container_at(&self, p: Vec2, exclude: &[NodeId]) -> Option<NodeId> {
        self.find_frame(&self.roots, Vec2::ZERO, p, exclude)
    }

    fn find_frame(&self, ids: &[NodeId], origin: Vec2, p: Vec2, exclude: &[NodeId]) -> Option<NodeId> {
        for &id in ids.iter().rev() {
            if exclude.contains(&id) {
                continue;
            }
            let Some(n) = self.get(id) else { continue };
            let r = Rect::new(origin.x + n.x, origin.y + n.y, n.w, n.h);
            let co = Vec2::new(r.x, r.y);
            match n.kind {
                NodeKind::Frame { .. } if r.contains(p) => {
                    return self.find_frame(&n.children, co, p, exclude).or(Some(id));
                }
                NodeKind::Group => {
                    if let Some(f) = self.find_frame(&n.children, co, p, exclude) {
                        return Some(f);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Marquee selection: a node is taken whole if fully enclosed; otherwise frames
    /// are searched for enclosed/touched children (a frame is never picked just for
    /// being touched), groups and shapes are taken if they intersect.
    pub fn marquee_hits(&self, m: Rect) -> Vec<NodeId> {
        let mut out = vec![];
        self.marquee_in(&self.roots, Vec2::ZERO, m, &mut out);
        out
    }

    fn marquee_in(&self, ids: &[NodeId], origin: Vec2, m: Rect, out: &mut Vec<NodeId>) {
        for &id in ids {
            let Some(n) = self.get(id) else { continue };
            let r = Rect::new(origin.x + n.x, origin.y + n.y, n.w, n.h);
            if !m.intersects(&r) {
                continue;
            }
            let enclosed = r.x >= m.x && r.y >= m.y && r.right() <= m.right() && r.bottom() <= m.bottom();
            match n.kind {
                NodeKind::Frame { .. } if !enclosed => {
                    self.marquee_in(&n.children, Vec2::new(r.x, r.y), m, out)
                }
                _ => out.push(id),
            }
        }
    }

    // ------------------------------------------------------------ ops

    /// Apply a local edit: mutates the document and queues the op for sync.
    pub fn apply(&mut self, op: Op) -> bool {
        let inverse = self.inverse_of(&op);
        let ok = self.apply_inner(&op);
        if ok {
            if let Some(inv) = inverse {
                self.record(inv);
            }
            self.outbox.push(op);
        }
        ok
    }

    // ------------------------------------------------------------ undo / redo

    /// The ops that would undo `op`, computed from the state *before* it is applied.
    fn inverse_of(&self, op: &Op) -> Option<Vec<Op>> {
        match op {
            Op::Insert { node, .. } => Some(vec![Op::Remove { id: node.id }]),
            Op::Remove { id } => {
                let n = self.get(*id)?;
                let mut out = vec![];
                self.subtree_inserts(*id, n.parent, self.index_in_parent(*id)?, &mut out);
                Some(out)
            }
            Op::Move { id, .. } => {
                let n = self.get(*id)?;
                Some(vec![Op::Move { id: *id, parent: n.parent, index: self.index_in_parent(*id)? }])
            }
            Op::Set { id, attr } => {
                let n = self.get(*id)?;
                let old = match attr {
                    Attr::X(_) => Attr::X(n.x),
                    Attr::Y(_) => Attr::Y(n.y),
                    Attr::W(_) => Attr::W(n.w),
                    Attr::H(_) => Attr::H(n.h),
                    Attr::Radius(_) => match n.kind {
                        NodeKind::Rect { radius } | NodeKind::Frame { radius, .. } => Attr::Radius(radius),
                        _ => return None,
                    },
                    Attr::Fill(_) => Attr::Fill(n.fill),
                    Attr::Stroke(_) => Attr::Stroke(n.stroke),
                    Attr::Name(_) => Attr::Name(n.name.clone()),
                    Attr::Clip(_) => match n.kind {
                        NodeKind::Frame { clip, .. } => Attr::Clip(clip),
                        _ => return None,
                    },
                };
                Some(vec![Op::Set { id: *id, attr: old }])
            }
        }
    }

    fn subtree_inserts(&self, id: NodeId, parent: Option<NodeId>, index: usize, out: &mut Vec<Op>) {
        let Some(n) = self.get(id) else { return };
        out.push(Op::Insert { node: n.clone(), parent, index });
        for (i, &c) in n.children.iter().enumerate() {
            self.subtree_inserts(c, Some(id), i, out);
        }
    }

    fn record(&mut self, inverse: Vec<Op>) {
        // A drag fires hundreds of Sets on the same attribute; only the first (the
        // original value) matters for undo.
        if let [Op::Set { id, attr }] = inverse.as_slice() {
            let dup = self.history.pending.iter().any(|g| {
                matches!(g.as_slice(), [Op::Set { id: i2, attr: a2 }]
                    if i2 == id && std::mem::discriminant(a2) == std::mem::discriminant(attr))
            });
            if dup {
                return;
            }
        }
        self.history.pending.push(inverse);
    }

    /// Close the gesture in progress: everything applied since the last call becomes one
    /// undo step. A new step invalidates the redo stack.
    pub fn commit_tx(&mut self) {
        if self.history.pending.is_empty() {
            return;
        }
        let entry = std::mem::take(&mut self.history.pending);
        self.history.undo.push(entry);
        self.history.redo.clear();
        if self.history.undo.len() > HISTORY_LIMIT {
            self.history.undo.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.history.undo.is_empty() || !self.history.pending.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.history.redo.is_empty()
    }

    /// Undo the last step. Returns the nodes it touched (for re-selecting them).
    /// The undo itself is recorded as redo, and its ops are queued for sync like any edit.
    pub fn undo(&mut self) -> Option<Vec<NodeId>> {
        self.commit_tx();
        let entry = self.history.undo.pop()?;
        let touched = self.replay(entry);
        let redo = std::mem::take(&mut self.history.pending);
        if !redo.is_empty() {
            self.history.redo.push(redo);
        }
        Some(touched)
    }

    pub fn redo(&mut self) -> Option<Vec<NodeId>> {
        self.commit_tx();
        let entry = self.history.redo.pop()?;
        let touched = self.replay(entry);
        let undo = std::mem::take(&mut self.history.pending);
        if !undo.is_empty() {
            self.history.undo.push(undo);
        }
        Some(touched)
    }

    fn replay(&mut self, entry: Entry) -> Vec<NodeId> {
        let mut touched = vec![];
        for group in entry.into_iter().rev() {
            for op in group {
                match &op {
                    Op::Insert { node, .. } => touched.push(node.id),
                    Op::Move { id, .. } | Op::Set { id, .. } => touched.push(*id),
                    Op::Remove { .. } => {}
                }
                self.apply(op);
            }
        }
        touched
    }

    /// Apply an edit that came from a peer (not re-queued).
    pub fn apply_remote(&mut self, op: Op) -> bool {
        self.apply_inner(&op)
    }

    fn detach(&mut self, id: NodeId) {
        let parent = self.nodes.get(&id).and_then(|n| n.parent);
        match parent {
            None => self.roots.retain(|&c| c != id),
            Some(p) => {
                if let Some(pn) = self.nodes.get_mut(&p) {
                    pn.children.retain(|&c| c != id);
                }
            }
        }
    }

    fn attach(&mut self, id: NodeId, parent: Option<NodeId>, index: usize) {
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = parent;
        }
        let list = match parent {
            None => &mut self.roots,
            Some(p) => match self.nodes.get_mut(&p) {
                Some(pn) => &mut pn.children,
                None => return,
            },
        };
        let i = index.min(list.len());
        list.insert(i, id);
    }

    fn remove_subtree(&mut self, id: NodeId) {
        let kids = self.nodes.get(&id).map(|n| n.children.clone()).unwrap_or_default();
        for k in kids {
            self.remove_subtree(k);
        }
        self.nodes.remove(&id);
    }

    fn apply_inner(&mut self, op: &Op) -> bool {
        match op {
            Op::Insert { node, parent, index } => {
                if self.nodes.contains_key(&node.id) {
                    return false;
                }
                if let Some(p) = parent {
                    match self.nodes.get(p) {
                        Some(pn) if pn.kind.is_container() => {}
                        _ => return false,
                    }
                }
                // Keep locally minted ids ahead of anything seen from this client.
                if (node.id >> 32) as u32 == self.client {
                    self.next_counter = self.next_counter.max((node.id & 0xFFFF_FFFF) + 1);
                }
                let mut n = node.clone();
                n.children.clear();
                n.parent = None;
                let id = n.id;
                self.nodes.insert(id, n);
                self.attach(id, *parent, *index);
                true
            }
            Op::Remove { id } => {
                if !self.nodes.contains_key(id) {
                    return false;
                }
                self.detach(*id);
                self.remove_subtree(*id);
                true
            }
            Op::Move { id, parent, index } => {
                if !self.nodes.contains_key(id) {
                    return false;
                }
                if let Some(p) = parent {
                    match self.nodes.get(p) {
                        Some(pn) if pn.kind.is_container() => {}
                        _ => return false,
                    }
                    if p == id || self.is_ancestor(*id, *p) {
                        return false; // would create a cycle
                    }
                }
                self.detach(*id);
                self.attach(*id, *parent, *index);
                true
            }
            Op::Set { id, attr } => {
                let Some(n) = self.nodes.get_mut(id) else { return false };
                match attr {
                    Attr::X(v) => n.x = *v,
                    Attr::Y(v) => n.y = *v,
                    Attr::W(v) => n.w = v.max(1.0),
                    Attr::H(v) => n.h = v.max(1.0),
                    Attr::Radius(v) => match &mut n.kind {
                        NodeKind::Rect { radius } | NodeKind::Frame { radius, .. } => *radius = v.max(0.0),
                        _ => return false,
                    },
                    Attr::Fill(c) => {
                        if !n.kind.has_paint() {
                            return false;
                        }
                        n.fill = *c;
                    }
                    Attr::Stroke(s) => {
                        if !n.kind.has_paint() {
                            return false;
                        }
                        n.stroke = *s;
                    }
                    Attr::Name(s) => n.name = s.clone(),
                    Attr::Clip(c) => match &mut n.kind {
                        NodeKind::Frame { clip, .. } => *clip = *c,
                        _ => return false,
                    },
                }
                true
            }
        }
    }

    // ------------------------------------------------------------ convenience edits

    /// Adds `node` on top of `parent`'s children and returns its fresh id.
    pub fn add(&mut self, mut node: Node, parent: Option<NodeId>) -> NodeId {
        node.id = self.fresh_id();
        let id = node.id;
        let index = self.children_of(parent).len();
        self.apply(Op::Insert { node, parent, index });
        id
    }

    pub fn remove(&mut self, id: NodeId) {
        self.apply(Op::Remove { id });
    }

    pub fn set(&mut self, id: NodeId, attr: Attr) {
        self.apply(Op::Set { id, attr });
    }

    pub fn set_prop(&mut self, id: NodeId, prop: Prop, v: f64) {
        match prop {
            Prop::X => self.set(id, Attr::X(v)),
            Prop::Y => self.set(id, Attr::Y(v)),
            Prop::W => self.set_rect_w(id, v),
            Prop::H => self.set_rect_h(id, v),
            Prop::Radius => self.set(id, Attr::Radius(v)),
            Prop::StrokeWidth => {
                let Some(n) = self.get(id) else { return };
                let stroke = if v <= 0.0 {
                    None
                } else {
                    Some((n.stroke.map(|(c, _)| c).unwrap_or(Rgba::rgb(0, 0, 0)), v))
                };
                self.set(id, Attr::Stroke(stroke));
            }
        }
    }

    fn set_rect_w(&mut self, id: NodeId, w: f64) {
        if let Some(n) = self.get(id) {
            let r = Rect::new(n.x, n.y, w.max(1.0), n.h);
            self.set_rect(id, r);
        }
    }

    fn set_rect_h(&mut self, id: NodeId, h: f64) {
        if let Some(n) = self.get(id) {
            let r = Rect::new(n.x, n.y, n.w, h.max(1.0));
            self.set_rect(id, r);
        }
    }

    pub fn set_fill(&mut self, id: NodeId, c: Rgba) {
        self.set(id, Attr::Fill(c));
    }

    /// Sets the stroke color; creates a 1px stroke if there was none.
    pub fn set_stroke_color(&mut self, id: NodeId, c: Rgba) {
        let w = self.get(id).and_then(|n| n.stroke.map(|(_, w)| w)).unwrap_or(1.0);
        self.set(id, Attr::Stroke(Some((c, w))));
    }

    /// Set a node's rect (parent space). Resizing a group scales its subtree;
    /// resizing a frame leaves its children alone.
    pub fn set_rect(&mut self, id: NodeId, r: Rect) {
        let Some(n) = self.get(id) else { return };
        let (old, kind, kids) = (n.rect(), n.kind, n.children.clone());
        if kind == NodeKind::Group && old.w > 0.0 && old.h > 0.0 {
            let (sx, sy) = (r.w / old.w, r.h / old.h);
            if (sx - 1.0).abs() > 1e-12 || (sy - 1.0).abs() > 1e-12 {
                for k in kids {
                    self.scale_subtree(k, sx, sy);
                }
            }
        }
        self.set(id, Attr::X(r.x));
        self.set(id, Attr::Y(r.y));
        self.set(id, Attr::W(r.w));
        self.set(id, Attr::H(r.h));
    }

    fn scale_subtree(&mut self, id: NodeId, sx: f64, sy: f64) {
        let Some(n) = self.get(id) else { return };
        let (r, kind, kids) = (n.rect(), n.kind, n.children.clone());
        self.set(id, Attr::X(r.x * sx));
        self.set(id, Attr::Y(r.y * sy));
        self.set(id, Attr::W(r.w * sx));
        self.set(id, Attr::H(r.h * sy));
        if kind == NodeKind::Group {
            for k in kids {
                self.scale_subtree(k, sx, sy);
            }
        }
    }

    pub fn bring_forward(&mut self, id: NodeId) {
        if let (Some(i), Some(n)) = (self.index_in_parent(id), self.get(id)) {
            let parent = n.parent;
            if i + 1 < self.children_of(parent).len() {
                self.apply(Op::Move { id, parent, index: i + 1 });
            }
        }
    }

    pub fn send_backward(&mut self, id: NodeId) {
        if let (Some(i), Some(n)) = (self.index_in_parent(id), self.get(id)) {
            let parent = n.parent;
            if i > 0 {
                self.apply(Op::Move { id, parent, index: i - 1 });
            }
        }
    }

    /// Reparent while keeping the node where it is on the canvas.
    pub fn reparent(&mut self, id: NodeId, parent: Option<NodeId>) {
        let Some(abs) = self.abs_rect(id) else { return };
        let index = self.children_of(parent).len();
        // Moving to the end of the same parent shouldn't count its own slot.
        let index = if self.get(id).map(|n| n.parent) == Some(parent) { index.saturating_sub(1) } else { index };
        if !self.apply(Op::Move { id, parent, index }) {
            return;
        }
        let o = match parent {
            None => Vec2::ZERO,
            Some(p) => self.abs_rect(p).map(|r| Vec2::new(r.x, r.y)).unwrap_or(Vec2::ZERO),
        };
        self.set(id, Attr::X(abs.x - o.x));
        self.set(id, Attr::Y(abs.y - o.y));
    }

    /// Recompute group bounds from children, walking up through group ancestors.
    /// Empty groups are removed. Call after edits to nodes inside groups.
    pub fn refit_ancestors(&mut self, id: NodeId) {
        let start = self.get(id).and_then(|n| n.parent);
        self.refit_from(start);
    }

    /// Refit `start` (if it is a group) and every group above it.
    pub fn refit_from(&mut self, start: Option<NodeId>) {
        let mut cur = start;
        while let Some(p) = cur {
            let Some(pn) = self.get(p) else { break };
            if pn.kind != NodeKind::Group {
                break;
            }
            let next = pn.parent;
            self.refit_group(p);
            cur = next;
        }
    }

    fn refit_group(&mut self, id: NodeId) {
        let Some(n) = self.get(id) else { return };
        let kids: Vec<Rect> = n.children.iter().filter_map(|&c| self.get(c).map(|k| k.rect())).collect();
        let Some(u) = kids.into_iter().reduce(|a, b| a.union(&b)) else {
            self.remove(id);
            return;
        };
        let (gx, gy) = (n.x, n.y);
        let child_ids = n.children.clone();
        if u.x != 0.0 || u.y != 0.0 {
            for c in child_ids {
                if let Some(k) = self.get(c) {
                    let (kx, ky) = (k.x, k.y);
                    self.set(c, Attr::X(kx - u.x));
                    self.set(c, Attr::Y(ky - u.y));
                }
            }
            self.set(id, Attr::X(gx + u.x));
            self.set(id, Attr::Y(gy + u.y));
        }
        self.set(id, Attr::W(u.w));
        self.set(id, Attr::H(u.h));
    }

    /// Wrap siblings in a new group (or frame, if `as_frame`). All nodes must share one
    /// parent. The new container takes the place of the topmost member.
    pub fn group(&mut self, ids: &[NodeId], as_frame: bool) -> Option<NodeId> {
        let first = self.get(*ids.first()?)?;
        let parent = first.parent;
        if ids.iter().any(|&i| self.get(i).map(|n| n.parent) != Some(parent)) {
            return None;
        }
        let mut sorted: Vec<NodeId> = ids.to_vec();
        sorted.sort_by_key(|&i| self.index_in_parent(i).unwrap_or(0));
        sorted.dedup();
        let top_index = self.index_in_parent(*sorted.last()?)?;
        let rects: Vec<Rect> = sorted.iter().filter_map(|&i| self.get(i).map(|n| n.rect())).collect();
        let u = rects.into_iter().reduce(|a, b| a.union(&b))?;

        let kind = if as_frame { NodeKind::Frame { radius: 0.0, clip: false } } else { NodeKind::Group };
        let mut g = Node::new(kind, u.x, u.y, u.w, u.h);
        if as_frame {
            g.fill = Rgba::rgba(255, 255, 255, 0); // transparent so wrapping doesn't hide content
        }
        g.id = self.fresh_id();
        let gid = g.id;
        self.apply(Op::Insert { node: g, parent, index: top_index + 1 });
        for (k, &c) in sorted.iter().enumerate() {
            self.apply(Op::Move { id: c, parent: Some(gid), index: k });
            if let Some(n) = self.get(c) {
                let (nx, ny) = (n.x - u.x, n.y - u.y);
                self.set(c, Attr::X(nx));
                self.set(c, Attr::Y(ny));
            }
        }
        Some(gid)
    }

    /// Dissolve a group (or frame) into its parent, keeping children in place.
    pub fn ungroup(&mut self, id: NodeId) -> Vec<NodeId> {
        let Some(g) = self.get(id) else { return vec![] };
        if !g.kind.is_container() {
            return vec![];
        }
        let (gx, gy, parent, kids) = (g.x, g.y, g.parent, g.children.clone());
        let at = self.index_in_parent(id).unwrap_or(0);
        for (k, &c) in kids.iter().enumerate() {
            self.apply(Op::Move { id: c, parent, index: at + k });
            if let Some(n) = self.get(c) {
                let (nx, ny) = (n.x + gx, n.y + gy);
                self.set(c, Attr::X(nx));
                self.set(c, Attr::Y(ny));
            }
        }
        self.remove(id);
        kids
    }

    pub fn demo() -> Self {
        let mut d = Document::new();

        let mut frame = Node::new(NodeKind::Frame { radius: 12.0, clip: true }, 80.0, 80.0, 640.0, 420.0);
        frame.name = "Landing".into();
        let f = d.add(frame, None);

        let mut card = Node::new(NodeKind::Rect { radius: 16.0 }, 40.0, 40.0, 240.0, 160.0);
        card.name = "Card".into();
        card.fill = Rgba::rgb(245, 245, 245);
        card.stroke = Some((Rgba::rgb(190, 190, 190), 1.0));
        d.add(card, Some(f));

        let mut blue = Node::new(NodeKind::Ellipse, 200.0, 140.0, 180.0, 180.0);
        blue.fill = Rgba::rgb(13, 153, 255);
        d.add(blue, Some(f));

        let mut badge = Node::new(NodeKind::Group, 400.0, 60.0, 120.0, 120.0);
        badge.name = "Badge".into();
        let g = d.add(badge, Some(f));
        let mut b1 = Node::new(NodeKind::Rect { radius: 24.0 }, 0.0, 0.0, 120.0, 120.0);
        b1.fill = Rgba::rgb(255, 120, 90);
        d.add(b1, Some(g));
        let mut b2 = Node::new(NodeKind::Ellipse, 30.0, 30.0, 60.0, 60.0);
        b2.fill = Rgba::rgb(255, 255, 255);
        d.add(b2, Some(g));

        // Hangs past the frame edge so you can see clipping.
        let mut over = Node::new(NodeKind::Ellipse, 520.0, 320.0, 160.0, 160.0);
        over.name = "Overflow".into();
        over.fill = Rgba::rgb(120, 90, 255);
        d.add(over, Some(f));

        let mut loose = Node::new(NodeKind::Rect { radius: 0.0 }, 780.0, 120.0, 140.0, 140.0);
        loose.fill = Rgba::rgb(255, 120, 90);
        d.add(loose, None);

        d.outbox.clear();
        d.history = History::default();
        d
    }
}
