use crate::protocol::FrameId;
use crate::render::{FrameDelta, RenderError, RgbaImage, RgbaPatch};

pub(crate) const MAX_VIEWPORT_SIDE: u32 = 4096;

pub(crate) use crate::INVALID_BASE_URL;

pub(crate) fn layout_base_url(url: &url::Url) -> String {
    if url.cannot_be_a_base() {
        INVALID_BASE_URL.to_owned()
    } else {
        url.as_str().to_owned()
    }
}

pub(crate) fn resolve_until_settled(base: &mut layout::DocMut<'_>, animation_seconds: f64) -> u32 {
    let mut passes = 0;
    for _ in 0..8 {
        base.flush_pending_image_failures();
        let first_animation_sample = passes == 0 && base.is_animating();
        if !base.has_changes() && !first_animation_sample {
            break;
        }
        let frame_time =
            base.time_origin() + std::time::Duration::from_secs_f64(animation_seconds.max(0.0));
        base.set_frame_time(frame_time);
        // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — only a rendering update re-resolves hover, so this never does.
        base.resolve_at_frame_time();
        passes += 1;
        if !base.has_changes() {
            break;
        }
    }
    passes
}

pub(crate) struct ScenePainter {
    rasterizer: paint::Rasterizer,
    last_frame: Option<FrameId>,
    last_doc_id: Option<u32>,
    paint_seq: u64,
}

#[derive(Clone, Copy)]
pub(crate) struct PaintTarget {
    pub(crate) frame: FrameId,
    pub(crate) doc_id: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) scale: f64,
    pub(crate) omit_background: bool,
}

impl ScenePainter {
    pub(crate) fn new() -> Self {
        Self {
            rasterizer: paint::Rasterizer::new(),
            last_frame: None,
            last_doc_id: None,
            paint_seq: 0,
        }
    }

    pub(crate) fn paint_seq(&self) -> u64 {
        self.paint_seq
    }

    pub(crate) fn pixels(&self) -> &[u8] {
        self.rasterizer.pixels()
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    pub(crate) fn paint_incremental(
        &mut self,
        target: PaintTarget,
        base: &mut layout::DocMut<'_>,
        sub_documents: Option<&dyn paint::ExternalSubDocumentProvider>,
    ) -> Result<paint::RasterOutput, RenderError> {
        check_dims(target.width, target.height)?;
        if self.last_frame != Some(target.frame) || self.last_doc_id != Some(target.doc_id) {
            self.rasterizer.invalidate();
            self.last_frame = Some(target.frame);
            self.last_doc_id = Some(target.doc_id);
        }
        let visual_zoom = target.scale / base.viewport().scale_f64();
        let mut scene = paint::Scene::new();
        paint::paint_scene_with_sub_documents(
            &mut scene,
            base.as_ref(),
            paint::PaintViewport {
                visual_zoom,
                width: target.width,
                height: target.height,
                x_offset: 0,
                y_offset: 0,
            },
            sub_documents,
        );
        let scroll = base.as_ref().viewport_scroll();
        let scroll_px = (
            (scroll.x * target.scale).round(),
            (scroll.y * target.scale).round(),
        );
        self.paint_seq = self.paint_seq.wrapping_add(1);
        Ok(self.rasterizer.rasterize(
            scene,
            target.width,
            target.height,
            target.omit_background,
            scroll_px,
        ))
    }

    pub(crate) fn copy_image(&self) -> RgbaImage {
        RgbaImage {
            width: self.rasterizer.width(),
            height: self.rasterizer.height(),
            data: self.rasterizer.pixels().to_vec(),
        }
    }

    pub(crate) fn copy_delta(&self, output: &paint::RasterOutput) -> FrameDelta {
        let patches = output
            .dirty_rects
            .iter()
            .map(|&rect| RgbaPatch {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                data: self.rasterizer.copy_rect(rect),
            })
            .collect();
        FrameDelta {
            width: output.width,
            height: output.height,
            full_frame: output.full_frame,
            scroll_dx: output.scroll_dx,
            scroll_dy: output.scroll_dy,
            patches,
        }
    }
}

fn check_dims(width: u32, height: u32) -> Result<(), RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidViewport);
    }
    if width > MAX_VIEWPORT_SIDE || height > MAX_VIEWPORT_SIDE {
        return Err(RenderError::TooLarge);
    }
    Ok(())
}
