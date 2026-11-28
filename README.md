# Frame

A Figma-style vector design tool in Rust. Vello renders, winit handles windows/input, one codebase for native + web.

## Layout
- `crates/core`  - headless scene graph (frames, groups, nesting, clipping), op log, camera, tools, interaction state machine (no deps, has tests)
- `crates/sync`  - Loro CRDT mirror of the scene graph: peer updates + snapshot file format
- `crates/app`   - winit + wgpu + Vello shell, custom Vello-drawn UI (toolbar, layers + properties panels, Parley text), native + wasm

## Run
Needs Rust 1.89+.

    cargo test -p frame-core -p frame-sync
    cargo run -p frame --release

Web (WebGPU browser):

    rustup target add wasm32-unknown-unknown
    cargo install trunk
    cd crates/app && trunk serve --open

## Controls
- V / F / R / O: select / frame / rectangle / ellipse (or click the toolbar)
- New shapes land in the deepest frame under the cursor; drag a shape in or out of a frame to reparent it (it stays put on canvas)
- Ctrl/Cmd-click or double-click selects through groups. Click a top-level frame's title to select the frame
- Ctrl+G group, Ctrl+Shift+G ungroup, Ctrl+Alt+G wrap selection in a frame
- Ctrl+Z undo, Ctrl+Shift+Z / Ctrl+Y redo. A whole drag, creation, group or panel edit is one step
- Ctrl+S saves `untitled.frame` (a Loro snapshot) in the working directory; it is loaded on startup
- Click a shape: select. Shift-click: add/remove. Drag empty space: marquee
- Drag a shape: move. Drag a handle: resize (flips past the opposite edge)
- Click with R/O: 100x100 shape. Drag: sized shape
- Scroll: pan. Ctrl/Cmd + scroll (or pinch): zoom at cursor. Space+drag or middle mouse: pan
- Delete / Backspace: delete. Esc: deselect
- Ctrl/Cmd + ] / [ : bring forward / send backward
- Layers panel (left): click to select, shift-click to toggle, scroll the list, hover highlights on canvas
- Properties panel (right, single selection): click a field to edit. X/Y/W/H/radius/stroke width take numbers,
  Fill/Stroke take hex. Enter/Tab/click-away commits, Esc cancels, Up/Down nudges by 1 (Shift = 10)

## Fonts
Inter (variable, SIL OFL) is bundled in `crates/app/assets/` so native and web render identically.

## Next
Networking for sync (relay server + cursors), text nodes on the canvas, pen tool, auto-layout.
