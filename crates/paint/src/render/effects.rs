use std::sync::Arc;

use crate::scene::PaintScene;
use kurbo::{Affine, Rect, Shape, Size, Vec2};
use layout::node::{Node, TextLayout};
use layout::{FragmentId, InlineFragment, NodeId, StyledNodeExt};
use peniko::BlendMode;
use servo_style::computed_values::isolation::T as Isolation;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::{OutlineStyle, ViewTransitionName};
use servo_style::values::specified::box_::WillChangeBits;
use taffy::Layout;

use super::{DocumentPainter, ElementCx, UNCUT};
use crate::blend::convert_blend_mode;
use crate::filters::convert_filters;
use crate::layers::LayerEffects;

fn outset(rect: Rect, by: Vec2, spread: f64) -> Rect {
    (rect + by).inflate(spread.max(0.0), spread.max(0.0))
}

impl DocumentPainter<'_, '_> {
    pub(super) fn viewport_rect(&self) -> Rect {
        Rect::new(
            self.initial_x,
            self.initial_y,
            self.initial_x + f64::from(self.width),
            self.initial_y + f64::from(self.height),
        )
    }

    // https://drafts.csswg.org/css-overflow-3/#ink-overflow
    pub(super) fn box_ink(&self, style: &ComputedValues, border_box: Rect) -> Rect {
        let effects = style.get_effects();
        let mut ink = border_box;
        for shadow in effects.box_shadow.0.iter().filter(|shadow| !shadow.inset) {
            let base = &shadow.base;
            let by = Vec2::new(
                f64::from(base.horizontal.px()),
                f64::from(base.vertical.px()),
            );
            let reach = f64::from(shadow.spread.px()) + f64::from(base.blur.px()) * 1.5;
            ink = ink.union(outset(border_box, by * self.scale, reach * self.scale));
        }
        let outline = style.get_outline();
        if matches!(outline.outline_style, OutlineStyle::BorderStyle(line) if !line.none_or_hidden())
        {
            let reach = outline.outline_width.0.to_f64_px() + outline.outline_offset.to_f64_px();
            ink = ink.union(outset(border_box, Vec2::ZERO, reach * self.scale));
        }
        ink
    }

    fn text_reach(&self, style: &ComputedValues) -> f64 {
        let shadows = style
            .get_inherited_text()
            .text_shadow
            .0
            .iter()
            .map(|shadow| {
                let offset = shadow.horizontal.px().abs().max(shadow.vertical.px().abs());
                f64::from(offset) + f64::from(shadow.blur.px()) * 1.5
            })
            .fold(0.0, f64::max);
        (f64::from(style.get_font().font_size.used_size().px()) + shadows) * self.scale
    }

    // https://drafts.csswg.org/css-overflow-3/#ink-overflow
    pub(super) fn ink_overflow(&self, frag_id: FragmentId) -> Rect {
        let fragments = self.dom.fragment_tree();
        let frag = fragments.get(frag_id);
        let size = frag.final_layout.size;
        let border_box = Rect::from_origin_size(
            (0.0, 0.0),
            Size::new(f64::from(size.width), f64::from(size.height)) * self.scale,
        );
        let Some(style) = frag.style.as_deref() else {
            return border_box;
        };
        let own = self.box_ink(style, border_box);

        let mut contents = frag.scrollable_overflow.union(border_box);
        let layout = self.dom.as_ref().layout();
        if frag.is_inline_root
            && let Some(text) = layout.inline_layout_data(frag.node_id)
        {
            let reach = text
                .inline_elements()
                .filter_map(|node_id| self.dom.primary_styles(node_id))
                .map(|style| self.text_reach(&style))
                .fold(self.text_reach(style), f64::max);
            let box_layout = &frag.final_layout;
            let lines = box_layout.scrollable_overflow_rect;
            let border = box_layout.border;
            let line_ink = Rect::new(
                f64::from(lines.left() + border.left),
                f64::from(lines.top() + border.top),
                f64::from(lines.right() + border.left),
                f64::from(lines.bottom() + border.top),
            )
            .scale_from_origin(self.scale);
            contents = contents.union(line_ink).inflate(reach, reach);
        }
        let origin = self.fragment_scrolled_transform(frag, Affine::IDENTITY);
        for child in fragments.paint_children(frag) {
            let transform = self.paint_child_transform(child, origin);
            contents = contents.union(self.ink_in_parent(child.fragment_id, transform));
        }
        for child in fragments
            .neg_z_hoisted(frag)
            .iter()
            .chain(fragments.pos_z_hoisted(frag))
        {
            let transform = self.hoisted_transform(child.position, origin);
            contents = contents.union(self.ink_in_parent(child.fragment_id, transform));
        }
        if frag.overflow_clip.clips() {
            let cx = self.element_cx(
                &self.dom.tree()[frag.node_id],
                Some(frag),
                frag.final_layout,
                UNCUT,
                Affine::IDENTITY,
            );
            contents = contents.intersect(
                cx.overflow_clip_shape(frag.overflow_clip)
                    .bounding_box()
                    .union(border_box),
            );
        }
        own.union(contents)
    }

    fn ink_in_parent(&self, frag_id: FragmentId, parent: Affine) -> Rect {
        let frag = self.dom.fragment_tree().get(frag_id);
        let mut ink = self.ink_overflow(frag_id);
        if let Some(filter) = frag.style.as_deref().and_then(|style| {
            convert_filters(
                self.dom,
                &style.get_effects().filter.0,
                ink,
                self.scale,
                false,
            )
        }) {
            ink = expanded(ink, filter.expansion_rect());
        }
        self.fragment_transform(frag, parent)
            .transform_rect_bbox(ink)
    }
}

fn expanded(rect: Rect, by: Rect) -> Rect {
    Rect::new(
        rect.x0 + by.x0,
        rect.y0 + by.y0,
        rect.x1 + by.x1,
        rect.y1 + by.y1,
    )
}

// https://drafts.fxtf.org/filter-effects-2/#BackdropRoot
// https://drafts.csswg.org/css-view-transitions-1/#view-transition-name-prop
fn establishes_backdrop_root(style: &ComputedValues) -> bool {
    let wc = style.get_box().will_change.bits;
    let will_change_backdrop_root = wc.contains(WillChangeBits::BACKDROP_ROOT)
        || (wc.contains(WillChangeBits::STACKING_CONTEXT_UNCONDITIONAL)
            && !wc.contains(WillChangeBits::POSITION));
    style.get_box().isolation == Isolation::Isolate
        || will_change_backdrop_root
        || style.get_ui().view_transition_name != ViewTransitionName::none()
}

impl<'dom, 'a> ElementCx<'dom, 'a> {
    // https://drafts.fxtf.org/filter-effects-1/#placement
    // https://drafts.csswg.org/css-color-4/#transparency
    pub(super) fn with_group_effects<S: PaintScene>(
        &mut self,
        scene: &mut S,
        ink: impl FnOnce(&Self) -> Rect,
        paint: impl FnOnce(&mut Self, &mut S),
    ) {
        let context = self.context;
        let layers = &context.layer_manager;
        let style = self.style.clone();
        let effects = style.get_effects();
        let transform = self.transform;

        let is_root = context.root_element_id == Some(self.node.id);
        let has_backdrop_filter = !is_root && !effects.backdrop_filter.0.is_empty();
        let blend = convert_blend_mode(effects.mix_blend_mode);
        let isolate = establishes_backdrop_root(&style);
        let blend_layer_pushed = layers.maybe_push_layer(
            scene,
            isolate || blend != BlendMode::default(),
            LayerEffects {
                blend_mode: blend,
                opacity: if isolate { super::ALMOST_OPAQUE } else { 1.0 },
                filter: None,
                backdrop_filter: None,
            },
            Affine::IDENTITY,
            &context.viewport_rect(),
        );

        let clip_path = self.clip_path_shape();
        let clip_path_pushed = layers.maybe_push_layer(
            scene,
            clip_path.is_some(),
            LayerEffects::opacity(super::ALMOST_OPAQUE),
            transform,
            &clip_path.unwrap_or_default(),
        );
        let mask_pushed = self.maybe_push_css_mask_layer(scene);

        // https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty — backdrop-filter has no effect on the root element and otherwise clips the backdrop root image to the element's border box.
        let (effects_pushed, backdrop_pushed) =
            self.push_filter_and_backdrop_layers(scene, has_backdrop_filter, ink);

        paint(self, scene);
        self.transform = transform;

        if backdrop_pushed {
            scene.pop_layer();
        }
        if effects_pushed {
            scene.pop_layer();
        }
        self.maybe_pop_css_mask_layer(scene, mask_pushed);
        if clip_path_pushed {
            scene.pop_layer();
        }
        if blend_layer_pushed {
            scene.pop_layer();
        }
    }

    fn push_filter_and_backdrop_layers<S: PaintScene>(
        &self,
        scene: &mut S,
        has_backdrop_filter: bool,
        ink: impl FnOnce(&Self) -> Rect,
    ) -> (bool, bool) {
        let context = self.context;
        let layers = &context.layer_manager;
        let effects = self.style.get_effects();
        let has_filter = !effects.filter.0.is_empty() || has_backdrop_filter;
        if effects.opacity >= 1.0 && !has_filter {
            return (false, false);
        }
        let ink = ink(self).expand();
        let filter = convert_filters(context.dom, &effects.filter.0, ink, context.scale, false)
            .map(Arc::new);
        let backdrop_filter = if has_backdrop_filter {
            convert_filters(
                context.dom,
                &effects.backdrop_filter.0,
                self.frame.border_box,
                context.scale,
                true,
            )
            .map(Arc::new)
        } else {
            None
        };
        let region = filter
            .as_ref()
            .map_or(ink, |filter| expanded(ink, filter.expansion_rect()));
        let effects_pushed = layers.maybe_push_layer(
            scene,
            effects.opacity < 1.0 || filter.is_some(),
            LayerEffects {
                blend_mode: BlendMode::default(),
                opacity: effects.opacity,
                filter,
                backdrop_filter: None,
            },
            self.transform,
            &region,
        );
        let backdrop_pushed = if backdrop_filter.is_some() {
            layers.maybe_push_layer(
                scene,
                true,
                LayerEffects {
                    blend_mode: BlendMode::default(),
                    opacity: super::ALMOST_OPAQUE,
                    filter: None,
                    backdrop_filter,
                },
                self.transform,
                &self.frame.border_box_shape(),
            )
        } else {
            layers.maybe_push_layer(
                scene,
                has_backdrop_filter,
                LayerEffects::opacity(super::ALMOST_OPAQUE),
                Affine::IDENTITY,
                &context.viewport_rect(),
            )
        };
        (effects_pushed, backdrop_pushed)
    }

    // https://drafts.csswg.org/css2/#propdef-z-index
    pub(super) fn inline_groups(&self) -> Vec<NodeId> {
        let dom = self.context.dom;
        dom.as_ref()
            .layout()
            .inline_layout_data(self.node.id)
            .into_iter()
            .flat_map(TextLayout::inline_elements)
            .filter(|&node_id| {
                dom.tree()[node_id].applies_atomic_paint_effect(dom.as_ref().styles())
            })
            .collect()
    }

    pub(super) fn inline_group_cx(
        &self,
        group: &'dom Node,
        origin: kurbo::Point,
    ) -> Option<ElementCx<'dom, 'a>> {
        let fragments = self
            .context
            .dom
            .inline_fragments_in(self.node.id, |node_id| node_id == group.id);
        let (first, rest) = fragments.split_first()?;
        let InlineFragment {
            border_box, edges, ..
        } = *first;
        let widest = |a: taffy::Rect<f32>, b: taffy::Rect<f32>| taffy::Rect {
            left: a.left.max(b.left),
            right: a.right.max(b.right),
            top: a.top.max(b.top),
            bottom: a.bottom.max(b.bottom),
        };
        let (bounds, edges) = rest
            .iter()
            .fold((border_box, edges), |(bounds, sum), next| {
                (
                    taffy::Rect {
                        left: bounds.left.min(next.border_box.left),
                        top: bounds.top.min(next.border_box.top),
                        right: bounds.right.max(next.border_box.right),
                        bottom: bounds.bottom.max(next.border_box.bottom),
                    },
                    layout::node::BoxEdges {
                        margin: widest(sum.margin, next.edges.margin),
                        border: widest(sum.border, next.edges.border),
                        padding: widest(sum.padding, next.edges.padding),
                    },
                )
            });
        let group_box = self.snapped_inline_rect(origin, bounds);
        Some(self.context.element_cx(
            group,
            None,
            self.inline_box_layout(group_box, edges),
            UNCUT,
            self.transform * Affine::translate(group_box.origin().to_vec2()),
        ))
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub(super) fn inline_box_layout(&self, rect: Rect, edges: layout::node::BoxEdges) -> Layout {
        Layout {
            size: taffy::Size {
                width: (rect.width() / self.scale) as f32,
                height: (rect.height() / self.scale) as f32,
            },
            border: edges.border,
            padding: edges.padding,
            margin: edges.margin,
            ..Layout::default()
        }
    }

    pub(super) fn snapped_inline_rect(&self, origin: kurbo::Point, rect: taffy::Rect<f32>) -> Rect {
        let snap = |origin: f64, side: f32| ((origin + f64::from(side)) * self.scale).round();
        Rect::new(
            snap(origin.x, rect.left),
            snap(origin.y, rect.top),
            snap(origin.x, rect.right),
            snap(origin.y, rect.bottom),
        )
    }
}
