//! Headless editor core: document model, camera, tools and interaction state machine.
pub mod doc;
pub mod editor;
pub mod geom;

pub use doc::{Attr, Document, Node, NodeId, NodeKind, Op, Prop, Rgba};
pub use editor::{Button, Camera, CursorHint, Editor, Handle, Mods, Tool};
pub use geom::{Rect, Vec2};

#[cfg(test)]
mod tests;
