//! Text shaping/layout via Parley, glyph drawing via Vello.
//! Inter (OFL, see assets/Inter-LICENSE.txt) is bundled so native and web look identical.
use std::borrow::Cow;

use parley::{FontContext, FontFamily, Layout, LayoutContext, PositionedLayoutItem, StyleProperty};
use vello::kurbo::Affine;
use vello::peniko::{Brush, Color, Fill};
use vello::{Glyph, Scene};

static INTER: &[u8] = include_bytes!("../assets/Inter.ttf");

pub struct TextCtx {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    family: String,
}

impl TextCtx {
    pub fn new() -> Self {
        let mut font_cx = FontContext::new();
        let registered = font_cx
            .collection
            .register_fonts(parley::fontique::Blob::from(INTER.to_vec()), None);
        let family = registered
            .first()
            .and_then(|(id, _)| font_cx.collection.family_name(*id).map(str::to_owned))
            .unwrap_or_else(|| "sans-serif".to_owned());
        Self { font_cx, layout_cx: LayoutContext::new(), family }
    }

    fn layout(&mut self, text: &str, size: f32) -> Layout<()> {
        let family = self.family.clone();
        let mut builder = self.layout_cx.ranged_builder(&mut self.font_cx, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(FontFamily::Source(Cow::Owned(family)));
        let mut layout = builder.build(text);
        layout.break_all_lines(None);
        layout
    }

    pub fn measure(&mut self, text: &str, size: f32) -> f32 {
        self.layout(text, size).full_width()
    }

    /// Draws `text` with its top-left at `(x, y)`; if `row_h` is given, the line is
    /// vertically centered in a row of that height starting at `y`. Returns the text width.
    pub fn draw(
        &mut self,
        scene: &mut Scene,
        tf: Affine,
        text: &str,
        size: f32,
        color: Color,
        x: f64,
        y: f64,
        row_h: Option<f64>,
    ) -> f32 {
        let layout = self.layout(text, size);
        let y = match row_h {
            Some(h) => y + (h - layout.height() as f64) * 0.5,
            None => y,
        };
        let brush = Brush::Solid(color);
        let origin = tf * Affine::translate((x, y));
        for line in layout.lines() {
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(run) = item {
                    let r = run.run();
                    scene
                        .draw_glyphs(r.font())
                        .brush(&brush)
                        .hint(false)
                        .transform(origin)
                        .font_size(r.font_size())
                        .draw(
                            Fill::NonZero,
                            run.positioned_glyphs()
                                .map(|g| Glyph { id: g.id as u32, x: g.x, y: g.y }),
                        );
                }
            }
        }
        layout.full_width()
    }
}
