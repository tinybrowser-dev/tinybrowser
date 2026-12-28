use layout::{LayoutNodeExt, StyledNodeExt};
mod background;
mod border;
mod box_shadow;
mod clip_path;
mod form_controls;
mod mask;

use layout::CopyStyleGetters;
use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::Arc;

use super::kurbo_css::CssBox;
use crate::blend::convert_blend_mode;
use crate::color::{Color, ToColorColor};
use crate::filters::convert_filters;
use crate::kurbo_css::NonUniformRoundedRectRadii;
use crate::layers::{LayerEffects, LayerManager};
use crate::sizing::compute_object_fit;
use crate::text::{DrawTextContext, LineTransforms, TextPaintOptions};
use anyrender::{AntiAliasing, PaintScene};
use layout::node::{
    ListItemLayout, ListItemLayoutPosition, Marker, NodeData, RasterImageData, TextInputData,
};
use layout::{
    DocRef, ElementData, Fragment, FragmentHoistedChild, FragmentId, HighlightColors, Highlights,
    InlineFragment, Node, NodeId, OverflowClip, local_name,
};

use servo_style::values::computed::{BorderCornerRadius, ColorOrAuto, OutlineStyle};
use servo_style::{
    properties::{
        ComputedValues, generated::longhands::visibility::computed_value::T as StyloVisibility,
        style_structs::Font,
    },
    values::{
        computed::CSSPixelLength,
        generics::{box_::OverflowClipMarginBox, image::GenericImage},
        specified::box_::DisplayOutside,
        specified::image::ImageRendering,
    },
};

use kurbo::{self, Affine, BezPath, Insets, Point, Rect, Shape, Size, Vec2};
use peniko::{self, BlendMode, Fill, ImageData, ImageSampler};
use servo_style::computed_values::direction::T as Direction;
use servo_style::computed_values::isolation::T as Isolation;
use taffy::Layout;

pub(super) const ALMOST_OPAQUE: f32 = 1.0 - f32::EPSILON;

#[derive(Clone, Copy)]
pub(crate) struct PhysicalTracks<'a> {
    positions: &'a [taffy::Line<f32>],
    reversed: bool,
}

impl<'a> PhysicalTracks<'a> {
    pub(crate) fn from_tracks<S: taffy::CheapCloneStr>(
        tracks: &'a taffy::DetailedGridTracksInfo<S>,
    ) -> Self {
        let positions = tracks.positions.as_slice();
        let reversed = positions
            .first()
            .zip(positions.last())
            .is_some_and(|(first, last)| first.start > last.start);
        Self {
            positions,
            reversed,
        }
    }

    fn get(self, index: usize) -> taffy::Line<f32> {
        if self.reversed {
            self.positions[self.positions.len() - 1 - index]
        } else {
            self.positions[index]
        }
    }

    pub(crate) fn iter(self) -> impl ExactSizeIterator<Item = taffy::Line<f32>> + 'a {
        (0..self.positions.len()).map(move |index| self.get(index))
    }

    pub(crate) fn origin(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(0).start
        }
    }

    pub(crate) fn span(self) -> f32 {
        if self.positions.is_empty() {
            0.0
        } else {
            self.get(self.positions.len() - 1).end - self.get(0).start
        }
    }
}

pub struct DocumentPainter<'dom, 'a> {
    pub(crate) dom: DocRef<'dom>,
    pub(crate) scale: f64,
    pub(crate) visual_zoom: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) initial_x: f64,
    pub(crate) initial_y: f64,
    pub(crate) root_element_id: Option<NodeId>,
    // https://drafts.csswg.org/css-backgrounds-3/#body-background
    pub(crate) canvas_background_node_id: Option<NodeId>,
    pub(crate) layer_manager: LayerManager,
    pub(crate) draw_text_context: RefCell<DrawTextContext>,
    pub(crate) highlights: Cow<'dom, Highlights>,
    pub(crate) external_sub_documents: Option<&'a dyn crate::ExternalSubDocumentProvider>,
}

impl<'dom, 'a> DocumentPainter<'dom, 'a> {
    pub fn new(
        dom: DocRef<'dom>,
        visual_zoom: f64,
        width: u32,
        height: u32,
        initial_x: f64,
        initial_y: f64,
    ) -> Self {
        let scale = dom.viewport().scale_f64();
        let highlights = match dom.doc.highlights() {
            Some(highlights) => Cow::Borrowed(highlights),
            None => Cow::Owned(Highlights::default()),
        };

        let layer_manager = LayerManager::default();
        let root_element_id = dom.try_root_element().map(|el| el.id);
        let canvas_background_node_id =
            canvas_background_node(dom, root_element_id).map(|node| node.id);

        Self {
            dom,
            scale,
            visual_zoom,
            width,
            height,
            initial_x,
            initial_y,
            root_element_id,
            canvas_background_node_id,
            layer_manager,
            draw_text_context: RefCell::new(DrawTextContext::default()),
            highlights,
            external_sub_documents: None,
        }
    }

    pub fn with_external_sub_documents(
        mut self,
        external_sub_documents: Option<&'a dyn crate::ExternalSubDocumentProvider>,
    ) -> Self {
        self.external_sub_documents = external_sub_documents;
        self
    }

    fn canvas_background_node(&self) -> Option<&'dom Node> {
        canvas_background_node(self.dom, self.root_element_id)
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    pub fn paint_scene(&self, scene: &mut impl PaintScene) {
        if self.dom.has_pending_critical_resources() {
            return;
        }

        let viewport_scroll = self.dom.as_ref().viewport_scroll();

        let fragments = self.dom.fragment_tree();
        let Some(root_frag_id) = fragments.root() else {
            return;
        };
        let root_frag = fragments.get(root_frag_id);
        let bg_width =
            f64::from(self.width).max(f64::from(root_frag.final_layout.size.width) * self.scale);
        let bg_height =
            f64::from(self.height).max(f64::from(root_frag.final_layout.size.height) * self.scale);

        // https://drafts.csswg.org/css-backgrounds-3/#body-background
        if let Some(node) = self.canvas_background_node() {
            // https://drafts.csswg.org/css-backgrounds-3/#background-painting-area
            let mut cx = self.element_cx(
                node,
                None,
                root_frag.final_layout,
                UNCUT,
                Affine::translate(Vec2 {
                    x: self.initial_x,
                    y: self.initial_y,
                }),
            );
            cx.canvas_background_paint_area = Some(Rect::new(0.0, 0.0, bg_width, bg_height));
            cx.draw_background(scene);
        }

        let viewport_clip_rect = Rect::new(0.0, 0.0, f64::from(self.width), f64::from(self.height));

        let viewport_scroll = paint_scroll_offset(viewport_scroll);
        let root_transform = if self.visual_zoom == 1.0 {
            Affine::translate(Vec2 {
                x: self.initial_x - (viewport_scroll.x * self.scale),
                y: self.initial_y - (viewport_scroll.y * self.scale),
            })
        } else {
            Affine::translate(Vec2::new(self.initial_x, self.initial_y))
                * Affine::scale(self.visual_zoom)
                * Affine::translate(Vec2 {
                    x: -(viewport_scroll.x * self.scale),
                    y: -(viewport_scroll.y * self.scale),
                })
        };

        self.render_fragment(scene, root_frag_id, root_transform, viewport_clip_rect);
    }

    fn fragment_transform(&self, frag: &Fragment, parent: Affine) -> Affine {
        let location = frag.final_layout.location;
        parent
            * Affine::translate(
                Vec2::new(f64::from(location.x), f64::from(location.y)) * self.scale,
            )
            * frag.transform.unwrap_or_default()
    }

    fn fragment_scrolled_transform(&self, frag: &Fragment, transform: Affine) -> Affine {
        let scroll = paint_scroll_offset(frag.scroll_offset);
        transform.pre_translate(Vec2 {
            x: -scroll.x * self.scale,
            y: -scroll.y * self.scale,
        })
    }

    fn node_transform(&self, node_id: NodeId, parent: Affine) -> Affine {
        let layout = self.dom.as_ref().layout();
        let location = layout.painted_location(node_id);
        parent
            * Affine::translate(
                Vec2::new(f64::from(location.x), f64::from(location.y)) * self.scale,
            )
            * layout.transform(node_id).copied().unwrap_or_default()
    }

    fn scrolled_transform(&self, node_id: NodeId, transform: Affine) -> Affine {
        let scroll = paint_scroll_offset(self.dom.as_ref().layout().scroll_offset(node_id));
        transform.pre_translate(Vec2 {
            x: -scroll.x * self.scale,
            y: -scroll.y * self.scale,
        })
    }

    pub(crate) fn draw_svg_image(
        &self,
        scene: &mut impl PaintScene,
        tree: &anyrender_svg::usvg::Tree,
        transform: Affine,
    ) {
        self.layer_manager.maybe_with_layer(
            scene,
            true,
            LayerEffects::opacity(1.0 - f32::EPSILON),
            Affine::IDENTITY,
            &Rect::new(
                self.initial_x,
                self.initial_y,
                self.initial_x + f64::from(self.width),
                self.initial_y + f64::from(self.height),
            ),
            |scene| anyrender_svg::render_svg_tree(scene, tree, transform),
        );
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn draw_inline_text_mask(
        &self,
        scene: &mut impl PaintScene,
        node_id: NodeId,
        mask: InlineTextMask<'_>,
    ) {
        let InlineTextMask {
            root,
            root_transform,
            lines,
        } = mask;
        let dom = self.dom.as_ref();
        let layout_table = dom.layout();
        let Some(text) = layout_table.inline_layout_data(root.id) else {
            return;
        };
        crate::text::stroke_inline_layout(
            scene,
            text,
            self.dom,
            lines,
            TextPaintOptions {
                scale: self.scale,
                brush_override: Some(Color::BLACK),
                hint: self.visual_zoom == 1.0,
                within: Some(node_id),
            },
            root.id,
            &mut self.draw_text_context.borrow_mut(),
        );
        for &child_id in layout_table.layout_children(root.id).into_iter().flatten() {
            if self.dom.is_inclusive_descendant(child_id, node_id) {
                self.draw_text_mask(
                    scene,
                    child_id,
                    self.node_transform(child_id, root_transform),
                    false,
                );
            }
        }
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn draw_text_mask(
        &self,
        scene: &mut impl PaintScene,
        node_id: NodeId,
        transform: Affine,
        root: bool,
    ) {
        let node = &self.dom.tree()[node_id];
        let Some(styles) = self.dom.as_ref().primary_styles(node_id) else {
            return;
        };
        if styles.clone_display().outside() == DisplayOutside::None
            || (!root && node.is_out_of_flow(self.dom.as_ref().styles()))
            || node.element_data().is_none()
        {
            return;
        }
        let layout_table = self.dom.as_ref().layout();
        let cx = self.element_cx(
            node,
            None,
            *layout_table.final_layout(node_id),
            UNCUT,
            transform,
        );
        let overflow_clip = self.dom.overflow_clip(node_id);
        let clip = cx.overflow_clip_shape(overflow_clip);
        let pushed = self.layer_manager.maybe_push_layer(
            scene,
            overflow_clip.clips(),
            LayerEffects::clip_only(),
            transform,
            &clip,
        );
        let transform = self.scrolled_transform(node_id, transform);
        if node.flags.is_inline_root()
            && let Some(layout) = layout_table.inline_layout_data(node_id)
        {
            let layout_box = layout_table.final_layout(node_id);
            let x = f64::from(layout_box.padding.left + layout_box.border.left);
            let y = f64::from(layout_box.padding.top + layout_box.border.top);
            let content_box = transform * Affine::translate((x * self.scale, y * self.scale));
            crate::text::stroke_inline_layout(
                scene,
                layout,
                self.dom,
                LineTransforms::of_inline_root(node, layout_table, layout, content_box, self.scale),
                TextPaintOptions {
                    scale: self.scale,
                    brush_override: Some(Color::BLACK),
                    hint: self.visual_zoom == 1.0,
                    within: None,
                },
                node.id,
                &mut self.draw_text_context.borrow_mut(),
            );
        }
        if let Some(children) = layout_table.layout_children(node_id) {
            for &child_id in children {
                self.draw_text_mask(
                    scene,
                    child_id,
                    self.node_transform(child_id, transform),
                    false,
                );
            }
        }
        if pushed {
            scene.pop_layer();
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
    fn render_fragment(
        &self,
        scene: &mut impl PaintScene,
        frag_id: FragmentId,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let frag = self.dom.fragment_tree().get(frag_id);
        let node_id = frag.node_id;
        let node = &self.dom.tree()[node_id];
        if !matches!(
            node.data,
            NodeData::Element(_) | NodeData::AnonymousBlock(_)
        ) {
            return;
        }

        let Some(styles) = frag.style.as_deref() else {
            return;
        };

        if styles.clone_display().outside() == DisplayOutside::None {
            return;
        }

        if node.data.is_element_with_tag_name(&local_name!("input"))
            && node.attr(local_name!("type")) == Some("hidden")
        {
            return;
        }

        let is_visible = styles.get_inherited_box().visibility == StyloVisibility::Visible;

        let effects = styles.get_effects();
        let opacity = effects.opacity;
        if opacity == 0.0 {
            return;
        }
        let has_opacity = opacity < 1.0;

        let should_clip = frag.overflow_clip.clips();

        let taffy::Layout {
            size,
            border,
            padding,
            ..
        } = frag.final_layout;
        let box_size = Size::new(
            f64::from(size.width) * self.scale,
            f64::from(size.height) * self.scale,
        );
        let border_box = Rect::from_origin_size(Point::ORIGIN, box_size);
        let scaled_pb = (padding + border).map(f64::from);
        let content_position = kurbo::Point {
            x: scaled_pb.left,
            y: scaled_pb.top,
        };
        let content_box_size = kurbo::Size {
            width: (f64::from(size.width) - scaled_pb.left - scaled_pb.right) * self.scale,
            height: (f64::from(size.height) - scaled_pb.top - scaled_pb.bottom) * self.scale,
        };

        let overflow = frag.scrollable_overflow;
        let transform = self.fragment_transform(frag, parent_style_transform);
        let screen_transform = Affine::translate(Vec2 {
            x: -self.initial_x,
            y: -self.initial_y,
        }) * transform;
        let screen_bbox = screen_transform.transform_rect_bbox(overflow.union(border_box));

        if screen_bbox.x1 < clip_rect.x0
            || screen_bbox.x0 > clip_rect.x1
            || screen_bbox.y1 < clip_rect.y0
            || screen_bbox.y0 > clip_rect.y1
        {
            return;
        }

        let f32_max = f64::from(f32::MAX);
        if !screen_bbox.is_finite()
            || [
                screen_bbox.x0,
                screen_bbox.y0,
                screen_bbox.x1,
                screen_bbox.y1,
            ]
            .iter()
            .any(|c| c.abs() > f32_max)
        {
            return;
        }

        let clip_area = content_box_size.width * content_box_size.height;
        let overflow_area = overflow.width() * overflow.height();
        if should_clip && clip_area < 0.01 && overflow_area < 0.01 {
            return;
        }

        let mut cx = self.element_cx(node, Some(frag), frag.final_layout, UNCUT, transform);

        let overflow_clip_shape = cx.overflow_clip_shape(frag.overflow_clip);
        let child_clip_rect = if should_clip {
            clip_rect
                .intersect(screen_transform.transform_rect_bbox(overflow_clip_shape.bounding_box()))
        } else {
            clip_rect
        };

        let clip_path_shape = cx.clip_path_shape();
        let has_clip_path = clip_path_shape.is_some();
        let default_clip = cx.frame.border_box_path();
        let mut clip_path_for_layer = clip_path_shape.unwrap_or(default_clip);
        clip_path_for_layer.apply_affine(Affine::scale(self.scale));

        let css_clip_rect = cx.css_clip_rect();
        if css_clip_rect.is_some_and(|rect| rect.is_zero_area()) {
            return;
        }
        // https://drafts.csswg.org/css-overflow-4/#valdef-continue-collapse
        let float_clip_pushed = self.layer_manager.maybe_push_layer(
            scene,
            frag.float_clip.is_some(),
            LayerEffects::clip_only(),
            parent_style_transform,
            &frag.float_clip.map_or(Rect::ZERO, |clip| {
                let reach = |edge: f32| {
                    (f64::from(edge) * self.scale).clamp(-UNCLIPPED_REACH, UNCLIPPED_REACH)
                };
                Rect::new(
                    reach(clip.left),
                    reach(clip.top),
                    reach(clip.right),
                    reach(clip.bottom),
                )
            }),
        );

        let css_clip_layer_pushed = self.layer_manager.maybe_push_layer(
            scene,
            css_clip_rect.is_some(),
            LayerEffects::clip_only(),
            cx.transform,
            &css_clip_rect.unwrap_or(Rect::ZERO),
        );

        let blend = convert_blend_mode(effects.mix_blend_mode);
        let isolate = styles.get_box().isolation == Isolation::Isolate;
        let blend_layer_pushed = self.layer_manager.maybe_push_layer(
            scene,
            isolate || blend != BlendMode::default(),
            LayerEffects {
                blend_mode: blend,
                opacity: if isolate { 1.0 - f32::EPSILON } else { 1.0 },
                filter: None,
                backdrop_filter: None,
            },
            Affine::IDENTITY,
            &Rect::new(
                self.initial_x,
                self.initial_y,
                self.initial_x + f64::from(self.width),
                self.initial_y + f64::from(self.height),
            ),
        );

        let paints_own_box = is_visible && !node.is_inline_with_only_block_children();

        if is_visible {
            cx.draw_outline(scene);
        }
        if paints_own_box {
            cx.draw_outset_box_shadow(scene);
        }

        self.layer_manager.maybe_with_layer(
            scene,
            has_clip_path,
            LayerEffects::clip_only(),
            cx.transform,
            &clip_path_for_layer,
            |scene| {
                let mask_layer_pushed = cx.maybe_push_css_mask_layer(scene);
                let unscrolled_transform = cx.transform;

                let border_box = cx.frame.border_box_path().bounding_box();
                let filter = convert_filters(&effects.filter.0, border_box).map(Arc::new);
                let backdrop_filter =
                    convert_filters(&effects.backdrop_filter.0, border_box).map(Arc::new);

                let filter_expansion_area =
                    filter.as_ref().map_or(Rect::ZERO, |f| f.expansion_rect());

                let mut effect_layer_clip = border_box;
                effect_layer_clip.x0 += filter_expansion_area.x0;
                effect_layer_clip.y0 += filter_expansion_area.y0;
                effect_layer_clip.x1 += filter_expansion_area.x1;
                effect_layer_clip.y1 += filter_expansion_area.y1;

                self.layer_manager.maybe_with_layer(
                    scene,
                    has_opacity || filter.is_some() || backdrop_filter.is_some(),
                    LayerEffects {
                        blend_mode: BlendMode::default(),
                        opacity,
                        filter,
                        backdrop_filter,
                    },
                    cx.transform,
                    &effect_layer_clip,
                    |scene| {
                        if paints_own_box {
                            // https://drafts.csswg.org/css-backgrounds-3/#body-background
                            if self.canvas_background_node_id != Some(node_id) {
                                cx.draw_background(scene);
                            }
                            cx.draw_inset_box_shadow(scene);
                        }
                        cx.draw_carried_table_row_backgrounds(scene);
                        cx.draw_table_row_backgrounds(scene);
                        cx.draw_table_borders(scene);
                        if paints_own_box {
                            cx.draw_border(scene);
                        }

                        // https://drafts.csswg.org/css-contain-2/#skips-its-contents
                        if frag.skips_contents {
                            return;
                        }

                        self.layer_manager.maybe_with_layer(
                            scene,
                            should_clip,
                            LayerEffects::clip_only(),
                            cx.transform,
                            &overflow_clip_shape,
                            |scene| {
                                cx.transform = self.fragment_scrolled_transform(frag, cx.transform);
                                if is_visible {
                                    cx.draw_image(scene);
                                    cx.draw_svg(scene);
                                    cx.draw_sub_document(scene);
                                    cx.draw_input(scene);
                                    cx.draw_replaced_highlight(scene);
                                    cx.draw_drop_down_arrow(scene);
                                    cx.draw_text_input_text(scene, content_position);
                                }
                                cx.draw_inline_layout(scene, content_position);
                                if is_visible {
                                    cx.draw_marker(scene, content_position);
                                }
                                cx.draw_children(scene, cx.transform, child_clip_rect);
                            },
                        );
                    },
                );

                cx.transform = unscrolled_transform;
                cx.maybe_pop_css_mask_layer(scene, mask_layer_pushed);
            },
        );

        if blend_layer_pushed {
            scene.pop_layer();
        }
        if css_clip_layer_pushed {
            scene.pop_layer();
        }
        if float_clip_pushed {
            scene.pop_layer();
        }
    }

    fn element_cx(
        &'dom self,
        node: &'dom Node,
        fragment: Option<&'dom Fragment>,
        layout: Layout,
        cut_sides: taffy::Rect<bool>,
        transform: Affine,
    ) -> ElementCx<'dom, 'a> {
        let style = fragment
            .and_then(|frag| frag.style.clone())
            .or_else(|| {
                self.dom
                    .as_ref()
                    .primary_styles(node.id)
                    .map(|styles| (*styles).clone())
            })
            .unwrap_or_else(|| {
                ComputedValues::initial_values_with_font_override(Font::initial_values()).to_arc()
            });

        let scale = self.scale;
        let frame = create_css_rect(&style, &layout, cut_sides, scale);
        let element = node.element_data().unwrap();

        let layout_table = self.dom.as_ref().layout();
        ElementCx {
            context: self,
            frame,
            scale,
            style,
            node,
            fragment,
            element,
            transform,
            svg: match layout_table.image_data(node.id) {
                Some(layout::node::ImageData::Svg(svg)) => Some(svg),
                _ => None,
            },
            text_input: layout_table.text_input_data(node.id),
            list_item: layout_table.list_item_data(node.id),
            canvas_background_paint_area: None,
            inline_text: None,
        }
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
fn to_image_quality(image_rendering: ImageRendering) -> peniko::ImageQuality {
    match image_rendering {
        ImageRendering::Auto => peniko::ImageQuality::Medium,
        ImageRendering::CrispEdges => peniko::ImageQuality::Low,
        ImageRendering::Pixelated => peniko::ImageQuality::Low,
    }
}

fn svg_viewport_affine(svg: &layout::node::SvgImageData, width: f32, height: f32) -> Affine {
    let t = svg.viewport_transform(width, height);
    Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from))
}

fn to_peniko_image(image: &RasterImageData, quality: peniko::ImageQuality) -> peniko::ImageBrush {
    peniko::ImageBrush {
        image: ImageData {
            data: image.data.clone(),
            format: peniko::ImageFormat::Rgba8,
            width: image.width,
            height: image.height,
            alpha_type: peniko::ImageAlphaType::Alpha,
        },
        sampler: ImageSampler {
            x_extend: peniko::Extend::Repeat,
            y_extend: peniko::Extend::Repeat,
            quality,
            alpha: 1.0,
        },
    }
}

const UNCUT: taffy::Rect<bool> = taffy::Rect {
    left: false,
    right: false,
    top: false,
    bottom: false,
};

struct ElementCx<'dom, 'a> {
    context: &'dom DocumentPainter<'dom, 'a>,
    frame: CssBox,
    style: servo_style::servo_arc::Arc<ComputedValues>,
    scale: f64,
    node: &'dom Node,
    fragment: Option<&'dom Fragment>,
    element: &'dom ElementData,
    transform: Affine,
    svg: Option<&'dom layout::node::SvgImageData>,
    text_input: Option<&'dom TextInputData>,
    list_item: Option<&'dom ListItemLayout>,
    canvas_background_paint_area: Option<Rect>,
    inline_text: Option<InlineTextMask<'dom>>,
}

#[derive(Clone, Copy)]
struct InlineTextMask<'dom> {
    root: &'dom Node,
    root_transform: Affine,
    lines: LineTransforms<'dom>,
}

// https://drafts.csswg.org/css-backgrounds-3/
fn paints_inline_box(style: &ComputedValues) -> bool {
    if style.get_inherited_box().visibility != StyloVisibility::Visible {
        return false;
    }
    let background = style.get_background();
    let border = style.get_border();
    let has_background_color = background
        .background_color
        .resolve_to_absolute(&style.clone_color())
        .as_srgb_color()
        != Color::TRANSPARENT;
    let has_border = [
        (&border.border_top_width, border.border_top_style),
        (&border.border_right_width, border.border_right_style),
        (&border.border_bottom_width, border.border_bottom_style),
        (&border.border_left_width, border.border_left_style),
    ]
    .iter()
    .any(|(width, line)| width.0.to_f64_px() > 0.0 && !line.none_or_hidden());
    has_background_color
        || has_border
        || background
            .background_image
            .0
            .iter()
            .any(|image| !matches!(image, GenericImage::None))
        || !style.get_effects().box_shadow.0.is_empty()
        || matches!(
            style.get_outline().outline_style,
            OutlineStyle::BorderStyle(outline) if !outline.none_or_hidden()
        )
}

fn convert_rect(rect: &parley::BoundingBox) -> kurbo::Rect {
    peniko::kurbo::Rect::new(rect.x0, rect.y0, rect.x1, rect.y1)
}

impl ElementCx<'_, '_> {
    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn draw_inline_layout(&self, scene: &mut impl PaintScene, pos: Point) {
        if self.node.flags.is_inline_root() {
            let layout_table = self.context.dom.as_ref().layout();
            let text_layout = layout_table
                .inline_layout_data(self.node.id)
                .unwrap_or_else(|| {
                    panic!("Tried to render node marked as inline root that does not have an inline layout: {:?}", self.node);
                });

            let subpixel_offset = text_layout.content_box_subpixel_offset;
            let content_box = self.transform
                * Affine::translate((
                    (pos.x + f64::from(subpixel_offset.x)) * self.scale,
                    (pos.y + f64::from(subpixel_offset.y)) * self.scale,
                ));
            let transforms = LineTransforms::of_inline_root(
                self.node,
                layout_table,
                text_layout,
                content_box,
                self.scale,
            );

            self.draw_inline_boxes(scene, pos, subpixel_offset, transforms);

            let mut highlights = Vec::new();
            for (range, colors) in self
                .context
                .highlights
                .text
                .get(&self.node.id)
                .into_iter()
                .flatten()
            {
                let mut path = BezPath::new();
                crate::text::text_selection_rects(
                    &text_layout.layout,
                    self.context.dom,
                    transforms,
                    range.start,
                    range.end,
                    |transform, rect| path.extend(transform * rect.to_path(0.1)),
                );
                highlights.push((path, *colors));
            }

            let mut draw_text_context = self.context.draw_text_context.borrow_mut();
            self.draw_highlighted_text(scene, &highlights, |scene, brush_override| {
                crate::text::stroke_inline_layout(
                    scene,
                    text_layout,
                    self.context.dom,
                    transforms,
                    TextPaintOptions {
                        scale: self.scale,
                        brush_override,
                        hint: self.visual_zoom == 1.0,
                        within: None,
                    },
                    self.node.id,
                    &mut draw_text_context,
                );
            });
        }
    }

    // https://drafts.csswg.org/css2/#painting-order
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn draw_inline_boxes(
        &self,
        scene: &mut impl PaintScene,
        pos: Point,
        subpixel_offset: taffy::Point<f32>,
        transforms: LineTransforms<'_>,
    ) {
        let dom = self.context.dom;
        let fragments = dom.inline_fragments_in(self.node.id, |node_id| {
            dom.primary_styles(node_id)
                .is_some_and(|style| paints_inline_box(&style))
        });
        for InlineFragment {
            node_id,
            border_box,
            edges,
            cut_sides,
        } in fragments
        {
            let snap = |origin: f64, offset: f32, side: f32| {
                ((origin + f64::from(offset) + f64::from(side)) * self.scale).round()
            };
            let rect = Rect::new(
                snap(pos.x, subpixel_offset.x, border_box.left),
                snap(pos.y, subpixel_offset.y, border_box.top),
                snap(pos.x, subpixel_offset.x, border_box.right),
                snap(pos.y, subpixel_offset.y, border_box.bottom),
            );
            let layout = Layout {
                size: taffy::Size {
                    width: (rect.width() / self.scale) as f32,
                    height: (rect.height() / self.scale) as f32,
                },
                border: edges.border,
                padding: edges.padding,
                margin: edges.margin,
                ..Layout::default()
            };
            let mut cx = self.context.element_cx(
                &dom.tree()[node_id],
                None,
                layout,
                cut_sides,
                self.transform * Affine::translate(rect.origin().to_vec2()),
            );
            cx.inline_text = Some(InlineTextMask {
                root: self.node,
                root_transform: self.transform,
                lines: transforms,
            });
            cx.draw_outset_box_shadow(scene);
            cx.draw_background(scene);
            cx.draw_inset_box_shadow(scene);
            cx.draw_border(scene);
            cx.draw_outline(scene);
        }
    }

    fn draw_highlighted_text<S: PaintScene>(
        &self,
        scene: &mut S,
        highlights: &[(BezPath, HighlightColors)],
        mut draw_text: impl FnMut(&mut S, Option<Color>),
    ) {
        for (path, colors) in highlights {
            scene.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                colors.background.as_srgb_color(),
                None,
                path,
                AntiAliasing::Enabled,
            );
        }

        let recolored = || {
            highlights
                .iter()
                .filter_map(|(path, colors)| colors.color.map(|color| (path, color)))
        };
        if recolored().next().is_none() {
            draw_text(scene, None);
            return;
        }

        let mut outside = Rect::new(
            self.context.initial_x,
            self.context.initial_y,
            self.context.initial_x + f64::from(self.context.width),
            self.context.initial_y + f64::from(self.context.height),
        )
        .to_path(0.1);
        for (path, _) in recolored() {
            outside.extend(path.iter());
        }
        scene.push_clip_layer(Fill::EvenOdd, Affine::IDENTITY, &outside);
        draw_text(scene, None);
        scene.pop_layer();
        for (path, color) in recolored() {
            scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, path);
            draw_text(scene, Some(color.as_srgb_color()));
            scene.pop_layer();
        }
    }

    fn draw_replaced_highlight(&self, scene: &mut impl PaintScene) {
        if let Some(color) = self.context.highlights.replaced.get(&self.node.id) {
            scene.fill(
                Fill::NonZero,
                self.transform,
                color.as_srgb_color(),
                None,
                &self.frame.content_box(),
                AntiAliasing::Enabled,
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#the-placeholder-attribute
    #[expect(
        clippy::cast_possible_truncation,
        clippy::float_cmp,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn draw_placeholder_text(
        &self,
        scene: &mut impl PaintScene,
        input_data: &TextInputData,
        pos: Point,
    ) {
        let content_box = self.frame.content_box();
        let Some(placeholder) = self
            .context
            .dom
            .placeholder_text(self.node.id, content_box.width() as f32)
        else {
            return;
        };

        let centering = if input_data.is_multiline {
            0.0
        } else {
            ((content_box.height() - f64::from(placeholder.layout.height())) / 2.0).max(0.0)
        };
        let subpixel_offset = input_data.content_box_subpixel_offset;
        let transform = self.transform
            * Affine::translate((
                (pos.x + f64::from(subpixel_offset.x)) * self.scale,
                (pos.y + f64::from(subpixel_offset.y)) * self.scale + centering,
            ));

        self.context.layer_manager.maybe_with_layer(
            scene,
            placeholder.opacity < 1.0,
            LayerEffects::opacity(placeholder.opacity),
            self.transform,
            &content_box,
            |scene| {
                crate::text::stroke_text(
                    scene,
                    placeholder.layout.lines(),
                    self.context.dom,
                    LineTransforms::horizontal(transform),
                    TextPaintOptions {
                        scale: self.scale,
                        brush_override: Some(placeholder.color.as_srgb_color()),
                        hint: self.visual_zoom == 1.0,
                        within: None,
                    },
                    self.node.id,
                    &mut self.context.draw_text_context.borrow_mut(),
                );
            },
        );
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn draw_text_input_text(&self, scene: &mut impl PaintScene, pos: Point) {
        if let Some(input_data) = self.text_input {
            self.draw_placeholder_text(scene, input_data, pos);

            let y_offset = self
                .node
                .text_input_v_centering_offset(self.context.dom.as_ref().layout());
            let subpixel_offset = input_data.content_box_subpixel_offset;
            let pos = Point {
                x: pos.x + f64::from(subpixel_offset.x),
                y: pos.y + f64::from(subpixel_offset.y) + y_offset,
            };

            let scroll_offset = f64::from(input_data.scroll_offset) * self.scale;
            let (scroll_x, scroll_y) = if input_data.is_multiline {
                (0.0, scroll_offset)
            } else {
                (scroll_offset, 0.0)
            };

            let transform = self.transform
                * Affine::translate((pos.x * self.scale - scroll_x, pos.y * self.scale - scroll_y));

            let focussed = self.node.is_focussed();
            let mut highlights = Vec::new();
            if focussed
                && !input_data.editor.selection_is_collapsed()
                && let Some((node_id, colors)) = self.context.highlights.text_input
                && node_id == self.node.id
            {
                let mut path = BezPath::new();
                for (rect, _line_idx) in &input_data.editor.selection_geometry() {
                    path.extend(transform * convert_rect(rect).to_path(0.1));
                }
                highlights.push((path, colors));
            }

            if focussed
                && input_data.editor.selection_is_collapsed()
                && let Some(cursor) = input_data.editor.cursor_geometry(1.5)
            {
                let color = self.style.get_inherited_text().color;
                let caret_color = match &self.style.get_inherited_ui().caret_color.0 {
                    ColorOrAuto::Auto => color,
                    ColorOrAuto::Color(caret_color) => caret_color.resolve_to_absolute(&color),
                };

                scene.fill(
                    Fill::NonZero,
                    transform,
                    caret_color.as_srgb_color(),
                    None,
                    &convert_rect(&cursor),
                    AntiAliasing::Enabled,
                );
            }

            let mut draw_text_context = self.context.draw_text_context.borrow_mut();
            self.draw_highlighted_text(scene, &highlights, |scene, brush_override| {
                crate::text::stroke_text(
                    scene,
                    input_data.editor.try_layout().unwrap().lines(),
                    self.context.dom,
                    LineTransforms::horizontal(transform),
                    TextPaintOptions {
                        scale: self.scale,
                        brush_override,
                        hint: self.visual_zoom == 1.0,
                        within: None,
                    },
                    self.node.id,
                    &mut draw_text_context,
                );
            });
        }
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn draw_marker(&self, scene: &mut impl PaintScene, pos: Point) {
        if let Some(ListItemLayout {
            marker,
            position: ListItemLayoutPosition::Outside(layout),
            content_box_subpixel_offset,
        }) = self.list_item
        {
            let x_padding = match marker {
                Marker::Char(_) => 8.0,
                Marker::String(_) => 0.0,
            };
            let layout_table = self.context.dom.as_ref().layout();
            let item_layout = self.fragment.map_or_else(
                || layout_table.final_layout(self.node.id),
                |f| &f.final_layout,
            );
            let left_inset = item_layout.padding.left + item_layout.border.left;
            let x_offset = match self.style.clone_direction() {
                Direction::Ltr => -(left_inset + x_padding + layout.full_width() / layout.scale()),
                Direction::Rtl => item_layout.size.width - left_inset + x_padding,
            };

            let y_offset = if let Some((text_layout, first_text_line)) = &layout_table
                .inline_layout_data(self.node.id)
                .and_then(|text_layout| Some((text_layout, text_layout.visible_lines().next()?)))
            {
                (first_text_line.metrics().baseline
                    - layout.lines().next().unwrap().metrics().baseline)
                    / layout.scale()
                    + text_layout.block_offset
            } else {
                0.0
            };

            let pos = Point {
                x: pos.x + f64::from(content_box_subpixel_offset.x + x_offset),
                y: pos.y + f64::from(content_box_subpixel_offset.y + y_offset),
            };

            let transform =
                self.transform * Affine::translate((pos.x * self.scale, pos.y * self.scale));

            let mut draw_text_context = self.context.draw_text_context.borrow_mut();
            crate::text::stroke_text(
                scene,
                layout.lines(),
                self.context.dom,
                LineTransforms::horizontal(transform),
                TextPaintOptions {
                    scale: self.scale,
                    brush_override: None,
                    hint: self.visual_zoom == 1.0,
                    within: None,
                },
                self.node.id,
                &mut draw_text_context,
            );
        }
    }

    fn draw_hoisted_child(
        &self,
        scene: &mut impl PaintScene,
        child: &FragmentHoistedChild,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let context = self.context;
        let fragments = context.dom.fragment_tree();
        let to_screen = Affine::translate((-context.initial_x, -context.initial_y));
        let translated = |by: taffy::Point<f32>| {
            parent_style_transform.pre_translate(kurbo::Vec2 {
                x: f64::from(by.x) * self.scale,
                y: f64::from(by.y) * self.scale,
            })
        };
        let mut clip_rect = clip_rect;
        let mut pushed = 0;
        for clip in fragments.hoisted_clips(child) {
            let Some(fragment) = fragments
                .fragment_id_for_node(clip.node_id)
                .map(|id| fragments.get(id))
            else {
                continue;
            };
            let transform = translated(clip.position);
            let shape = context
                .element_cx(
                    &context.dom.tree()[clip.node_id],
                    Some(fragment),
                    fragment.final_layout,
                    UNCUT,
                    transform,
                )
                .overflow_clip_shape(fragment.overflow_clip);
            clip_rect = clip_rect
                .intersect((to_screen * transform).transform_rect_bbox(shape.bounding_box()));
            let is_pushed = context.layer_manager.maybe_push_layer(
                scene,
                true,
                LayerEffects::clip_only(),
                transform,
                &shape,
            );
            pushed += usize::from(is_pushed);
        }
        context.render_fragment(
            scene,
            child.fragment_id,
            translated(child.position),
            clip_rect,
        );
        for _ in 0..pushed {
            scene.pop_layer();
        }
    }

    fn draw_children(
        &self,
        scene: &mut impl PaintScene,
        parent_style_transform: Affine,
        clip_rect: Rect,
    ) {
        let Some(frag) = self.fragment else {
            return;
        };
        let fragments = self.context.dom.fragment_tree();

        for hoisted_child in fragments.neg_z_hoisted(frag) {
            self.draw_hoisted_child(scene, hoisted_child, parent_style_transform, clip_rect);
        }

        for child in fragments.paint_children(frag) {
            let child_transform = if child.is_root_fixed {
                let scroll = paint_scroll_offset(fragments.viewport_scroll());
                parent_style_transform.pre_translate(kurbo::Vec2 {
                    x: scroll.x * self.scale,
                    y: scroll.y * self.scale,
                })
            } else if let Some(offset) = child.lifted_offset {
                parent_style_transform.pre_translate(kurbo::Vec2 {
                    x: f64::from(offset.x) * self.scale,
                    y: f64::from(offset.y) * self.scale,
                })
            } else {
                parent_style_transform
            };
            self.context
                .render_fragment(scene, child.fragment_id, child_transform, clip_rect);
        }

        for hoisted_child in fragments.pos_z_hoisted(frag) {
            self.draw_hoisted_child(scene, hoisted_child, parent_style_transform, clip_rect);
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn draw_svg(&self, scene: &mut impl PaintScene) {
        use servo_style::properties::generated::longhands::object_fit::computed_value::T as ObjectFit;

        let Some(svg) = self.svg else {
            return;
        };

        let content_box = self.frame.content_box();
        let width = content_box.width() as f32;
        let height = content_box.height() as f32;
        let svg_size = svg.tree.size();

        let x = content_box.origin().x;
        let y = content_box.origin().y;

        let object_fit = match self.style.clone_object_fit() {
            ObjectFit::None | ObjectFit::ScaleDown
                if svg.intrinsic_width().is_none()
                    && svg.intrinsic_height().is_none()
                    && svg.viewbox_aspect_ratio().is_some() =>
            {
                ObjectFit::Contain
            }
            object_fit => object_fit,
        };
        let object_position = self.style.get_object_position();

        let container_size = taffy::Size { width, height };
        let object_size = taffy::Size {
            width: svg_size.width(),
            height: svg_size.height(),
        };
        let paint_size = compute_object_fit(container_size, Some(object_size), object_fit);

        let x_offset = object_position.horizontal.resolve(
            CSSPixelLength::new(container_size.width - paint_size.width) / self.scale as f32,
        ) * self.scale as f32;
        let y_offset = object_position.vertical.resolve(
            CSSPixelLength::new(container_size.height - paint_size.height) / self.scale as f32,
        ) * self.scale as f32;
        let x = x + f64::from(x_offset.px());
        let y = y + f64::from(y_offset.px());

        let viewport = svg_viewport_affine(svg, paint_size.width, paint_size.height);
        let transform = self.transform * Affine::translate(Vec2 { x, y }) * viewport;

        if self.node.data.is_element_with_tag_name(&local_name!("svg")) {
            self.with_replaced_content_clip(
                scene,
                container_size,
                paint_size,
                x_offset.px(),
                y_offset.px(),
                |scene| {
                    self.draw_svg_image(scene, &svg.tree, transform);
                },
            );
            return;
        }

        let viewport_rect = Rect::new(
            x,
            y,
            x + f64::from(paint_size.width),
            y + f64::from(paint_size.height),
        )
        .expand();
        self.context.layer_manager.maybe_with_layer(
            scene,
            true,
            LayerEffects::clip_only(),
            self.transform,
            &viewport_rect.intersect(content_box),
            |scene| {
                self.draw_svg_image(scene, &svg.tree, transform);
            },
        );
    }

    fn with_replaced_content_clip<S: PaintScene>(
        &self,
        scene: &mut S,
        container_size: taffy::Size<f32>,
        paint_size: taffy::Size<f32>,
        x_offset: f32,
        y_offset: f32,
        paint: impl FnOnce(&mut S),
    ) {
        let overflows = x_offset < 0.0
            || y_offset < 0.0
            || x_offset + paint_size.width > container_size.width
            || y_offset + paint_size.height > container_size.height;
        self.context.layer_manager.maybe_with_layer(
            scene,
            overflows,
            LayerEffects::clip_only(),
            self.transform,
            &self.frame.content_box_path(),
            paint,
        );
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn draw_image(&self, scene: &mut impl PaintScene) {
        if let Some(image) = self
            .context
            .dom
            .as_ref()
            .layout()
            .raster_image_data(self.node.id)
        {
            let content_box = self.frame.content_box();
            if content_box.width() <= 0.0 || content_box.height() <= 0.0 {
                return;
            }
            let x = content_box.origin().x;
            let y = content_box.origin().y;

            let object_fit = self.style.clone_object_fit();
            let object_position = self.style.get_object_position();
            let image_rendering = self.style.clone_image_rendering();
            let quality = to_image_quality(image_rendering);

            let container_size = taffy::Size {
                width: content_box.width() as f32,
                height: content_box.height() as f32,
            };
            let object_size = taffy::Size {
                width: image.width as f32,
                height: image.height as f32,
            };
            let paint_size = compute_object_fit(container_size, Some(object_size), object_fit);

            let x_offset = object_position.horizontal.resolve(
                CSSPixelLength::new(container_size.width - paint_size.width) / self.scale as f32,
            ) * self.scale as f32;
            let y_offset = object_position.vertical.resolve(
                CSSPixelLength::new(container_size.height - paint_size.height) / self.scale as f32,
            ) * self.scale as f32;
            let x = x + f64::from(x_offset.px());
            let y = y + f64::from(y_offset.px());

            let x_scale = f64::from(paint_size.width) / f64::from(object_size.width);
            let y_scale = f64::from(paint_size.height) / f64::from(object_size.height);
            let transform = self
                .transform
                .pre_translate(Vec2 { x, y })
                .pre_scale_non_uniform(x_scale, y_scale);

            self.with_replaced_content_clip(
                scene,
                container_size,
                paint_size,
                x_offset.px(),
                y_offset.px(),
                |scene| {
                    scene.draw_image(to_peniko_image(image, quality).as_ref(), transform);
                },
            );
        }
    }

    fn draw_sub_document(&self, scene: &mut impl PaintScene) {
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — the content navigable's document is rendered in the iframe's content box and clipped to it. It fills that box: `object-fit` does not apply to iframes.
        if let Some(provider) = self.context.external_sub_documents
            && let Some(sub_scene) = provider.scene(self.node.id)
        {
            let content_box = self.frame.content_box();
            let transform = self.transform.then_translate(Vec2 {
                x: content_box.origin().x,
                y: content_box.origin().y,
            });
            self.context.layer_manager.maybe_with_layer(
                scene,
                true,
                LayerEffects::clip_only(),
                self.transform,
                &self.frame.content_box_path(),
                |scene| scene.append_scene(sub_scene.clone(), transform),
            );
        }
    }
}
impl<'dom, 'a> std::ops::Deref for ElementCx<'dom, 'a> {
    type Target = DocumentPainter<'dom, 'a>;
    fn deref(&self) -> &Self::Target {
        self.context
    }
}

fn insets_from_taffy_rect(input: taffy::Rect<f64>) -> Insets {
    Insets {
        x0: input.left,
        y0: input.top,
        x1: input.right,
        y1: input.bottom,
    }
}

// https://drafts.csswg.org/css-backgrounds-3/#body-background
fn canvas_background_node(dom: DocRef<'_>, root_id: Option<NodeId>) -> Option<&Node> {
    let root = dom.get_node(root_id?)?;
    // https://drafts.csswg.org/css-contain-2/#contain-property — containment on html or body disables the propagation
    let is_contained = |node: &Node| !node.containment(dom.styles()).is_empty();
    let node = if root_has_background(dom, root.id) || is_contained(root) {
        root
    } else {
        root.children_iter(dom.tree())
            .filter_map(|id| dom.get_node(id))
            .find(|node| node.data.is_element_with_tag_name(&local_name!("body")))
            .filter(|body| !is_contained(body))
            .unwrap_or(root)
    };
    // https://drafts.csswg.org/css-backgrounds-3/#special-backgrounds
    node.has_boxes(dom.tree(), dom.styles()).then_some(node)
}

// https://drafts.csswg.org/css-backgrounds-3/#body-background
fn root_has_background(dom: DocRef<'_>, node_id: NodeId) -> bool {
    let Some(style) = dom.primary_styles(node_id) else {
        return false;
    };
    let background = style.get_background();
    background
        .background_image
        .0
        .iter()
        .any(|image| !matches!(image, servo_style::values::generics::image::Image::None))
        || background.background_color
            != servo_style::values::generics::color::GenericColor::TRANSPARENT_BLACK
}

fn paint_scroll_offset(scroll: layout::Point<f64>) -> Vec2 {
    Vec2::new(scroll.x.round(), scroll.y.round())
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn create_css_rect(
    style: &ComputedValues,
    layout: &Layout,
    cut_sides: taffy::Rect<bool>,
    scale: f64,
) -> CssBox {
    let width: f64 = f64::from(layout.size.width);
    let height: f64 = f64::from(layout.size.height);
    let border_box = Rect::new(0.0, 0.0, width * scale, height * scale);
    let border = insets_from_taffy_rect(layout.border.map(|p| f64::from(p) * scale));
    let padding = insets_from_taffy_rect(layout.padding.map(|p| f64::from(p) * scale));

    let resolve_w = CSSPixelLength::new(width as _);
    let resolve_h = CSSPixelLength::new(height as _);
    // https://drafts.csswg.org/css-break-4/#break-decoration — a cut side has no corners
    let resolve_radii = |radius: &BorderCornerRadius, is_cut: bool| -> Vec2 {
        if is_cut {
            return Vec2::ZERO;
        }
        Vec2 {
            x: scale * f64::from(radius.0.width.0.resolve(resolve_w).px()),
            y: scale * f64::from(radius.0.height.0.resolve(resolve_h).px()),
        }
    };
    let s_border = style.get_border();
    let border_radii = NonUniformRoundedRectRadii {
        top_left: resolve_radii(
            &s_border.border_top_left_radius,
            cut_sides.top || cut_sides.left,
        ),
        top_right: resolve_radii(
            &s_border.border_top_right_radius,
            cut_sides.top || cut_sides.right,
        ),
        bottom_right: resolve_radii(
            &s_border.border_bottom_right_radius,
            cut_sides.bottom || cut_sides.right,
        ),
        bottom_left: resolve_radii(
            &s_border.border_bottom_left_radius,
            cut_sides.bottom || cut_sides.left,
        ),
    };

    CssBox::new(border_box, border, padding, border_radii)
}

pub(crate) const UNCLIPPED_REACH: f64 = 1.0e6;

impl ElementCx<'_, '_> {
    // https://drafts.csswg.org/css-overflow-4/#overflow-clip-edge
    fn overflow_clip_shape(&self, clip: OverflowClip) -> anyrender::NonUniformRoundedRect {
        let frame = &self.frame;
        if self.text_input.is_some() {
            return frame.text_input_clip_shape();
        }
        let reference_box = match clip.reference_box {
            OverflowClipMarginBox::BorderBox => frame.border_box_shape(),
            OverflowClipMarginBox::PaddingBox => frame.padding_box_shape(),
            OverflowClipMarginBox::ContentBox => frame.content_box_shape(),
        };
        let shape = if clip.margin == 0.0 {
            reference_box
        } else {
            reference_box.spread(f64::from(clip.margin) * self.scale)
        };
        if clip.axes.x == clip.axes.y {
            return shape;
        }
        let reach = |is_clipped: bool| if is_clipped { 0.0 } else { UNCLIPPED_REACH };
        shape
            .bounding_box()
            .inflate(reach(clip.axes.x), reach(clip.axes.y))
            .into()
    }
}
