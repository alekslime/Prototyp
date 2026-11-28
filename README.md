# Frame

A Figma-style vector design tool in Rust. Vello renders, winit handles windows/input, one codebase for native + web.

## Layout
- `crates/core`  - headless document model, camera, tools, interaction state machine (no deps, has tests)
- `crates/app`   - winit + wgpu + Vello shell, custom Vello-drawn UI (toolbar), native + wasm

## Run
Needs Rust 1.89+.

    cargo test -p frame-core
    cargo run -p frame --release

Web (WebGPU browser):

    rustup target add wasm32-unknown-unknown
    cargo install trunk
    cd crates/app && trunk serve --open

## Controls
- V / R / O: select / rectangle / ellipse (or click the toolbar)
- Click a shape: select. Shift-click: add/remove. Drag empty space: marquee
- Drag a shape: move. Drag a handle: resize (flips past the opposite edge)
- Click with R/O: 100x100 shape. Drag: sized shape
- Scroll: pan. Ctrl/Cmd + scroll (or pinch): zoom at cursor. Space+drag or middle mouse: pan
- Delete / Backspace: delete. Esc: deselect

## Next
Step 2: scene graph (frames/groups), layers + properties panels (custom Vello UI + text via parley), CRDT-backed document (loro).
# Prototyp
