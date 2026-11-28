mod panels;
mod render;
mod text;
mod ui;

use std::sync::Arc;

use frame_core::{Button, CursorHint, Document, Editor, Mods, Tool, Vec2};
use frame_sync::Store;
use web_time::Instant;
use panels::{PanelHit, PanelState};
use text::TextCtx;
use vello::{wgpu, AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, NamedKey},
    window::{CursorIcon, Window, WindowId},
};

struct Gfx {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    blitter: wgpu::util::TextureBlitter,
    _target: wgpu::Texture,
    target_view: wgpu::TextureView,
}

fn make_target(device: &wgpu::Device, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vello-target"),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

impl Gfx {
    async fn new(window: Arc<Window>) -> Gfx {
        let size = window.inner_size();
        let (w, h) = (size.width.max(1), size.height.max(1));

        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window).expect("create surface");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("no suitable GPU adapter");
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await
            .expect("request device");

        // Vello writes sRGB-encoded values into an Rgba8Unorm texture, so the surface must be
        // a non-sRGB format or the blit would double-encode and wash everything out.
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm))
            .unwrap_or(caps.formats[0]);
        let mut config = surface.get_default_config(&adapter, w, h).expect("surface config");
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);

        let renderer = Renderer::new(
            &device,
            RendererOptions { antialiasing_support: AaSupport::area_only(), ..Default::default() },
        )
        .expect("create vello renderer");
        let blitter = wgpu::util::TextureBlitter::new(&device, format);
        let (_target, target_view) = make_target(&device, w, h);

        Gfx { surface, device, queue, config, renderer, blitter, _target, target_view }
    }

    fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == (self.config.width, self.config.height) {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
        let (t, v) = make_target(&self.device, w, h);
        self._target = t;
        self.target_view = v;
    }

    fn draw(&mut self, scene: &Scene) {
        use wgpu::CurrentSurfaceTexture as Cst;
        self.renderer
            .render_to_texture(
                &self.device,
                &self.queue,
                scene,
                &self.target_view,
                &RenderParams {
                    base_color: render::canvas_color(),
                    width: self.config.width,
                    height: self.config.height,
                    antialiasing_method: AaConfig::Area,
                },
            )
            .expect("vello render");

        let frame = match self.surface.get_current_texture() {
            Cst::Success(f) | Cst::Suboptimal(f) => f,
            Cst::Outdated | Cst::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            _ => return, // Timeout / Occluded / Validation: skip this frame
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.blitter.copy(&self.device, &mut enc, &self.target_view, &view);
        self.queue.submit([enc.finish()]);
        self.queue.present(frame);
    }
}

enum UserEvent {
    GpuReady(Box<Gfx>),
}

struct App {
    proxy: EventLoopProxy<UserEvent>,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    editor: Editor,
    scene: Scene,
    text: TextCtx,
    panels: PanelState,
    mods: Mods,
    alt: bool,
    /// Pointer in logical px.
    pointer: Vec2,
    /// CRDT mirror of the document (also the file format).
    store: Store,
    last_click: Option<(Instant, Vec2)>,
}

/// Where Ctrl+S writes (native only) and startup loads from.
#[cfg(not(target_arch = "wasm32"))]
const SAVE_PATH: &str = "untitled.frame";

/// Load the saved scene if there is one, otherwise start from the demo.
fn load_scene() -> (Document, Store) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(bytes) = std::fs::read(SAVE_PATH) {
        match Store::from_snapshot(&bytes) {
            Ok(store) => {
                let doc = store.to_document();
                return (doc, store);
            }
            Err(e) => eprintln!("could not load {SAVE_PATH}: {e}"),
        }
    }
    let mut doc = Document::demo();
    let store = Store::from_document(&doc).expect("seed CRDT");
    doc.set_client(store.client_prefix());
    (doc, store)
}

impl App {
    fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        let (doc, store) = load_scene();
        let mut editor = Editor::new(doc);
        // Start with the content clear of the layers panel.
        editor.camera.pan = Vec2::new(panels::LEFT_W + 20.0, 40.0);
        Self {
            proxy,
            window: None,
            gfx: None,
            editor,
            scene: Scene::new(),
            text: TextCtx::new(),
            panels: PanelState::default(),
            mods: Mods::default(),
            alt: false,
            pointer: Vec2::ZERO,
            store,
            last_click: None,
        }
    }

    /// Mirror any pending local ops into the CRDT.
    fn sync(&mut self) {
        // Between gestures, everything applied so far becomes one undo step.
        self.editor.settle();
        if let Err(e) = self.store.flush(&mut self.editor.doc) {
            eprintln!("sync error: {e}");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save(&mut self) {
        self.sync();
        match self.store.export_snapshot() {
            Ok(bytes) => match std::fs::write(SAVE_PATH, bytes) {
                Ok(()) => eprintln!("saved {SAVE_PATH}"),
                Err(e) => eprintln!("save failed: {e}"),
            },
            Err(e) => eprintln!("save failed: {e}"),
        }
    }

    fn viewport(&self) -> Vec2 {
        match &self.window {
            Some(w) => {
                let s = w.inner_size();
                let d = w.scale_factor();
                Vec2::new(s.width as f64 / d, s.height as f64 / d)
            }
            None => Vec2::ZERO,
        }
    }

    fn redraw(&mut self) {
        let (Some(window), Some(gfx)) = (&self.window, &mut self.gfx) else { return };
        let dpr = window.scale_factor();
        let s = window.inner_size();
        let vp = Vec2::new(s.width as f64 / dpr, s.height as f64 / dpr);
        render::build(&mut self.scene, &self.editor, vp, dpr, &mut self.text, &self.panels);
        gfx.draw(&self.scene);
    }

    fn sync_cursor(&self) {
        let Some(w) = &self.window else { return };
        let vp = self.viewport();
        let icon = if panels::over_panel(vp, self.pointer) {
            match panels::hit(vp, self.pointer, &self.editor, &self.panels) {
                PanelHit::None => CursorIcon::Default,
                PanelHit::Layer(_) | PanelHit::Arrow(_) => CursorIcon::Pointer,
                PanelHit::Field(panels::Field::Clip) => CursorIcon::Pointer,
                PanelHit::Field(_) => CursorIcon::Text,
            }
        } else if ui::over_bar(vp, self.pointer) {
            CursorIcon::Pointer
        } else {
            match self.editor.cursor_hint() {
                CursorHint::Default => CursorIcon::Default,
                CursorHint::Grab => CursorIcon::Grab,
                CursorHint::Grabbing => CursorIcon::Grabbing,
                CursorHint::Crosshair => CursorIcon::Crosshair,
                CursorHint::Move => CursorIcon::Move,
                CursorHint::ResizeNS => CursorIcon::NsResize,
                CursorHint::ResizeEW => CursorIcon::EwResize,
                CursorHint::ResizeNWSE => CursorIcon::NwseResize,
                CursorHint::ResizeNESW => CursorIcon::NeswResize,
            }
        };
        w.set_cursor(icon);
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes().with_title("Frame");
        #[cfg(target_arch = "wasm32")]
        let attrs = {
            use winit::platform::web::WindowAttributesExtWebSys;
            attrs.with_append(true)
        };
        let window = Arc::new(el.create_window(attrs).expect("create window"));
        #[cfg(target_arch = "wasm32")]
        web::fit_to_browser(window.clone());
        self.window = Some(window.clone());

        let proxy = self.proxy.clone();
        let init = async move {
            let gfx = Gfx::new(window).await;
            let _ = proxy.send_event(UserEvent::GpuReady(Box::new(gfx)));
        };
        #[cfg(not(target_arch = "wasm32"))]
        pollster::block_on(init);
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(init);
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::GpuReady(g) => {
                self.gfx = Some(*g);
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.handle_window_event(el, id, event);
        self.sync();
    }
}

impl App {
    fn handle_window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(window) = self.window.clone() else { return };
        let dpr = window.scale_factor();

        match event {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
                window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => window.request_redraw(),
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.mods = Mods { shift: s.shift_key(), ctrl: s.control_key() || s.super_key(), deep: false };
                self.alt = s.alt_key();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Vec2::new(position.x / dpr, position.y / dpr);
                self.editor.pointer_move(self.pointer);
                let vp = self.viewport();
                if panels::over_panel(vp, self.pointer) {
                    self.editor.hover = match panels::hit(vp, self.pointer, &self.editor, &self.panels) {
                        PanelHit::Layer(id) => Some(id),
                        _ => None,
                    };
                }
                self.sync_cursor();
                window.request_redraw();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let btn = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    _ => return,
                };
                match state {
                    ElementState::Pressed => {
                        let vp = self.viewport();
                        // Any click elsewhere commits a field being edited.
                        self.panels.commit(&mut self.editor);
                        if btn == Button::Left && panels::over_panel(vp, self.pointer) {
                            match panels::hit(vp, self.pointer, &self.editor, &self.panels) {
                                PanelHit::Layer(id) => {
                                    if self.mods.shift {
                                        self.editor.toggle_select(id);
                                    } else {
                                        self.editor.select_only(id);
                                    }
                                }
                                PanelHit::Arrow(id) => self.panels.toggle_collapsed(id),
                                PanelHit::Field(f) => self.panels.activate(f, &mut self.editor),
                                PanelHit::None => {}
                            }
                        } else if btn == Button::Left && ui::over_bar(vp, self.pointer) {
                            if let Some(t) = ui::hit(vp, self.pointer) {
                                self.editor.set_tool(t);
                            }
                        } else {
                            // Ctrl/Cmd-click or a quick double-click selects through groups.
                            let now = Instant::now();
                            let dbl = self.last_click.map_or(false, |(t, p)| {
                                now.duration_since(t).as_millis() < 350 && (p - self.pointer).len() < 4.0
                            });
                            self.last_click = Some((now, self.pointer));
                            let mods = Mods { deep: self.mods.ctrl || dbl, ..self.mods };
                            self.editor.pointer_down(self.pointer, btn, mods);
                        }
                    }
                    ElementState::Released => self.editor.pointer_up(self.pointer),
                }
                self.sync_cursor();
                window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Vec2::new(x as f64 * 40.0, y as f64 * 40.0),
                    MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x / dpr, p.y / dpr),
                };
                let vp = self.viewport();
                if self.pointer.x < panels::LEFT_W {
                    self.panels.scroll_layers(d.y, vp, &self.editor);
                } else if !panels::over_panel(vp, self.pointer) {
                    self.editor.wheel(self.pointer, d, self.mods.ctrl);
                }
                window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if pressed && self.panels.is_editing() {
                    self.panels.key(&event.logical_key, self.mods, &mut self.editor);
                    window.request_redraw();
                    return;
                }
                match &event.logical_key {
                    Key::Named(NamedKey::Space) => self.editor.set_space(pressed),
                    Key::Named(NamedKey::Delete) | Key::Named(NamedKey::Backspace) if pressed => {
                        self.editor.delete_selection()
                    }
                    Key::Named(NamedKey::Escape) if pressed => self.editor.clear_selection(),
                    Key::Character(c) if pressed && self.mods.ctrl => {
                        let k = c.as_str().to_lowercase();
                        match k.as_str() {
                            // Ctrl/Cmd + ] / [ : bring forward / send backward
                            "]" | "[" => {
                                if let Some(&id) = self.editor.selection.first() {
                                    if k == "]" {
                                        self.editor.doc.bring_forward(id);
                                    } else {
                                        self.editor.doc.send_backward(id);
                                    }
                                }
                            }
                            // Ctrl+Z undo, Ctrl+Shift+Z / Ctrl+Y redo
                            "z" => {
                                if self.mods.shift {
                                    self.editor.redo();
                                } else {
                                    self.editor.undo();
                                }
                            }
                            "y" => self.editor.redo(),
                            // Ctrl+G group, Ctrl+Shift+G ungroup, Ctrl+Alt+G frame selection
                            "g" => {
                                if self.mods.shift {
                                    self.editor.ungroup_selection();
                                } else {
                                    self.editor.group_selection(self.alt);
                                }
                            }
                            #[cfg(not(target_arch = "wasm32"))]
                            "s" => self.save(),
                            _ => {}
                        }
                    }
                    Key::Character(c) if pressed && !event.repeat && !self.mods.ctrl => {
                        match c.as_str().to_lowercase().as_str() {
                            "v" => self.editor.set_tool(Tool::Select),
                            "f" => self.editor.set_tool(Tool::Frame),
                            "r" => self.editor.set_tool(Tool::Rect),
                            "o" => self.editor.set_tool(Tool::Ellipse),
                            _ => {}
                        }
                    }
                    _ => {}
                }
                self.sync_cursor();
                window.request_redraw();
            }
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }
}

pub fn run() {
    #[cfg(target_arch = "wasm32")]
    console_error_panic_hook::set_once();

    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("event loop");
    let app = App::new(event_loop.create_proxy());

    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut app = app;
        event_loop.run_app(&mut app).expect("run app");
    }
    #[cfg(target_arch = "wasm32")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(app);
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use std::sync::Arc;
    use wasm_bindgen::{closure::Closure, JsCast};
    use winit::{dpi::LogicalSize, window::Window};

    fn browser_size() -> LogicalSize<f64> {
        let w = web_sys::window().expect("window");
        LogicalSize::new(
            w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1024.0),
            w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(768.0),
        )
    }

    /// Make the canvas fill the browser window and follow resizes.
    pub fn fit_to_browser(window: Arc<Window>) {
        let _ = window.request_inner_size(browser_size());
        let cb = Closure::<dyn FnMut()>::new(move || {
            let _ = window.request_inner_size(browser_size());
        });
        web_sys::window()
            .expect("window")
            .add_event_listener_with_callback("resize", cb.as_ref().unchecked_ref())
            .expect("resize listener");
        cb.forget();
    }
}
