mod blend;
mod color;
mod filters;
mod gradient;
mod kurbo_css;
mod layers;
pub mod raster;
mod render;
pub mod scene;
mod sizing;
pub mod svg;
mod text;
mod text_decorations;

use layout::{DocRef, NodeId};
use render::DocumentPainter;

pub use raster::{PixelRect, RasterOutput, Rasterizer, rasterize_svg};
pub use scene::{PaintScene, Scene};
pub use svg::render_svg_tree;

const FONT_EMBOLDEN_ENABLED: bool = false;

pub trait ExternalSubDocumentProvider {
    fn scene(&self, node_id: NodeId) -> Option<&Scene>;
}

#[derive(Clone, Copy, Debug)]
pub struct PaintViewport {
    pub visual_zoom: f64,
    pub width: u32,
    pub height: u32,
    pub x_offset: u32,
    pub y_offset: u32,
}

pub fn paint_scene(scene: &mut impl PaintScene, doc: DocRef<'_>, viewport: PaintViewport) {
    paint_scene_with_sub_documents(scene, doc, viewport, None);
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
pub fn paint_scene_with_sub_documents(
    scene: &mut impl PaintScene,
    doc: DocRef<'_>,
    viewport: PaintViewport,
    external_sub_documents: Option<&dyn ExternalSubDocumentProvider>,
) {
    if viewport.visual_zoom <= 0.0 || !viewport.visual_zoom.is_finite() {
        return;
    }

    let generator = DocumentPainter::new(
        doc,
        viewport.visual_zoom,
        viewport.width,
        viewport.height,
        f64::from(viewport.x_offset),
        f64::from(viewport.y_offset),
    )
    .with_external_sub_documents(external_sub_documents);
    generator.paint_scene(scene);
}
