//! CRDT replication for the scene graph, backed by Loro.
//!
//! The editor works on a plain in-memory [`Document`] (fast to render and hit-test).
//! Every local edit is an [`Op`]; [`Store::flush`] mirrors those ops into a Loro doc:
//!
//! * hierarchy + sibling order -> a `LoroTree` (movable tree with fractional indices)
//! * per-node properties       -> that tree node's metadata `LoroMap` (last-writer-wins per key)
//!
//! Peers exchange opaque byte blobs ([`Store::export_updates`] / [`Store::import`]) and
//! rebuild a `Document` with [`Store::to_document`]. Snapshots double as the file format.
use std::collections::HashMap;

use frame_core::{Attr, Document, Node, NodeId, NodeKind, Op, Rgba};
use loro::{ExportMode, LoroDoc, LoroMap, LoroTree, LoroValue, TreeID, VersionVector};

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub struct Store {
    doc: LoroDoc,
    tree: LoroTree,
    /// Editor node id -> Loro tree id. Rebuilt after every import.
    ids: HashMap<NodeId, TreeID>,
    last_export: VersionVector,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    pub fn new() -> Self {
        let doc = LoroDoc::new();
        let tree = doc.get_tree("scene");
        tree.enable_fractional_index(0);
        let last_export = VersionVector::default();
        Self { doc, tree, ids: HashMap::new(), last_export }
    }

    /// 31-bit prefix for locally minted node ids; derived from this peer's CRDT id so
    /// two peers can never mint the same `NodeId`. Pass to `Document::set_client`.
    pub fn client_prefix(&self) -> u32 {
        (self.doc.peer_id() & 0x7FFF_FFFF) as u32
    }

    /// Seed a store with an existing document (e.g. a fresh scene).
    pub fn from_document(doc: &Document) -> Result<Self, String> {
        let mut s = Self::new();
        let mut ops = vec![];
        for &r in doc.roots() {
            collect_inserts(doc, r, None, doc.index_in_parent(r).unwrap_or(0), &mut ops);
        }
        for op in &ops {
            s.apply_local(op)?;
        }
        s.doc.commit();
        Ok(s)
    }

    pub fn from_snapshot(bytes: &[u8]) -> Result<Self, String> {
        let mut s = Self::new();
        s.import(bytes)?;
        Ok(s)
    }

    // ------------------------------------------------------------ local -> CRDT

    /// Drain `doc.outbox` into the CRDT. Returns how many ops were mirrored.
    pub fn flush(&mut self, doc: &mut Document) -> Result<usize, String> {
        let ops = std::mem::take(&mut doc.outbox);
        let mut first_err = None;
        for op in &ops {
            if let Err(e) = self.apply_local(op) {
                first_err.get_or_insert(e);
            }
        }
        if !ops.is_empty() {
            self.doc.commit();
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(ops.len()),
        }
    }

    pub fn apply_local(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::Insert { node, parent, index } => {
                let parent_tid = match parent {
                    Some(p) => Some(*self.ids.get(p).ok_or("insert: unknown parent")?),
                    None => None,
                };
                let tid = self.tree.create_at(parent_tid, *index).map_err(err)?;
                let meta = self.tree.get_meta(tid).map_err(err)?;
                write_node(&meta, node)?;
                self.ids.insert(node.id, tid);
            }
            Op::Remove { id } => {
                if let Some(tid) = self.ids.remove(id) {
                    self.tree.delete(tid).map_err(err)?;
                }
            }
            Op::Move { id, parent, index } => {
                let tid = *self.ids.get(id).ok_or("move: unknown node")?;
                let parent_tid = match parent {
                    Some(p) => Some(*self.ids.get(p).ok_or("move: unknown parent")?),
                    None => None,
                };
                self.tree.mov_to(tid, parent_tid, *index).map_err(err)?;
            }
            Op::Set { id, attr } => {
                let tid = *self.ids.get(id).ok_or("set: unknown node")?;
                let meta = self.tree.get_meta(tid).map_err(err)?;
                write_attr(&meta, attr)?;
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ peers / files

    /// Everything since the previous call (or everything, the first time).
    /// May include some already-known remote ops after an `import`; that's harmless.
    pub fn export_updates(&mut self) -> Result<Vec<u8>, String> {
        self.doc.commit();
        let bytes = self.doc.export(ExportMode::updates(&self.last_export)).map_err(err)?;
        self.last_export = self.doc.oplog_vv();
        Ok(bytes)
    }

    /// Full history + state. This is also the on-disk file format.
    pub fn export_snapshot(&self) -> Result<Vec<u8>, String> {
        self.doc.commit();
        self.doc.export(ExportMode::Snapshot).map_err(err)
    }

    pub fn import(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.doc.import(bytes).map_err(err)?;
        self.rebuild_ids();
        Ok(())
    }

    // ------------------------------------------------------------ CRDT -> document

    /// Materialize the current CRDT state as an editor document.
    pub fn to_document(&self) -> Document {
        let mut d = Document::new();
        d.set_client(self.client_prefix());
        for (i, tid) in self.tree.roots().into_iter().enumerate() {
            self.read_subtree(&mut d, tid, None, i);
        }
        d.outbox.clear();
        d
    }

    fn read_subtree(&self, d: &mut Document, tid: TreeID, parent: Option<NodeId>, index: usize) {
        let Some(node) = self.read_node(tid) else { return };
        let id = node.id;
        if !d.apply_remote(Op::Insert { node, parent, index }) {
            return;
        }
        let kids = self.tree.children(tid).unwrap_or_default();
        for (i, k) in kids.into_iter().enumerate() {
            self.read_subtree(d, k, Some(id), i);
        }
    }

    fn read_node(&self, tid: TreeID) -> Option<Node> {
        let meta = self.tree.get_meta(tid).ok()?;
        let m = meta.get_value();
        let id = u64::from_str_radix(&get_str(&m, "id")?, 16).ok()?;
        let radius = get_f64(&m, "radius").unwrap_or(0.0);
        let kind = match get_str(&m, "kind")?.as_str() {
            "frame" => NodeKind::Frame { radius, clip: get_bool(&m, "clip").unwrap_or(false) },
            "group" => NodeKind::Group,
            "rect" => NodeKind::Rect { radius },
            "ellipse" => NodeKind::Ellipse,
            _ => return None,
        };
        let mut n = Node::new(
            kind,
            get_f64(&m, "x").unwrap_or(0.0),
            get_f64(&m, "y").unwrap_or(0.0),
            get_f64(&m, "w").unwrap_or(1.0),
            get_f64(&m, "h").unwrap_or(1.0),
        );
        n.id = id;
        if let Some(name) = get_str(&m, "name") {
            n.name = name;
        }
        if let Some(c) = get_str(&m, "fill").and_then(|h| parse_hex8(&h)) {
            n.fill = c;
        }
        n.stroke = get_str(&m, "stroke")
            .and_then(|h| parse_hex8(&h))
            .map(|c| (c, get_f64(&m, "sw").unwrap_or(1.0)));
        Some(n)
    }

    fn rebuild_ids(&mut self) {
        self.ids.clear();
        let mut stack: Vec<TreeID> = self.tree.roots();
        while let Some(tid) = stack.pop() {
            if let Ok(meta) = self.tree.get_meta(tid) {
                if let Some(id) = get_str(&meta.get_value(), "id").and_then(|s| u64::from_str_radix(&s, 16).ok()) {
                    self.ids.insert(id, tid);
                }
            }
            stack.extend(self.tree.children(tid).unwrap_or_default());
        }
    }
}

fn collect_inserts(doc: &Document, id: NodeId, parent: Option<NodeId>, index: usize, out: &mut Vec<Op>) {
    let Some(n) = doc.get(id) else { return };
    out.push(Op::Insert { node: n.clone(), parent, index });
    for (i, &c) in n.children.iter().enumerate() {
        collect_inserts(doc, c, Some(id), i, out);
    }
}

// ---------------------------------------------------------------- (de)serialization

fn kind_str(k: &NodeKind) -> &'static str {
    match k {
        NodeKind::Frame { .. } => "frame",
        NodeKind::Group => "group",
        NodeKind::Rect { .. } => "rect",
        NodeKind::Ellipse => "ellipse",
    }
}

fn write_node(meta: &LoroMap, n: &Node) -> Result<(), String> {
    meta.insert("id", format!("{:x}", n.id)).map_err(err)?;
    meta.insert("kind", kind_str(&n.kind)).map_err(err)?;
    meta.insert("name", n.name.as_str()).map_err(err)?;
    meta.insert("x", n.x).map_err(err)?;
    meta.insert("y", n.y).map_err(err)?;
    meta.insert("w", n.w).map_err(err)?;
    meta.insert("h", n.h).map_err(err)?;
    let (radius, clip) = match n.kind {
        NodeKind::Frame { radius, clip } => (radius, clip),
        NodeKind::Rect { radius } => (radius, false),
        _ => (0.0, false),
    };
    meta.insert("radius", radius).map_err(err)?;
    meta.insert("clip", clip).map_err(err)?;
    write_attr(meta, &Attr::Fill(n.fill))?;
    write_attr(meta, &Attr::Stroke(n.stroke))
}

fn write_attr(meta: &LoroMap, attr: &Attr) -> Result<(), String> {
    let r = match attr {
        Attr::X(v) => meta.insert("x", *v),
        Attr::Y(v) => meta.insert("y", *v),
        Attr::W(v) => meta.insert("w", v.max(1.0)),
        Attr::H(v) => meta.insert("h", v.max(1.0)),
        Attr::Radius(v) => meta.insert("radius", v.max(0.0)),
        Attr::Clip(c) => meta.insert("clip", *c),
        Attr::Name(s) => meta.insert("name", s.as_str()),
        Attr::Fill(c) => meta.insert("fill", hex8(*c)),
        Attr::Stroke(Some((c, w))) => meta.insert("stroke", hex8(*c)).and_then(|_| meta.insert("sw", *w)),
        Attr::Stroke(None) => meta.insert("stroke", "").and_then(|_| meta.insert("sw", 0.0)),
    };
    r.map_err(err)
}

/// `RRGGBBAA`: keeps alpha (the hex field in the UI is RGB-only).
fn hex8(c: Rgba) -> String {
    format!("{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
}

fn parse_hex8(s: &str) -> Option<Rgba> {
    if s.len() == 8 && s.is_ascii() {
        let p = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        Some(Rgba::rgba(p(0)?, p(2)?, p(4)?, p(6)?))
    } else {
        Rgba::from_hex(s)
    }
}

fn get_f64(m: &LoroValue, key: &str) -> Option<f64> {
    match m.get_by_key(key)? {
        LoroValue::Double(d) => Some(*d),
        LoroValue::I64(i) => Some(*i as f64),
        _ => None,
    }
}

fn get_bool(m: &LoroValue, key: &str) -> Option<bool> {
    match m.get_by_key(key)? {
        LoroValue::Bool(b) => Some(*b),
        _ => None,
    }
}

fn get_str(m: &LoroValue, key: &str) -> Option<String> {
    match m.get_by_key(key)? {
        LoroValue::String(s) => Some(s.as_str().to_owned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
