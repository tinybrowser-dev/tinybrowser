use crate::LayoutNodeExt;
use crate::node::{ComputedStyleRef, ImageData, NodeData, style_is_out_of_flow};
use crate::stylo_taffy::CopyStyleGetters;
use crate::stylo_taffy::convert::establishes_fixed_containing_block;
use crate::stylo_taffy::{ItemContext, TaffyStyloStyle};
use crate::text::parley::document::character_widths;
use crate::{document::DocMut, dom_node_id, node::Node, taffy_node_id};
use dom::NodeId as DomNodeId;
use markup5ever::{LocalName, local_name};
use servo_style::Atom;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::length_percentage::CalcLengthPercentage;
use servo_style::values::computed::{CSSPixelLength, ColumnSpan, Overflow};
use servo_style::values::generics::column::ColumnCount;
use servo_style::values::generics::length::{
    LengthPercentageOrAuto as StyloLengthPercentageOrAuto, LengthPercentageOrNormal,
};
use servo_style::values::specified::box_::{Appearance, DisplayInside, DisplayOutside};
use std::ops::{Deref, DerefMut};
use style::StyledNodeExt;
use style::containment::BoxKind;
use taffy::{
    AvailableSpace, AxisStaticEdge, AxisStaticPosition, BlockContext, BoxSizing, CacheTree as _,
    CalcHandle, CoreStyle as _, DetailedLayoutInfo, Display, Layout, LayoutContainingBlock,
    LayoutPartialTree, MaybeMath as _, NodeId, OofCandidate, ResolveOrZero, RoundTree, RunMode,
    TraversePartialTree, TraverseTree, compute_block_layout, compute_cached_layout,
    compute_flexbox_layout, compute_grid_lanes_layout, compute_grid_layout, compute_leaf_layout,
    compute_oof_layout,
};

pub(crate) mod box_tree;
pub(crate) mod construct;
pub(crate) mod containment;
pub(crate) mod damage;
pub(crate) mod fragment_tree;
pub(crate) mod inline;
pub(crate) mod line_clamp;
pub(crate) mod list;
pub(crate) mod multicol;
pub(crate) mod overflow_clip;
pub(crate) mod paint_tree;
pub(crate) mod replaced;
pub(crate) mod round;
pub(crate) mod sticky;
pub(crate) mod table;
pub(crate) mod writing_mode;

use self::multicol::{LayoutMulticolContainer, MulticolContainerStyle, compute_multicol_layout};
use self::replaced::{IntrinsicSizes, ReplacedContext, compute_replaced_layout};
use self::table::TableTreeWrapper;

// https://drafts.csswg.org/css-images/#default-object-size
const DEFAULT_OBJECT_SIZE: taffy::Size<f32> = taffy::Size {
    width: 300.0,
    height: 150.0,
};

fn toggle_baseline(styles: &crate::StyleTable, node: &Node, height: f32) -> Option<f32> {
    use servo_style::values::computed::Contain;
    let element = node.element_data()?;
    let style = styles.primary_styles(node.id)?;
    (element.is_input_of_type(&["checkbox", "radio"])
        && !style.writing_mode.is_vertical()
        && !node.containment(styles).contains(Contain::LAYOUT)
        && style.get_box().appearance != Appearance::None)
        .then_some(height)
}

// https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-non-negative-integers
#[expect(
    clippy::cast_precision_loss,
    reason = "CSS layout/paint metrics convert bounded counts/dimensions to float pixels"
)]
fn canvas_attribute_size(value: &str) -> Option<f32> {
    let value = value.trim_start();
    let value = value.strip_prefix('+').unwrap_or(value);
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u32>().ok().map(|value| value as f32)
}

fn tag_intrinsic_sizes(
    tag_name: &LocalName,
    attr_size: taffy::Size<Option<f32>>,
) -> (IntrinsicSizes, taffy::Size<f32>) {
    if *tag_name == local_name!("img") || *tag_name == local_name!("svg") {
        return (IntrinsicSizes::default(), taffy::Size::ZERO);
    }
    if *tag_name == local_name!("canvas") {
        let width = attr_size.width.unwrap_or(300.0);
        let height = attr_size.height.unwrap_or(150.0);
        return (
            IntrinsicSizes {
                width: Some(width),
                height: Some(height),
                ratio: Some(width / height),
            },
            DEFAULT_OBJECT_SIZE,
        );
    }
    (IntrinsicSizes::default(), DEFAULT_OBJECT_SIZE)
}

pub(crate) fn resolve_calc_value(calc: CalcHandle, parent_size: f32) -> f32 {
    #[expect(
        unsafe_code,
        reason = "Taffy calc handle carries a valid CalcLengthPercentage pointer from style conversion"
    )]
    // SAFETY: Taffy calc handle stores a pointer created from a live CalcLengthPercentage during style conversion.
    let calc = unsafe { &*(calc.ptr().cast::<CalcLengthPercentage>()) };
    let result = calc.resolve(CSSPixelLength::new(parent_size));
    result.px()
}

pub struct LayoutPassState<'doc> {
    doc: DocMut<'doc>,
    pub(crate) layout_wm: crate::stylo_taffy::WritingMode,
    root_id: Option<crate::NodeId>,
    root_wm: crate::stylo_taffy::WritingMode,
    pub(crate) item_context: ItemContext,
    pub(crate) line_clamp: Option<line_clamp::ActiveLineClamp>,
    pub(crate) natural_height_of: Option<crate::NodeId>,
    // https://drafts.csswg.org/css-contain-2/#containment-size
    childless: Option<crate::NodeId>,
    pub(crate) orthogonal_percent_basis: Option<(crate::NodeId, f32)>,
}

impl<'doc> LayoutPassState<'doc> {
    #[inline]
    fn orthogonal_percent_basis_of(&self, dom_id: crate::NodeId) -> Option<f32> {
        {
            self.orthogonal_percent_basis
                .filter(|(node, _)| *node == dom_id)
                .map(|(_, basis)| basis)
        }
    }

    #[must_use]
    pub fn new(doc: DocMut<'doc>) -> Self {
        let root_id = doc.try_root_element().map(|root| root.id);
        Self {
            root_wm: root_id.map_or(crate::stylo_taffy::WritingMode::empty(), |id| {
                doc.as_ref().root_layout_wm(id)
            }),
            doc,
            root_id,
            layout_wm: crate::stylo_taffy::WritingMode::empty(),
            item_context: ItemContext::default(),
            line_clamp: None,
            natural_height_of: None,
            childless: None,
            orthogonal_percent_basis: None,
        }
    }
}

impl<'doc> Deref for LayoutPassState<'doc> {
    type Target = DocMut<'doc>;
    fn deref(&self) -> &DocMut<'doc> {
        &self.doc
    }
}

impl DerefMut for LayoutPassState<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.doc
    }
}

impl DocMut<'_> {
    fn clear_hoisted_children(&mut self, containing_block: DomNodeId) {
        self.layout.clear_hoisted_children(containing_block);
    }
}

impl LayoutPassState<'_> {
    fn node_from_id(&self, node_id: taffy::prelude::NodeId) -> &Node {
        &self.nodes[dom_node_id(node_id)]
    }

    fn compute_child_layout_internal(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        self.compute_child_layout_in_own_wm(node_id, inputs, block_ctx)
    }

    pub(crate) fn compute_child_layout_in_current_wm(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        let mut inputs = inputs;
        if inputs.known_dimensions.height.is_none() {
            inputs.known_dimensions.height = self.list_box_height(dom_node_id(node_id), &inputs);
        }
        let mut output = self.compute_size_contained_layout(node_id, inputs, block_ctx);
        if let Some(baseline) = toggle_baseline(
            &self.styles,
            &self.nodes[dom_node_id(node_id)],
            output.size.height,
        ) {
            output.baselines = taffy::Baselines {
                first: Some(baseline),
                last: Some(baseline),
            };
        }
        if inputs.run_mode == RunMode::PerformLayout {
            compute_oof_layout(self, node_id, &mut output);
        }
        output
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
    #[expect(
        clippy::cast_precision_loss,
        clippy::single_match_else,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn list_box_height(
        &self,
        node_id: DomNodeId,
        inputs: &taffy::tree::LayoutInput,
    ) -> Option<f32> {
        let node = &self.nodes[node_id];
        let element = node.element_data()?;
        if element.name.local != local_name!("select") || element.is_drop_down_box() {
            return None;
        }
        let style = self.child_layout_style(node);
        // https://drafts.csswg.org/css-contain-2/#containment-size
        let is_contained = style.contained_axes().height;
        let remembered = self.layout.content_visibility().remembered_size(node_id);
        if is_contained && style.explicit_intrinsic_size(remembered).height.is_some() {
            return None;
        }
        let resolve_height = |length: taffy::Dimension| {
            taffy::MaybeResolve::maybe_resolve(
                length,
                inputs.parent_size.height,
                resolve_calc_value,
            )
        };
        if resolve_height(style.size().height).is_some() {
            return None;
        }
        let inset = |style: &crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'_>>| {
            (style
                .padding()
                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                + style
                    .border()
                    .resolve_or_zero(inputs.parent_size.width, resolve_calc_value))
            .vertical_axis_sum()
        };
        // https://html.spec.whatwg.org/multipage/form-elements.html#concept-select-size
        let display_size = element
            .attr(local_name!("size"))
            .and_then(|size| size.trim().parse::<u32>().ok())
            .filter(|size| *size > 0)
            .unwrap_or(4);
        let option = self
            .first_option_of(node_id)
            .filter(|_| !is_contained)
            .map(|id| &self.nodes[id]);
        let row = match option {
            Some(option) => {
                font_size_and_line_height(&self.styles, option)?.1
                    + inset(&self.child_layout_style(option))
            }
            None => {
                let zoom = self.styles.primary_styles(node_id)?.effective_zoom.value();
                font_size_and_line_height(&self.styles, node)?.1 + zoom
            }
        };
        let own_inset = inset(&style);
        let outer = |length: f32| match style.box_sizing() {
            BoxSizing::BorderBox => length,
            BoxSizing::ContentBox => length + own_inset,
        };
        let mut height = display_size as f32 * row + own_inset;
        if let Some(maximum) = resolve_height(style.max_size().height.into()) {
            height = height.min(outer(maximum));
        }
        if let Some(minimum) = resolve_height(style.min_size().height.into()) {
            height = height.max(outer(minimum));
        }
        Some(height.max(own_inset))
    }

    fn first_option_of(&self, node_id: DomNodeId) -> Option<DomNodeId> {
        self.nodes.children(node_id).find_map(|child| {
            let element = self.nodes[child].element_data()?;
            if element.name.local == local_name!("option") {
                Some(child)
            } else {
                self.first_option_of(child)
            }
        })
    }

    #[inline]
    pub(crate) fn child_layout_style<'a>(
        &'a self,
        node: &'a Node,
    ) -> crate::stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        {
            let mut style = node.layout_style_in(&self.styles, &self.layout, self.layout_wm);
            style.item = self.item_context;
            if self.layout.clamped_boxes().is_invisible_block(node.id) {
                style.flags |= crate::stylo_taffy::StyleFlags::IS_CLAMPED_AWAY;
            }
            style
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::float_cmp,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn dispatch_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::tree::LayoutOutput {
        let orthogonal_percent_basis = self.orthogonal_percent_basis_of(dom_node_id(node_id));
        let font_ctx = self.font_ctx.clone();
        let dom_id = dom_node_id(node_id);
        let styles = &self.doc.doc.styles;
        let layout_table = &self.doc.doc.layout;
        let node = &mut self.doc.nodes[dom_id];

        let font_styles = font_size_and_line_height(styles, node);
        let font_size = font_styles.map(|s| s.0);
        let resolved_line_height = font_styles.map(|s| s.1);

        match &node.data {
            NodeData::Text(_data) => taffy::LayoutOutput::HIDDEN,
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                let element_data = node.element_data().unwrap();
                // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-text-entry-widget
                // https://html.spec.whatwg.org/multipage/rendering.html#the-textarea-element-2
                let is_textarea = element_data.name.local == local_name!("textarea");
                // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-range-control
                let is_range = element_data.name.local == local_name!("input")
                    && element_data.input_type_keyword() == "range";
                if is_textarea || is_range || element_data.is_text_field() {
                    let number = |name| {
                        element_data.attr(name).and_then(|value| {
                            servo_style::servo::attr::parse_unsigned_integer(value.chars()).ok()
                        })
                    };
                    let (cols, rows, size) = (
                        number(local_name!("cols")).filter(|cols| *cols > 0),
                        number(local_name!("rows")).filter(|rows| *rows > 0),
                        number(local_name!("size")).filter(|size| {
                            *size > 0 && element_data.input_type_keyword() != "number"
                        }),
                    );
                    let (average, maximum) =
                        styles.primary_styles(dom_id).map_or((8.0, 16.0), |style| {
                            character_widths(
                                &mut font_ctx.lock().unwrap(),
                                style.get_font(),
                                font_size.unwrap_or(16.0),
                            )
                        });
                    let scrollbar = node.layout_style(styles, layout_table).scrollbar_width();
                    let line_height = resolved_line_height.unwrap_or(16.0);
                    let intrinsic = if is_range {
                        // https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/core/layout/layout_box.cc
                        let zoom = styles
                            .primary_styles(dom_id)
                            .map_or(1.0, |style| style.effective_zoom.value());
                        taffy::Size {
                            width: 129.0 * zoom,
                            height: 16.0 * zoom,
                        }
                    } else if is_textarea {
                        taffy::Size {
                            width: cols.unwrap_or(20) as f32 * average + scrollbar,
                            height: rows.unwrap_or(2) as f32 * line_height + scrollbar,
                        }
                    } else {
                        taffy::Size {
                            // https://html.spec.whatwg.org/multipage/rendering.html#converting-a-character-width-to-pixels — Chromium, Firefox and WPT take a `size` of 0 as 20.
                            width: (size.unwrap_or(20) as f32 - 1.0) * average + maximum,
                            height: line_height.max(font_size.unwrap_or(16.0) * 1.2),
                        }
                    };
                    // https://drafts.csswg.org/css-sizing-3/#min-content-zero
                    let min_content = {
                        let style = node.layout_style(styles, layout_table);
                        let inset = if style.box_sizing() == BoxSizing::BorderBox {
                            (style
                                .padding()
                                .resolve_or_zero(Some(0.0), resolve_calc_value)
                                + style
                                    .border()
                                    .resolve_or_zero(Some(0.0), resolve_calc_value))
                            .sum_axes()
                        } else {
                            taffy::Size::ZERO
                        };
                        let against_zero = |length: taffy::Dimension, inset: f32| {
                            length
                                .into_raw()
                                .uses_percentage()
                                .then(|| {
                                    taffy::MaybeResolve::maybe_resolve(
                                        length,
                                        Some(0.0),
                                        resolve_calc_value,
                                    )
                                })
                                .flatten()
                                .map(|length: f32| (length - inset).max(0.0))
                        };
                        let contribution = |intrinsic: f32, size, maximum, inset| {
                            let preferred = against_zero(size, inset).unwrap_or(intrinsic);
                            against_zero(maximum, inset)
                                .map_or(preferred, |maximum| preferred.min(maximum))
                        };
                        let (size, maximum) = (style.size(), style.max_size());
                        taffy::Size {
                            width: contribution(
                                intrinsic.width,
                                size.width,
                                maximum.width.into(),
                                inset.width,
                            ),
                            height: contribution(
                                intrinsic.height,
                                size.height,
                                maximum.height.into(),
                                inset.height,
                            ),
                        }
                    };

                    let mut output = compute_leaf_layout(
                        inputs,
                        &node.layout_style(styles, layout_table),
                        resolve_calc_value,
                        |_known_size, available_space| taffy::Size {
                            width: match available_space.width {
                                AvailableSpace::MinContent => min_content.width,
                                _ => intrinsic.width,
                            },
                            height: match available_space.height {
                                AvailableSpace::MinContent => min_content.height,
                                _ => intrinsic.height,
                            },
                        },
                    );
                    if !is_textarea {
                        let style = node.layout_style(styles, layout_table);
                        let border = style
                            .border()
                            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
                        let client_height =
                            (output.size.height - border.vertical_axis_sum()).max(0.0);
                        let rect = output.scrollable_overflow_rect.rect();
                        output.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
                            taffy::Rect {
                                bottom: rect.bottom.min(client_height),
                                ..rect
                            },
                            taffy::Point {
                                x: style.direction().is_rtl(),
                                y: false,
                            },
                        );
                    }
                    let vertical = styles
                        .primary_styles(dom_id)
                        .is_some_and(|style| style.writing_mode.is_vertical());
                    // https://drafts.csswg.org/css-contain-2/#containment-layout
                    let contains_layout = node
                        .layout_style(styles, layout_table)
                        .contain()
                        .suppresses_baseline();
                    let pb = {
                        let style = node.layout_style(styles, layout_table);
                        style
                            .padding()
                            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                            + style
                                .border()
                                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                    };
                    if is_textarea && inputs.run_mode == RunMode::PerformLayout {
                        let content_width = (output.size.width - pb.horizontal_axis_sum()).max(0.0);
                        let doc = &mut *self.doc;
                        if let Some(input) = doc.layout.text_input_data_mut(dom_node_id(node_id)) {
                            input.set_wrap_width(Some(content_width));
                            input.editor.refresh_layout(
                                &mut doc.font_ctx.lock().unwrap(),
                                &mut doc.layout_ctx,
                            );
                        }
                    }
                    if !vertical && !contains_layout {
                        output.baselines = if is_range {
                            taffy::Baselines::NONE
                        } else {
                            let input = self.doc.layout.text_input_data(dom_node_id(node_id));
                            let lines = input.and_then(|input| {
                                let layout = input.editor.try_layout()?;
                                let content_height = output.size.height - pb.vertical_axis_sum();
                                let top = pb.top + input.vertical_centering_offset(content_height);
                                let baseline = |index: usize| {
                                    let line = layout.get(index)?;
                                    let baseline = top + line.metrics().baseline / layout.scale();
                                    Some(baseline.min(output.size.height))
                                };
                                let last = if is_textarea {
                                    Some(output.size.height)
                                } else {
                                    baseline(layout.len().checked_sub(1)?)
                                };
                                Some((baseline(0), last))
                            });
                            let (first, last) = lines.unwrap_or_default();
                            taffy::Baselines { first, last }
                        };
                    }
                    return output;
                }

                if element_data.name.local == local_name!("input") {
                    match element_data.input_type_keyword().as_str() {
                        "hidden" => {
                            return taffy::LayoutOutput::HIDDEN;
                        }
                        // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-checkbox-and-radio-button-widgets
                        "checkbox" | "radio" => {
                            let side = styles.primary_styles(dom_id).map_or(0.0, |style| {
                                if style.get_box().appearance == Appearance::None {
                                    0.0
                                } else {
                                    13.0 * style.effective_zoom.value()
                                }
                            });
                            return compute_leaf_layout(
                                inputs,
                                &node.layout_style(styles, layout_table),
                                resolve_calc_value,
                                |_known_size, _available_space| taffy::Size {
                                    width: side,
                                    height: side,
                                },
                            );
                        }
                        _ => {}
                    }
                }

                if element_data.is_replaced() {
                    let attr_size = taffy::Size {
                        width: element_data
                            .attr(local_name!("width"))
                            .and_then(canvas_attribute_size),
                        height: element_data
                            .attr(local_name!("height"))
                            .and_then(canvas_attribute_size),
                    };

                    let (intrinsic_sizes, default_object_size) =
                        if let Some(image_data) = self.doc.doc.layout.image_data(dom_id) {
                            match image_data {
                                ImageData::Raster(image) => {
                                    let (width, height) = (image.width as f32, image.height as f32);
                                    (
                                        IntrinsicSizes {
                                            width: Some(width),
                                            height: Some(height),
                                            ratio: Some(width / height),
                                        },
                                        DEFAULT_OBJECT_SIZE,
                                    )
                                }
                                ImageData::Svg(svg) => {
                                    let mut width = svg.intrinsic_width();
                                    let mut height = svg.intrinsic_height();
                                    if width.is_none()
                                        && height.is_none()
                                        && svg.viewbox_aspect_ratio().is_none()
                                    {
                                        let size = svg.tree.size();
                                        width = Some(size.width());
                                        height = Some(size.height());
                                    }
                                    (
                                        IntrinsicSizes {
                                            width,
                                            height,
                                            ratio: Some(svg.aspect_ratio()),
                                        },
                                        DEFAULT_OBJECT_SIZE,
                                    )
                                }
                                ImageData::None => (IntrinsicSizes::default(), taffy::Size::ZERO),
                            }
                        } else {
                            tag_intrinsic_sizes(&element_data.name.local, attr_size)
                        };

                    // https://drafts.csswg.org/css-viewport/#propdef-zoom
                    let zoom = styles
                        .primary_styles(dom_id)
                        .map_or(1.0, |style| style.effective_zoom.value());
                    let (intrinsic_sizes, default_object_size) = if zoom == 1.0 {
                        (intrinsic_sizes, default_object_size)
                    } else {
                        (
                            IntrinsicSizes {
                                width: intrinsic_sizes.width.map(|width| width * zoom),
                                height: intrinsic_sizes.height.map(|height| height * zoom),
                                ratio: intrinsic_sizes.ratio,
                            },
                            taffy::Size {
                                width: default_object_size.width * zoom,
                                height: default_object_size.height * zoom,
                            },
                        )
                    };

                    let (intrinsic_sizes, default_object_size) =
                        if node.writing_mode(styles).is_vertical() {
                            (
                                crate::layout::replaced::IntrinsicSizes {
                                    width: intrinsic_sizes.height,
                                    height: intrinsic_sizes.width,
                                    ratio: intrinsic_sizes.ratio.map(|ratio| 1.0 / ratio),
                                },
                                default_object_size.transpose(),
                            )
                        } else {
                            (intrinsic_sizes, default_object_size)
                        };
                    // https://html.spec.whatwg.org/multipage/rendering.html#map-to-the-aspect-ratio-property
                    let hinted_ratio = attr_size
                        .width
                        .zip(attr_size.height)
                        .filter(|(width, height)| *width > 0.0 && *height > 0.0)
                        .map(|(width, height)| {
                            if node.writing_mode(styles).is_vertical() {
                                height / width
                            } else {
                                width / height
                            }
                        });
                    let intrinsic_sizes =
                        self.contain_intrinsic_sizes(dom_id, intrinsic_sizes, hinted_ratio);

                    let replaced_context = ReplacedContext {
                        intrinsic_sizes,
                        default_object_size,
                    };

                    let mut style = self.nodes[dom_id].layout_style(&self.styles, &self.layout);
                    style.set_percent_basis(orthogonal_percent_basis);
                    return compute_replaced_layout(
                        inputs,
                        &style,
                        resolve_calc_value,
                        &replaced_context,
                    );
                }

                if node.flags.is_table_root() {
                    // https://drafts.csswg.org/css-tables-3/#abspos
                    let mut inputs = inputs;
                    if self.nodes[dom_id].is_out_of_flow(&self.styles) {
                        let margin = self.nodes[dom_id]
                            .layout_style(&self.styles, &self.layout)
                            .margin()
                            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
                        let max_available_space = inputs
                            .parent_size
                            .maybe_sub(margin.sum_axes())
                            .maybe_max(taffy::Size::ZERO);
                        inputs.available_space =
                            inputs.available_space.maybe_min(max_available_space);
                    }

                    let Some(context) = self.layout.table_root(dom_id).cloned() else {
                        panic!("Node marked as table root but doesn't have TableContext");
                    };

                    let mut table_wrapper = TableTreeWrapper {
                        doc: self,
                        ctx: context,
                    };
                    let grid = table::layout_table_grid(&mut table_wrapper, node_id, inputs);
                    let context = table_wrapper.ctx;
                    let initial_grid_size = grid.size;
                    let mut output = if context.captions.is_empty() {
                        grid
                    } else {
                        table::layout_table_with_captions(
                            self,
                            node_id,
                            inputs,
                            context.clone(),
                            &grid,
                        )
                    };

                    let grid_size = context
                        .grid_layout
                        .borrow()
                        .map_or(initial_grid_size, |layout| layout.size);
                    table::layout_row_boxes(self, &context, grid_size, inputs.parent_size.width);

                    if inputs.run_mode == RunMode::PerformLayout && !context.oof_children.is_empty()
                    {
                        let style = &context.style;
                        let parent_width = inputs.parent_size.width;
                        let padding = style
                            .padding
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let border = style
                            .border
                            .resolve_or_zero(parent_width, resolve_calc_value);
                        let static_position = taffy::Point {
                            x: padding.left + border.left,
                            y: padding.top + border.top,
                        }
                        .map(|pos| AxisStaticPosition::from_edge(pos, AxisStaticEdge::Start));
                        let in_flow_count = context.cells.len();
                        for (idx, child) in context.oof_children.iter().enumerate() {
                            let (child_id, position) = (&child.node_id, &child.position);
                            output.oof_candidates.push(OofCandidate {
                                node: taffy_node_id(*child_id),
                                order: (in_flow_count + idx) as u32,
                                position: *position,
                                static_position,
                            });
                        }
                    }

                    let overflow = output.scrollable_overflow_rect;
                    output.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
                        taffy::Rect {
                            left: 0.0,
                            top: 0.0,
                            right: overflow.right().min(output.size.width),
                            bottom: overflow.bottom().min(output.size.height),
                        },
                        output.scrollable_overflow_rect.is_reversed(),
                    );

                    return output;
                }

                if node.flags.is_inline_root() {
                    return self.compute_block_container(node_id, inputs, block_ctx);
                }

                match node.taffy_display(styles) {
                    Display::Block | Display::FlowRoot => {
                        self.compute_block_container(node_id, inputs, block_ctx)
                    }
                    Display::Flex => {
                        self.item_context = ItemContext {
                            align_axis_is_inline: node.is_column_flex_container(styles),
                            in_webkit_box: node.is_webkit_box(styles),
                        };
                        compute_flexbox_layout(self, node_id, inputs)
                    }
                    Display::Grid => compute_grid_layout(self, node_id, inputs),
                    Display::GridLanes => compute_grid_lanes_layout(self, node_id, inputs),
                    Display::None => taffy::LayoutOutput::HIDDEN,
                }
            }
            NodeData::Document(_) => compute_block_layout(self, node_id, inputs, None),

            _ => taffy::LayoutOutput::HIDDEN,
        }
    }
}

impl LayoutPassState<'_> {
    fn compute_block_container(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        let measures_width = inputs.run_mode == RunMode::ComputeSize
            && inputs.axis == taffy::RequestedAxis::Horizontal;
        if !measures_width {
            let dom_id = dom_node_id(node_id);
            if let Some(clamp) = self.line_clamp_of(dom_id) {
                return self.compute_line_clamp_container(node_id, inputs, clamp);
            }
            self.forget_line_clamp(dom_id);
        }
        self.compute_flow_layout(node_id, inputs, block_ctx)
    }

    pub(crate) fn compute_flow_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        let dom_id = dom_node_id(node_id);
        let node = &self.nodes[dom_id];
        if node.flags.is_inline_root() {
            return self.compute_inline_layout(dom_id, inputs, block_ctx);
        }
        if self.is_multicol_container(node_id) {
            return compute_multicol_layout(self, node_id, inputs);
        }
        let display = node.taffy_display(&self.styles);
        let block_ctx = block_ctx.filter(|_| display == Display::Block);
        compute_block_layout(self, node_id, inputs, block_ctx)
    }
}

impl TraversePartialTree for LayoutPassState<'_> {
    type ChildIter<'a>
        = SliceChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, node_id: NodeId) -> Self::ChildIter<'_> {
        SliceChildIter {
            items: self.sized_children(dom_node_id(node_id)),
            idx: 0,
        }
    }

    fn child_count(&self, node_id: NodeId) -> usize {
        self.sized_children(dom_node_id(node_id)).len()
    }

    fn get_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(self.layout.layout_children(dom_node_id(node_id)).unwrap()[index])
    }
}
impl TraverseTree for LayoutPassState<'_> {}

impl LayoutPartialTree for LayoutPassState<'_> {
    type CoreContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type CustomIdent = Atom;

    fn get_core_container_style(&self, node_id: NodeId) -> Self::CoreContainerStyle<'_> {
        {
            let dom_id = dom_node_id(node_id);
            let mut style = self.nodes[dom_id].layout_style_in(
                &self.styles,
                &self.layout,
                self.layout_wm_of(dom_id),
            );
            style.set_percent_basis(self.orthogonal_percent_basis_of(dom_id));
            if self.natural_height_of == Some(dom_id) {
                style.flags |= crate::stylo_taffy::StyleFlags::HAS_NATURAL_HEIGHT;
            }
            style
        }
    }

    fn set_unrounded_layout(&mut self, node_id: NodeId, layout: &Layout) {
        let dom_id = dom_node_id(node_id);
        // https://drafts.csswg.org/css-tables-3/#table-wrapper-box
        if self.nodes[dom_id].flags.is_table_root()
            && let Some(grid) = self
                .layout
                .table_root(dom_id)
                .filter(|table| !table.captions.is_empty())
                .and_then(|table| *table.grid_layout.borrow())
        {
            let mut grid = grid;
            grid.order = layout.order;
            grid.location.x += layout.location.x;
            grid.location.y += layout.location.y;
            *self.layout.unrounded_layout_mut(dom_id) = grid;
            return;
        }
        *self.layout.unrounded_layout_mut(dom_id) = *layout;
    }

    fn resolve_calc_value(&self, calc: CalcHandle, parent_size: f32) -> f32 {
        resolve_calc_value(calc, parent_size)
    }

    #[inline]
    fn compute_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        if self.line_clamp.is_some() {
            return self.compute_in_line_clamp(node_id, inputs, None);
        }
        compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            tree.compute_child_layout_internal(node_id, inputs, None)
        })
    }
}

impl LayoutContainingBlock for LayoutPassState<'_> {
    type OofItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_oof_item_style(&self, node_id: NodeId) -> Self::OofItemStyle<'_> {
        self.child_layout_style(self.node_from_id(node_id))
    }

    fn clear_hoisted_children(&mut self, node_id: NodeId) {
        self.doc.clear_hoisted_children(dom_node_id(node_id));
    }

    fn add_hoisted_children(&mut self, node_id: NodeId, hoisted: &[NodeId]) {
        let containing_block = dom_node_id(node_id);
        self.doc
            .layout
            .hoisted_children_mut(containing_block)
            .extend(hoisted.iter().copied().map(dom_node_id));
        for &hoisted_id in hoisted {
            self.doc
                .layout
                .set_oof_containing_block(dom_node_id(hoisted_id), Some(containing_block));
        }
    }

    fn get_detailed_layout_info(&self, node_id: NodeId) -> &DetailedLayoutInfo<Atom> {
        self.doc.layout.detailed_layout_info(dom_node_id(node_id))
    }
}

impl taffy::CacheTree for LayoutPassState<'_> {
    #[inline]
    fn cache_get(
        &self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        let dom_id = dom_node_id(node_id);
        self.doc.layout.try_layout_data(dom_id)?.cache.get(inputs)
    }

    #[inline]
    fn cache_store(
        &mut self,
        node_id: NodeId,
        inputs: &taffy::LayoutInput,
        layout_output: taffy::LayoutOutput,
    ) {
        let dom_id = dom_node_id(node_id);
        self.doc
            .layout
            .cache_mut(dom_id)
            .store(inputs, layout_output);
    }

    #[inline]
    fn cache_clear(&mut self, node_id: NodeId) {
        self.doc.layout.clear_layout_cache(dom_node_id(node_id));
    }
}

impl taffy::LayoutBlockContainer for LayoutPassState<'_> {
    type BlockContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type BlockItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_block_container_style(&self, node_id: NodeId) -> Self::BlockContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_block_child_style(&self, child_node_id: NodeId) -> Self::BlockItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    #[inline]
    fn compute_block_child_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        if self.line_clamp.is_some() {
            return self.compute_in_line_clamp(node_id, inputs, block_ctx);
        }
        // https://drafts.csswg.org/css2/#floats — a float shortens the lines of the blocks after it, so a result is reusable only where no float came in or went out.
        let Some(context) = block_ctx else {
            return self.compute_child_layout(node_id, inputs);
        };
        let beside_float = context.has_active_floats(0.0);
        if !beside_float && let Some(output) = self.cache_get(node_id, &inputs) {
            return output;
        }
        let placed_before = context.float_mark();
        let output = self.compute_child_layout_internal(node_id, inputs, Some(&mut *context));
        if beside_float || context.float_mark() != placed_before {
            self.layout.clear_layout_cache(dom_node_id(node_id));
        } else {
            self.cache_store(node_id, &inputs, output.clone());
        }
        output
    }
}

impl MulticolContainerStyle for TaffyStyloStyle<ComputedStyleRef<'_>> {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn column_count(&self) -> Option<u16> {
        match self.style.get_column().column_count {
            ColumnCount::Integer(count) => Some(count.0.clamp(1, i32::from(u16::MAX)) as u16),
            ColumnCount::Auto => None,
        }
    }

    fn column_width(&self) -> Option<f32> {
        match self.style.get_column().column_width {
            StyloLengthPercentageOrAuto::LengthPercentage(width) => Some(width.0.px()),
            StyloLengthPercentageOrAuto::Auto => None,
        }
    }

    fn column_gap(&self) -> taffy::LengthPercentage {
        match &self.style.get_position().column_gap {
            LengthPercentageOrNormal::LengthPercentage(gap) => {
                crate::stylo_taffy::convert::length_percentage(&gap.0)
            }
            LengthPercentageOrNormal::Normal => taffy::LengthPercentage::length(
                self.style.get_font().font_size.computed_size().px(),
            ),
        }
    }
}

impl LayoutMulticolContainer for LayoutPassState<'_> {
    type MulticolContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_multicol_container_style(&self, node_id: NodeId) -> Self::MulticolContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.layout.unrounded_layout(dom_node_id(node_id))
    }
}

// https://drafts.csswg.org/css-display-4/#establish-an-independent-formatting-context
fn continues_block_formatting_context(styles: &ComputedValues, kind: BoxKind) -> bool {
    let box_style = styles.get_box();
    let display = box_style.display;
    display.outside() == DisplayOutside::Block
        && display.inside() == DisplayInside::Flow
        && !box_style.float.is_floating()
        && !style_is_out_of_flow(styles)
        && box_style.overflow_x == Overflow::Visible
        && !styles.get_column().is_multicol()
        && !establishes_fixed_containing_block(styles, kind)
}

impl LayoutPassState<'_> {
    fn sized_children(&self, node_id: DomNodeId) -> &[DomNodeId] {
        if self.childless == Some(node_id) {
            return &[];
        }
        self.layout.layout_children(node_id).unwrap_or(&[])
    }

    fn is_multicol_container(&self, node_id: NodeId) -> bool {
        let dom_id = dom_node_id(node_id);
        let is_multicol = self
            .styles
            .primary_styles(dom_id)
            .is_some_and(|styles| styles.get_column().is_multicol());
        is_multicol && !self.has_column_spanner(dom_id)
    }

    // https://drafts.csswg.org/css-multicol-1/#column-span — a spanner is an in-flow block in the same block formatting context, at any depth, but not inside a containing block for fixed boxes.
    fn has_column_spanner(&self, parent: DomNodeId) -> bool {
        self.layout
            .layout_children(parent)
            .unwrap_or(&[])
            .iter()
            .any(|child| {
                let Some(styles) = self.styles.primary_styles(*child) else {
                    return false;
                };
                styles.get_column().column_span == ColumnSpan::All
                    || (continues_block_formatting_context(&styles, self.nodes[*child].box_kind())
                        && self.has_column_spanner(*child))
            })
    }
}

impl taffy::LayoutFlexboxContainer for LayoutPassState<'_> {
    type FlexboxContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type FlexboxItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, node_id: NodeId) -> Self::FlexboxContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: NodeId) -> Self::FlexboxItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }
}

impl taffy::LayoutGridContainer for LayoutPassState<'_> {
    type GridContainerStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    type GridItemStyle<'a>
        = TaffyStyloStyle<ComputedStyleRef<'a>>
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: NodeId) -> Self::GridContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: NodeId) -> Self::GridItemStyle<'_> {
        self.child_layout_style(self.node_from_id(child_node_id))
    }

    fn set_detailed_grid_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_info: taffy::DetailedGridInfo<Atom>,
    ) {
        self.doc.layout.set_detailed_layout_info(
            dom_node_id(node_id),
            DetailedLayoutInfo::Grid(Box::new(detailed_grid_info)),
        );
    }

    fn set_detailed_grid_lanes_info(
        &mut self,
        node_id: NodeId,
        detailed_grid_lanes_info: taffy::DetailedGridLanesInfo<Atom>,
    ) {
        self.doc.layout.set_detailed_layout_info(
            dom_node_id(node_id),
            DetailedLayoutInfo::GridLanes(Box::new(detailed_grid_lanes_info)),
        );
    }
}

impl RoundTree for LayoutPassState<'_> {
    fn get_unrounded_layout(&self, node_id: NodeId) -> Layout {
        *self.doc.layout.unrounded_layout(dom_node_id(node_id))
    }

    fn set_final_layout(&mut self, node_id: NodeId, layout: &Layout) {
        let dom_id = dom_node_id(node_id);
        *self.doc.layout.final_layout_mut(dom_id) = *layout;
        self.clamp_node_scroll_offset(dom_id);
    }

    fn is_out_of_flow(&self, node_id: NodeId) -> bool {
        self.doc.styles.is_out_of_flow(dom_node_id(node_id))
    }

    fn hoisted_child_count(&self, node_id: NodeId) -> usize {
        self.doc.layout.hoisted_children(dom_node_id(node_id)).len()
    }

    fn get_hoisted_child_id(&self, node_id: NodeId, index: usize) -> NodeId {
        taffy_node_id(self.doc.layout.hoisted_children(dom_node_id(node_id))[index])
    }
}

pub struct SliceChildIter<'a> {
    items: &'a [crate::NodeId],
    idx: usize,
}

impl Iterator for SliceChildIter<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<Self::Item> {
        self.items.get(self.idx).map(|id| {
            self.idx += 1;
            taffy_node_id(*id)
        })
    }
}

fn font_size_and_line_height(styles: &crate::StyleTable, node: &Node) -> Option<(f32, f32)> {
    use servo_style::values::computed::font::LineHeight;

    let style = styles.primary_styles(node.id)?;
    let font_size = style.slow_clone_font_size().used_size().px();
    let line_height = match style.clone_line_height() {
        LineHeight::Normal => font_size * 1.2,
        LineHeight::Number(number) => font_size * number.0,
        LineHeight::Length(value) => value.0.px(),
    };
    Some((font_size, line_height))
}
