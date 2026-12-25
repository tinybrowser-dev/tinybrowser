mod blend;
mod color;
mod filters;
mod gradient;
mod kurbo_css;
mod layers;
mod render;
mod sizing;
mod text;
mod text_decorations;

use anyrender::{PaintScene, Scene};
use blitz_dom::{BaseDocument, NodeId};
use render::BlitzDomPainter;

const FONT_EMBOLDEN_ENABLED: bool = cfg!(any(
    feature = "font-embolden",
    all(feature = "apple-font-embolden", target_os = "macos"),
    all(feature = "apple-font-embolden", target_os = "ios"),
));

pub trait ExternalSubDocumentProvider {
    fn scene(&self, node_id: NodeId) -> Option<&Scene>;
}

pub fn paint_scene(
    scene: &mut impl PaintScene,
    doc: &mut BaseDocument,
    visual_zoom: f64,
    width: u32,
    height: u32,
    x_offset: u32,
    y_offset: u32,
) {
    paint_scene_with_sub_documents(
        scene,
        doc,
        visual_zoom,
        width,
        height,
        x_offset,
        y_offset,
        None,
    );
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
#[expect(
    clippy::too_many_arguments,
    reason = "transitional blitz-paint entry point (#859)"
)]
pub fn paint_scene_with_sub_documents(
    scene: &mut impl PaintScene,
    doc: &mut BaseDocument,
    visual_zoom: f64,
    width: u32,
    height: u32,
    x_offset: u32,
    y_offset: u32,
    external_sub_documents: Option<&dyn ExternalSubDocumentProvider>,
) {
    if visual_zoom <= 0.0 || !visual_zoom.is_finite() {
        return;
    }

    let generator = BlitzDomPainter::new(
        doc,
        visual_zoom,
        width,
        height,
        x_offset as f64,
        y_offset as f64,
    )
    .with_external_sub_documents(external_sub_documents);
    generator.paint_scene(scene);
}
