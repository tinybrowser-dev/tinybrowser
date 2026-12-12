use std::collections::VecDeque;
use std::time::UNIX_EPOCH;

use crate::protocol::{FrameId, ScreencastFrame, ScreencastMetadata, ScreencastOptions, TabError};

use super::Engine;

// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — everything a paint reads: the tree geometry (style, layout, scroll, animation, decoded images) and the canvas bitmaps, which change without a style or layout pass.
#[derive(Clone, Copy, PartialEq, Eq)]
struct PaintGeneration {
    geometry: u64,
    canvas: u64,
}

pub(crate) struct Screencast {
    options: ScreencastOptions,
    session_id: u64,
    frame_counter: u64,
    first_frame: bool,
    awaiting_ack: bool,
    painted: Option<PaintGeneration>,
    last_pixels: Option<crate::RgbaImage>,
    frames: VecDeque<ScreencastFrame>,
}

impl Screencast {
    fn new(options: ScreencastOptions) -> Self {
        Self {
            options,
            session_id: options.session_id,
            frame_counter: 0,
            first_frame: true,
            awaiting_ack: false,
            painted: None,
            last_pixels: None,
            frames: VecDeque::new(),
        }
    }
}

impl Engine {
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    pub fn start_screencast(&mut self, options: &ScreencastOptions) -> Result<(), TabError> {
        if self.screencast.is_some() {
            return Err(TabError::Render {
                message: "screencast is already active".into(),
            });
        }
        self.screencast = Some(Screencast::new(*options));
        self.paint_screencast_frame();
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    pub fn stop_screencast(&mut self) {
        self.screencast = None;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    pub fn screencast_frame_ack(&mut self, session_id: u64) {
        let Some(state) = self.screencast.as_mut() else {
            return;
        };
        if state.session_id != session_id || !state.awaiting_ack {
            return;
        }
        state.awaiting_ack = false;
        if !self.screencast_needs_paint() {
            return;
        }
        self.paint_screencast_frame();
    }

    pub fn take_screencast_frames(&mut self) -> Vec<ScreencastFrame> {
        self.screencast
            .as_mut()
            .map_or_else(Vec::new, |state| state.frames.drain(..).collect())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — a static page paints nothing, so the frame loop and the screencast both idle until the paint generation advances.
    pub(crate) fn screencast_needs_paint(&self) -> bool {
        let Some(state) = self.screencast.as_ref() else {
            return false;
        };
        if state.awaiting_ack {
            return false;
        }
        self.paint_generation() != state.painted
    }

    fn paint_generation(&self) -> Option<PaintGeneration> {
        let document = self.frames.get(&FrameId::MAIN)?;
        let world = document.world();
        let world = world.borrow();
        let parsed = world.main_document()?;
        Some(PaintGeneration {
            geometry: parsed.document.base.tree().geometry_generation(),
            canvas: world.canvas_generation(),
        })
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "update the rendering" is the only place a frame is produced, so damage that arrives while a frame is unacknowledged is coalesced into the single paint the acknowledgement allows.
    pub(crate) fn screencast_after_rendering_update(&mut self) {
        if !self.screencast_needs_paint() {
            return;
        }
        self.paint_screencast_frame();
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck — Chromium drops a frame whose encode failed, keeps the screencast active, and sends the next frame when new damage arrives (page_handler.cc: ScreencastFrameEncoded decrements frames_in_flight_ and returns).
    fn paint_screencast_frame(&mut self) {
        if let Err(error) = self.try_paint_screencast_frame() {
            logging::warn!(target: "renderer::screencast", "screencast frame failed: {error}");
            let painted = self.paint_generation();
            if let Some(state) = self.screencast.as_mut() {
                state.awaiting_ack = false;
                if painted.is_some() {
                    state.painted = painted;
                }
            }
        }
    }

    fn try_paint_screencast_frame(&mut self) -> Result<(), TabError> {
        let Some(state) = self.screencast.as_ref() else {
            return Ok(());
        };
        let options = state.options;
        let session_id = state.session_id;
        let Some(document) = self.frames.get(&FrameId::MAIN) else {
            return Err(TabError::RendererUnavailable {
                message: "no document to paint".into(),
            });
        };
        let viewport = document.viewport;
        let request = crate::ScreenshotRequest {
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            clip: None,
            format: options.format.into(),
            omit_background: false,
        };
        let image = self.paint_frame(FrameId::MAIN, &request)?;
        let painted = self.paint_generation();
        let (scroll_offset_x, scroll_offset_y) =
            self.frames
                .get(&FrameId::MAIN)
                .map_or((0.0, 0.0), |document| {
                    let world = document.world();
                    let world = world.borrow();
                    world.main_document().map_or((0.0, 0.0), |parsed| {
                        let offset = parsed.document.base.viewport_scroll();
                        (offset.x, offset.y)
                    })
                });
        let image = crate::render::scale_to_fit(image, options.max_width, options.max_height)
            .map_err(|error| TabError::Render {
                message: error.to_string(),
            })?;
        let Some(state) = self.screencast.as_mut() else {
            return Ok(());
        };
        if let Some(painted) = painted {
            state.painted = Some(painted);
        }
        if state.last_pixels.as_ref() == Some(&image) {
            return Ok(());
        }
        let first_frame = std::mem::take(&mut state.first_frame);
        state.frame_counter = state.frame_counter.saturating_add(1);
        if !first_frame && state.frame_counter % u64::from(options.every_nth_frame.get()) != 0 {
            return Ok(());
        }
        let data =
            crate::render::encode_screenshot(&image, options.format.into()).map_err(|error| {
                TabError::Render {
                    message: error.to_string(),
                }
            })?;
        let timestamp = self
            .runtime
            .clock
            .now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64());
        state.last_pixels = Some(image);
        state.frames.push_back(ScreencastFrame {
            session_id,
            data,
            metadata: ScreencastMetadata {
                offset_top: 0.0,
                page_scale_factor: 1.0,
                device_width: f64::from(viewport.width),
                device_height: f64::from(viewport.height),
                scroll_offset_x,
                scroll_offset_y,
                timestamp,
            },
        });
        state.awaiting_ack = true;
        Ok(())
    }
}
