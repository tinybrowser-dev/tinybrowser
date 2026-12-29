use crate::scene::{Filter, PaintScene};
use kurbo::{Affine, Shape};
use peniko::{BlendMode, Fill};
use std::{cell::Cell, sync::Arc};

const LAYER_LIMIT: u32 = 1024;

#[derive(Default)]
pub(crate) struct LayerManager {
    layers_used: Cell<u32>,
}

pub(crate) struct LayerEffects {
    pub(crate) blend_mode: BlendMode,
    pub(crate) opacity: f32,
    pub(crate) filter: Option<Arc<Filter>>,
    pub(crate) backdrop_filter: Option<Arc<Filter>>,
}

impl LayerEffects {
    pub(crate) fn clip_only() -> Self {
        Self::opacity(1.0)
    }

    pub(crate) fn opacity(opacity: f32) -> Self {
        Self {
            blend_mode: BlendMode::default(),
            opacity,
            filter: None,
            backdrop_filter: None,
        }
    }
}

impl LayerManager {
    pub(crate) fn maybe_with_layer<S: PaintScene, F: FnOnce(&mut S)>(
        &self,
        scene: &mut S,
        condition: bool,
        effects: LayerEffects,
        transform: Affine,
        shape: &impl Shape,
        paint_layer: F,
    ) {
        let layer_used = self.maybe_push_layer(scene, condition, effects, transform, shape);
        paint_layer(scene);
        if layer_used {
            scene.pop_layer();
        }
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    pub(crate) fn maybe_push_layer(
        &self,
        scene: &mut impl PaintScene,
        condition: bool,
        effects: LayerEffects,
        transform: Affine,
        shape: &impl Shape,
    ) -> bool {
        if !condition {
            return false;
        }
        let layers_available = self.layers_used.get() <= LAYER_LIMIT;
        if !layers_available {
            return false;
        }

        let LayerEffects {
            blend_mode,
            opacity,
            filter,
            backdrop_filter,
        } = effects;
        if blend_mode == BlendMode::default()
            && opacity == 1.0
            && filter.is_none()
            && backdrop_filter.is_none()
        {
            scene.push_clip_layer(Fill::NonZero, transform, shape);
        } else {
            scene.push_layer(
                Fill::NonZero,
                blend_mode,
                opacity,
                transform,
                shape,
                filter,
                backdrop_filter,
            );
        }

        self.layers_used.update(|x| x + 1);

        true
    }
}
