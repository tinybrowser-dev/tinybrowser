use std::collections::HashMap;

use anyrender::Scene;
use paint::ExternalSubDocumentProvider;

use super::{Engine, FrameId};

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
// https://drafts.csswg.org/css-backgrounds/#special-backgrounds — each document paints its own canvas background, so a child is painted with its viewport, not the parent's.
pub(crate) struct SubDocumentScenes {
    scenes: HashMap<(FrameId, layout::NodeId), Scene>,
}

pub(crate) struct SubDocuments<'a> {
    frame: FrameId,
    scenes: &'a HashMap<(FrameId, layout::NodeId), Scene>,
}

impl ExternalSubDocumentProvider for SubDocuments<'_> {
    fn scene(&self, node_id: layout::NodeId) -> Option<&Scene> {
        self.scenes.get(&(self.frame, node_id))
    }
}

impl SubDocumentScenes {
    pub(crate) fn provider(&self, frame: FrameId) -> SubDocuments<'_> {
        SubDocuments {
            frame,
            scenes: &self.scenes,
        }
    }
}

impl Engine {
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — "the content navigable's content document is rendered in the iframe's content box". The child document belongs to the frame tree, not to the parent's Blitz sub-document slot, so the paint scene is assembled from both trees before the parent is painted.
    pub(crate) fn sub_document_scenes(&self, root: FrameId, scale: f64) -> SubDocumentScenes {
        let order = self.sub_document_paint_order(root);
        let mut scales = HashMap::new();
        scales.insert(root, scale);
        // https://drafts.csswg.org/css-viewport/#effective-zoom — a document lays out in unscaled CSS pixels, and the zoom of every frame element above it magnifies its scene, so the scale is the product along the frame chain.
        for &(parent, child, container) in &order {
            let parent_scale = scales.get(&parent).copied().unwrap_or(scale);
            let child_scale =
                parent_scale * f64::from(self.frame_container_zoom(parent, container));
            scales.insert(child, child_scale);
        }
        let mut scenes = HashMap::new();
        for (parent, child, container) in order.into_iter().rev() {
            let child_scale = scales.get(&child).copied().unwrap_or(scale);
            let Some(scene) = self.paint_sub_document_scene(child, child_scale, &scenes) else {
                continue;
            };
            scenes.insert((parent, container.node), scene);
        }
        SubDocumentScenes { scenes }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — every document nested in the captured frame is painted with it, so damage in any of them invalidates the next capture.
    pub(crate) fn contained_frames(&self, root: FrameId) -> Vec<FrameId> {
        let tree = self.runtime.shared.lock();
        let mut order = Vec::new();
        collect_contained_frames(&tree.tree, root, &mut order);
        let mut frames = Vec::with_capacity(order.len() + 1);
        frames.push(root);
        frames.extend(order.into_iter().map(|(_, child, _)| child));
        frames
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — a nested document is painted before the document that embeds it, so walking the frame tree from the root and reversing visits every child before its parent.
    fn sub_document_paint_order(
        &self,
        root: FrameId,
    ) -> Vec<(FrameId, FrameId, crate::dom::tree::NodeId)> {
        let tree = self.runtime.shared.lock();
        let mut order = Vec::new();
        collect_contained_frames(&tree.tree, root, &mut order);
        order
    }

    fn paint_sub_document_scene(
        &self,
        frame: FrameId,
        scale: f64,
        scenes: &HashMap<(FrameId, layout::NodeId), Scene>,
    ) -> Option<Scene> {
        let document = self.frames.get(&frame)?;
        let viewport = document.viewport;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the iframe content box is a small non-negative length"
        )]
        let width = (f64::from(viewport.width) * scale).round() as u32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the iframe content box is a small non-negative length"
        )]
        let height = (f64::from(viewport.height) * scale).round() as u32;
        if width == 0 || height == 0 {
            return None;
        }
        let world = document.world();
        let world = world.borrow();
        let mut parsed = world.main_document_mut()?;
        crate::render::resolve_until_settled(
            &mut parsed.document.base,
            world.runtime.animation_seconds(),
        );
        parsed.document.sync_highlights();
        let provider = SubDocuments { frame, scenes };
        let mut scene = Scene::new();
        let visual_zoom = scale / parsed.document.base.viewport().scale_f64();
        paint::paint_scene_with_sub_documents(
            &mut scene,
            &mut parsed.document.base,
            paint::PaintViewport {
                visual_zoom,
                width,
                height,
                x_offset: 0,
                y_offset: 0,
            },
            Some(&provider),
        );
        Some(scene)
    }
}

fn collect_contained_frames(
    tree: &crate::messaging::FrameTree,
    parent: FrameId,
    order: &mut Vec<(FrameId, FrameId, crate::dom::tree::NodeId)>,
) {
    for &child in tree.children(parent) {
        let Some(container) = tree.container(child) else {
            continue;
        };
        order.push((parent, child, container));
        collect_contained_frames(tree, child, order);
    }
}
