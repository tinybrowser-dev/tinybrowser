use crate::LayoutNodeExt;
use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use parley::{AlignmentOptions, BreakReason, IndentOptions};
use servo_style::properties::ComputedValues;
use servo_style::values::specified::box_::{Appearance, DisplayInside, DisplayOutside};
use servo_style::values::{
    computed::{BaselineSource, CSSPixelLength, Contain},
    generics::text::GenericTextIndent,
};
use smallvec::SmallVec;
use std::range::Range;
use style::StyledNodeExt;
use taffy::{
    AvailableSpace, AxisStaticPosition, BlockContainerStyle, BlockContext, BlockFormattingContext,
    BoxSizing, CollapsibleMarginSet, CompactLength, CoreStyle as _, Direction, LayoutInput,
    LayoutOutput, LayoutPartialTree as _, MaybeMath as _, MaybeResolve as _, OofCandidate,
    OofCandidates, OofItemStyle, OofPositioningArea, Overflow, Point, RequestedAxis,
    ResolveOrZero as _, RunMode, Size, SizingMode,
};

use parley::{BreakerState, LineBreakData, PositionedLayoutItem, YieldData};
use taffy::{BlockItemStyle as _, Clear, ContentSlot, Float, FloatInsets};

use crate::stylo_taffy::StyleFlags;

use super::InlineFragments;
use crate::layout::LayoutPassState;
use crate::layout::line_clamp::{ActiveLineClamp, ClampedKind};
use crate::layout::resolve_calc_value;
use crate::node::{BoxEdges, ClampedLines, InlineLayoutBox, InlineLayoutBoxKind};
use crate::parley_web::{PhysicalSide, is_segment_break};
use crate::text::parley::{TextBrush, stylo_to_parley};

fn subtract_margins(mut child_inputs: LayoutInput, margin: taffy::Rect<f32>) -> LayoutInput {
    child_inputs.available_space = child_inputs
        .available_space
        .maybe_sub(margin.sum_axes())
        .maybe_max(Size::ZERO);
    child_inputs
}

fn float_box_inputs(
    width_style: taffy::Dimension,
    margin: taffy::Rect<f32>,
    child_inputs: LayoutInput,
) -> LayoutInput {
    let mut inputs = inline_box_inputs(width_style, margin, child_inputs);
    inputs.available_space.height = AvailableSpace::MaxContent;
    inputs
}

fn inline_box_inputs(
    width_style: taffy::Dimension,
    margin: taffy::Rect<f32>,
    child_inputs: LayoutInput,
) -> LayoutInput {
    let mut inputs = subtract_margins(child_inputs, margin);
    let stretch_width = inputs.available_space.width.into_option();
    let percent_basis = child_inputs.parent_size.width;

    match width_style.tag() {
        CompactLength::MIN_CONTENT_TAG => inputs.available_space.width = AvailableSpace::MinContent,
        CompactLength::MAX_CONTENT_TAG => inputs.available_space.width = AvailableSpace::MaxContent,
        CompactLength::FIT_CONTENT_PX_TAG => {
            inputs.available_space.width = AvailableSpace::Definite(width_style.value());
        }
        CompactLength::FIT_CONTENT_PERCENT_TAG => {
            if let Some(basis) = percent_basis {
                inputs.available_space.width =
                    AvailableSpace::Definite(basis * width_style.value());
            }
        }
        CompactLength::FIT_CONTENT_KEYWORD_TAG => {
            if let Some(width) = stretch_width {
                inputs.available_space.width = AvailableSpace::Definite(width);
            }
        }
        _ if width_style.is_fit_content_calc() => {
            if let Some(basis) = percent_basis {
                inputs.available_space.width =
                    AvailableSpace::Definite(resolve_calc_value(width_style.calc_value(), basis));
            }
        }
        CompactLength::STRETCH_TAG => {
            if let Some(width) = stretch_width {
                inputs.known_dimensions.width = Some(width);
                inputs.available_space.width = AvailableSpace::Definite(width);
            }
        }
        _ => {}
    }
    inputs
}

#[derive(Clone, Copy)]
struct InlineBoxMetrics {
    width: f32,
    height: f32,
    baseline: Option<f32>,
}

struct PendingFloat {
    node_id: NodeId,
    output: LayoutOutput,
    margin: taffy::Rect<f32>,
    direction: taffy::FloatDirection,
    clear: Clear,
}

const FIT_TOLERANCE: f32 = 0.001;

fn slot_line_advance(slot_width: f32, scale: f32, slack: f32, layout_advance: f32) -> f32 {
    let advance = slot_width * scale + slack;
    if !advance.is_finite() {
        return 0.0;
    }
    advance.clamp(0.0, layout_advance.max(0.0))
}

fn set_line_slot(state: &mut BreakerState, slot: &ContentSlot, scale: f32, slack: f32) {
    let layout_advance = state.layout_max_advance();
    state.set_line_max_advance(slot_line_advance(slot.width, scale, slack, layout_advance));
    state.set_line_x(slot.x * scale);
    state.set_line_y(f64::from(slot.y * scale));
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn retry_line_slot(
    block_ctx: &BlockContext,
    slot: &ContentSlot,
    line: &LineBreakData,
    wraps: bool,
    scale: f32,
) -> Option<ContentSlot> {
    let segment_id = slot.segment_id?;
    let line_y = (line.line_y_start / f64::from(scale)) as f32;
    let line_height = ((line.line_y_end - line.line_y_start) / f64::from(scale)) as f32;
    let advance = (line.metrics.advance - line.metrics.hanging_advance) / scale;

    if wraps && advance > slot.width.max(0.0) + FIT_TOLERANCE {
        let next_slot =
            block_ctx.find_content_slot(line_y, line_height, Clear::None, Some(segment_id));
        if next_slot.segment_id.is_some() {
            return Some(next_slot);
        }
        return Some(block_ctx.find_content_slot(line_y, line_height, Clear::Both, None));
    }

    if line_height <= slot.height {
        return None;
    }
    let narrowed_slot = block_ctx.find_content_slot(line_y, line_height, Clear::None, None);
    let narrowed = narrowed_slot.x > slot.x + FIT_TOLERANCE
        || narrowed_slot.width < slot.width - FIT_TOLERANCE;
    narrowed.then_some(narrowed_slot)
}

#[derive(Clone, Copy)]
struct ClampedEnd {
    top: f64,
    bottom: f64,
    overflowed: Option<Range<f32>>,
}

impl ClampedEnd {
    const ZERO: Self = Self {
        top: 0.0,
        bottom: 0.0,
        overflowed: None,
    };
}

enum ClampPhase {
    Unlimited,
    Counting {
        limit: usize,
        last_line: Option<Box<BreakerState>>,
        placed_floats: SmallVec<[NodeId; 2]>,
    },
    // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
    LookingForLine {
        limit: usize,
        resume: Box<BreakerState>,
        last_line: Box<BreakerState>,
        placed_floats: SmallVec<[NodeId; 2]>,
        passed_float: bool,
    },
    Clamped {
        limit: usize,
        placed_floats: SmallVec<[NodeId; 2]>,
        end: ClampedEnd,
    },
}

impl ClampPhase {
    fn is_last_line(&self, line: usize) -> bool {
        matches!(self, Self::Clamped { limit, .. } if line + 1 == *limit)
    }

    fn is_past_clamp_point(&self, line: usize) -> bool {
        matches!(self, Self::Clamped { limit, .. } if line >= *limit)
    }
}

// https://drafts.csswg.org/css-overflow-4/#block-ellipsis
fn reserve_ellipsis(state: &mut BreakerState, width: f32, is_rtl: bool) {
    let width = width.min(state.line_max_advance());
    state.set_line_max_advance(state.line_max_advance() - width);
    if is_rtl {
        state.set_line_x(state.line_x() + width);
    }
}

enum EllipsisPlace<'a> {
    OnEmptyLine {
        top: f64,
        slot: Range<f32>,
    },
    After {
        line: &'a parley::Line<'a, TextBrush>,
        cut: Option<f32>,
    },
}

fn line_units(line: &parley::Line<'_, TextBrush>) -> Vec<Range<f32>> {
    let mut units: Vec<Range<f32>> = Vec::new();
    for item in line.items() {
        match item {
            PositionedLayoutItem::GlyphRun(run) => {
                let mut x = run.offset();
                units.extend(run.glyphs().map(|glyph| {
                    let start = x;
                    x += glyph.advance;
                    Range::from(start..x)
                }));
            }
            PositionedLayoutItem::InlineBox(ibox) => {
                units.push(Range::from(ibox.x..ibox.x + ibox.width));
            }
        }
    }
    units
}

// https://drafts.csswg.org/css-overflow-4/#block-ellipsis — every typographic character unit can be displaced once the last soft wrap opportunity does not leave enough room
fn last_fitting_edge(
    line: &parley::Line<'_, TextBrush>,
    available: Range<f32>,
    is_rtl: bool,
    tolerance: f32,
) -> Option<f32> {
    let units = line_units(line);
    if is_rtl {
        units
            .iter()
            .rev()
            .take_while(|unit| unit.start >= available.start - tolerance)
            .filter(|unit| !unit.is_empty())
            .map(|unit| unit.start)
            .last()
    } else {
        units
            .iter()
            .take_while(|unit| unit.end <= available.end + tolerance)
            .filter(|unit| !unit.is_empty())
            .map(|unit| unit.end)
            .last()
    }
}

fn line_content_edge(line: &parley::Line<'_, TextBrush>, is_rtl: bool) -> Option<f32> {
    let hanging = line.metrics().hanging_advance;
    let edges = line.items().map(|item| match item {
        PositionedLayoutItem::GlyphRun(run) => (run.offset(), run.offset() + run.advance()),
        PositionedLayoutItem::InlineBox(ibox) => (ibox.x, ibox.x + ibox.width),
    });
    if is_rtl {
        edges
            .map(|(left, _)| left)
            .reduce(f32::min)
            .map(|left| left + hanging)
    } else {
        edges
            .map(|(_, right)| right)
            .reduce(f32::max)
            .map(|right| right - hanging)
    }
}

fn place_ellipsis(
    ellipsis: &mut parley::Layout<TextBrush>,
    place: &EllipsisPlace<'_>,
    is_rtl: bool,
) {
    let own_baseline = ellipsis.get(0).map_or(0.0, |line| line.metrics().baseline);
    let (edge, top) = match *place {
        EllipsisPlace::OnEmptyLine { top, ref slot } => {
            (if is_rtl { slot.end } else { slot.start }, top)
        }
        EllipsisPlace::After { line, cut } => {
            let metrics = line.metrics();
            (
                cut.or_else(|| line_content_edge(line, is_rtl))
                    .unwrap_or(metrics.offset),
                f64::from(metrics.baseline - own_baseline),
            )
        }
    };
    let x = if is_rtl {
        edge - ellipsis.width()
    } else {
        edge
    };
    let mut breaker = ellipsis.break_lines();
    let state = breaker.state_mut();
    state.set_layout_max_advance(f32::INFINITY);
    state.set_line_max_advance(f32::INFINITY);
    state.set_line_x(x);
    state.set_line_y(top);
    while breaker.break_next().is_some() {}
    breaker.finish();
}

impl LayoutPassState<'_> {
    fn place_inline_float(
        &mut self,
        block_ctx: &mut BlockContext,
        float: PendingFloat,
        min_y: f32,
        container_pb: taffy::Rect<f32>,
        oof_candidates: &mut OofCandidates,
        perform_layout: bool,
    ) {
        let PendingFloat {
            node_id,
            mut output,
            margin,
            direction,
            clear,
        } = float;

        let pos = block_ctx.place_floated_box(
            crate::taffy_node_id(node_id).into(),
            output.size + margin.sum_axes(),
            min_y,
            direction,
            clear,
            false,
        );

        if perform_layout {
            let location = taffy::Point {
                x: pos.x + margin.left + container_pb.left,
                y: pos.y + margin.top + container_pb.top,
            };
            let layout = self.layout.unrounded_layout_mut(node_id);
            layout.size = output.size;
            layout.location = location;
            layout.margin = margin;

            if !output.oof_candidates.is_empty() {
                output.oof_candidates.translate(location);
                oof_candidates.append(&mut output.oof_candidates);
            }
        }
    }

    pub(crate) fn compute_inline_layout(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> taffy::LayoutOutput {
        let LayoutInput {
            known_dimensions,
            parent_size,
            run_mode,
            ..
        } = inputs;
        let style = self.nodes[node_id].layout_style(&self.styles, &self.layout);

        let is_scroll_container =
            style.overflow().x.is_scroll_container() || style.overflow().y.is_scroll_container();
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let padding_border_size = (padding + border).sum_axes();
        let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            padding_border_size
        } else {
            Size::ZERO
        };

        let (clamped_style_size, min_size, max_size, _aspect_ratio) = match inputs.sizing_mode {
            SizingMode::ContentSize => {
                let node_size = known_dimensions;
                let node_min_size = Size::NONE;
                let node_max_size = Size::NONE;
                (node_size, node_min_size, node_max_size, None)
            }
            SizingMode::InherentSize => {
                let aspect_ratio = style.aspect_ratio();
                let style_size = style
                    .size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_min_size = style
                    .min_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_max_size = style
                    .max_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_add(box_sizing_adjustment);

                let node_size =
                    known_dimensions.or(style_size.maybe_clamp(style_min_size, style_max_size));
                (node_size, style_min_size, style_max_size, aspect_ratio)
            }
        };

        let min_max_definite_size = min_size.zip_map(max_size, |min, max| match (min, max) {
            (Some(min), Some(max)) if max <= min => Some(min),
            _ => None,
        });

        let styled_based_known_dimensions = known_dimensions
            .or(min_max_definite_size)
            .or(clamped_style_size)
            .maybe_max(padding_border_size);

        if run_mode == RunMode::ComputeSize
            && let Size {
                width: Some(width),
                height: Some(height),
            } = styled_based_known_dimensions
        {
            return LayoutOutput::from_outer_size(Size { width, height });
        }

        drop(style);

        match block_ctx {
            Some(inherited_bfc) if !is_scroll_container => self.compute_inline_layout_inner(
                node_id,
                LayoutInput {
                    known_dimensions: styled_based_known_dimensions,
                    ..inputs
                },
                inherited_bfc,
            ),
            _ => {
                let mut root_bfc = BlockFormattingContext::new();
                let mut root_ctx = root_bfc.root_block_context();
                self.compute_inline_layout_inner(
                    node_id,
                    LayoutInput {
                        known_dimensions: styled_based_known_dimensions,
                        ..inputs
                    },
                    &mut root_ctx,
                )
            }
        }
    }

    // https://drafts.csswg.org/css-position-3/#relpos-insets
    fn relative_inset(
        &self,
        node: &crate::Node,
        container_size: taffy::Size<f32>,
        container_direction: Direction,
    ) -> taffy::Point<f32> {
        let style = self.child_layout_style(node);
        if style.position() != taffy::Position::Relative {
            return taffy::Point::ZERO;
        }
        let inset = style.inset();
        let left = inset
            .left
            .maybe_resolve(container_size.width, resolve_calc_value);
        let right = inset
            .right
            .maybe_resolve(container_size.width, resolve_calc_value)
            .map(|x: f32| -x);
        let top = inset
            .top
            .maybe_resolve(container_size.height, resolve_calc_value);
        let bottom = inset
            .bottom
            .maybe_resolve(container_size.height, resolve_calc_value)
            .map(|y: f32| -y);
        taffy::Point {
            x: if container_direction == Direction::Rtl {
                right.or(left)
            } else {
                left.or(right)
            }
            .unwrap_or(0.0),
            y: top.or(bottom).unwrap_or(0.0),
        }
    }

    // https://drafts.csswg.org/css-box-4/#box-model
    fn inline_edges(&self, node_id: NodeId, containing_block: Size<Option<f32>>) -> BoxEdges {
        let style = self.child_layout_style(&self.nodes[node_id]);
        BoxEdges {
            margin: style
                .margin()
                .resolve_or_zero(containing_block, resolve_calc_value),
            border: style
                .border()
                .resolve_or_zero(containing_block, resolve_calc_value),
            padding: style
                .padding()
                .resolve_or_zero(containing_block, resolve_calc_value),
        }
    }

    fn inline_span_cb_flags(&self, root_id: NodeId, box_id: NodeId) -> StyleFlags {
        let root = &self.nodes[root_id];
        let root_parent = root.is_anonymous().then_some(root.parent).flatten();

        let mut flags = StyleFlags::empty();
        let mut current = self.nodes[box_id].parent;
        while let Some(id) = current {
            if id == root_id || Some(id) == root_parent {
                return flags;
            }
            let ancestor = &self.nodes[id];
            if let Some(style) = self.styles.primary_styles(id) {
                let display = style.clone_display();
                if display.outside() == DisplayOutside::Inline
                    && display.inside() == DisplayInside::Flow
                {
                    let claims =
                        crate::stylo_taffy::convert::inline_containing_block_claims(&style);
                    if claims.absolute {
                        flags |= StyleFlags::SPAN_ABSOLUTE_CB;
                    }
                    if claims.fixed {
                        flags |= StyleFlags::SPAN_FIXED_CB;
                    }
                }
            }
            current = ancestor.parent;
        }
        StyleFlags::empty()
    }

    fn compute_inline_layout_inner(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: &mut BlockContext<'_>,
    ) -> taffy::LayoutOutput {
        let mut clamp = self.line_clamp.take();
        let output = self.compute_lines(node_id, inputs, block_ctx, clamp.as_mut());
        self.line_clamp = clamp;
        output
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn compute_lines(
        &mut self,
        node_id: NodeId,
        inputs: taffy::tree::LayoutInput,
        block_ctx: &mut BlockContext<'_>,
        mut clamp: Option<&mut ActiveLineClamp>,
    ) -> taffy::LayoutOutput {
        let LayoutInput {
            known_dimensions,
            parent_size,
            available_space,
            sizing_mode,
            ..
        } = inputs;

        let mut inline_layout = self.layout.take_inline_layout_data(node_id).unwrap();
        let scale = inline_layout.layout.scale();

        let style = self.nodes[node_id].layout_style(&self.styles, &self.layout);

        // https://developer.mozilla.org/en-US/docs/Web/CSS/padding#values
        let padding = style
            .padding()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(parent_size.width, resolve_calc_value);
        let container_pb = padding + border;
        let pb_sum = container_pb.sum_axes();
        let box_sizing_adjustment = if style.box_sizing() == BoxSizing::ContentBox {
            pb_sum
        } else {
            Size::ZERO
        };

        let scrollbar_gutter = style.overflow().transpose().map(|overflow| match overflow {
            Overflow::Scroll => style.scrollbar_width(),
            _ => 0.0,
        });
        let mut content_box_inset = container_pb;
        content_box_inset.right += scrollbar_gutter.x;
        content_box_inset.bottom += scrollbar_gutter.y;

        let has_styles_preventing_being_collapsed_through = !style.is_block()
            || style.overflow().x.is_scroll_container()
            || style.overflow().y.is_scroll_container()
            || style.position().is_out_of_flow()
            || padding.top > 0.0
            || padding.bottom > 0.0
            || border.top > 0.0
            || border.bottom > 0.0;

        let (node_size, node_min_size, node_max_size, aspect_ratio) = match sizing_mode {
            SizingMode::ContentSize => {
                let node_size = known_dimensions;
                let node_min_size = Size::NONE;
                let node_max_size = Size::NONE;
                (node_size, node_min_size, node_max_size, None)
            }
            SizingMode::InherentSize => {
                let aspect_ratio = style.aspect_ratio();
                let style_size = style
                    .size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_min_size = style
                    .min_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_apply_aspect_ratio(aspect_ratio)
                    .maybe_add(box_sizing_adjustment);
                let style_max_size = style
                    .max_size()
                    .maybe_resolve(parent_size, resolve_calc_value)
                    .maybe_add(box_sizing_adjustment);

                let node_size =
                    known_dimensions.or(style_size.maybe_clamp(style_min_size, style_max_size));
                (node_size, style_min_size, style_max_size, aspect_ratio)
            }
        };

        let suppresses_baseline = style.contain().suppresses_baseline();
        let overflow = style.overflow();
        let is_scroll_container =
            overflow.x.is_scroll_container() || overflow.y.is_scroll_container();
        drop(style);

        if !has_styles_preventing_being_collapsed_through
            && node_size == Size::NONE
            && node_min_size == Size::NONE
            && aspect_ratio.is_none()
            && inline_layout.text.is_empty()
            && inline_layout.boxes.is_empty()
        {
            self.layout
                .set_inline_layout_data(node_id, Some(inline_layout));
            return LayoutOutput::from_outer_size(
                Size::ZERO.maybe_max(container_pb.sum_axes().map(Some)),
            );
        }

        let available_space = Size {
            width: known_dimensions
                .width
                .map_or(available_space.width, AvailableSpace::from)
                .maybe_set(known_dimensions.width)
                .maybe_set(node_size.width)
                .map_definite_value(|size| {
                    (size.maybe_clamp(node_min_size.width, node_max_size.width)
                        - content_box_inset.horizontal_axis_sum())
                    .max(0.0)
                }),
            height: known_dimensions
                .height
                .map_or(available_space.height, AvailableSpace::from)
                .maybe_set(known_dimensions.height)
                .maybe_set(node_size.height)
                .map_definite_value(|size| {
                    (size.maybe_clamp(node_min_size.height, node_max_size.height)
                        - content_box_inset.vertical_axis_sum())
                    .max(0.0)
                }),
        };

        let child_inputs = taffy::tree::LayoutInput {
            known_dimensions: Size::NONE,
            available_space,
            sizing_mode: SizingMode::InherentSize,
            parent_size: Size {
                width: available_space.width.into_option(),
                height: if self.nodes[node_id].is_anonymous() {
                    parent_size.height
                } else if known_dimensions.height.is_some()
                    && !inputs.known_dimensions_are_definite.height
                {
                    // https://drafts.csswg.org/css-sizing-3/#definite
                    None
                } else {
                    available_space.height.into_option()
                },
            },
            vertical_margins_are_collapsible: taffy::Line::FALSE,
            ..inputs
        };

        let perform_layout = inputs.run_mode == RunMode::PerformLayout;
        let horizontal_measure = !perform_layout && inputs.axis == RequestedAxis::Horizontal;

        let inline_box_count = inline_layout.layout.inline_boxes().len();

        let needs_restore = !perform_layout && !inline_layout.layout.is_empty();
        let saved_layout = (needs_restore && !horizontal_measure).then(|| {
            (
                inline_layout.layout.clone(),
                inline_layout.clamped_lines.clone(),
            )
        });
        let saved_inline_boxes: SmallVec<[InlineBoxMetrics; 4]> =
            if needs_restore && horizontal_measure && inline_box_count > 0 {
                inline_layout
                    .layout
                    .inline_boxes()
                    .map(|ibox| InlineBoxMetrics {
                        width: ibox.width,
                        height: ibox.height,
                        baseline: ibox.baseline,
                    })
                    .collect()
            } else {
                SmallVec::new()
            };
        if perform_layout {
            for inline in inline_layout
                .inlines
                .iter_mut()
                .filter(|inline| inline.edges.is_some())
            {
                inline.edges = Some(self.inline_edges(inline.node_id, child_inputs.parent_size));
            }
        }
        for index in 0..inline_box_count {
            let boxes = &inline_layout.boxes;
            inline_layout.layout.edit_inline_box(index, |ibox| {
                let InlineLayoutBox { node_id, kind, .. } = boxes[ibox.id as usize];
                if let InlineLayoutBoxKind::Edge(side) = kind {
                    let edges = self.inline_edges(node_id, child_inputs.parent_size);
                    let width = |rect: taffy::Rect<f32>| match side {
                        PhysicalSide::Left => rect.left,
                        PhysicalSide::Right => rect.right,
                    };
                    ibox.width =
                        (width(edges.margin) + width(edges.border) + width(edges.padding)) * scale;
                    return;
                }
                let style = self.child_layout_style(&self.nodes[node_id]);
                let margin = style
                    .margin()
                    .resolve_or_zero(inputs.parent_size, resolve_calc_value);

                let overflow = style.overflow();
                let box_style = style.style.get_box();
                let is_flow = matches!(
                    style.effective_display().inside(),
                    DisplayInside::Flow | DisplayInside::FlowRoot
                );
                let baseline_source = box_style.slow_clone_baseline_source();
                let uses_last_baseline = match baseline_source {
                    BaselineSource::Auto => is_flow,
                    BaselineSource::First => false,
                    BaselineSource::Last => true,
                };
                let is_scroll_container = !matches!(overflow.y, Overflow::Visible | Overflow::Clip);
                let is_block_axis_scroll_container = is_flow
                    && is_scroll_container
                    && !style
                        .flags
                        .intersects(StyleFlags::IS_BUTTON | StyleFlags::IS_BUTTON_INPUT);
                let contain_layout = self.nodes[node_id]
                    .containment(&self.styles)
                    .contains(Contain::LAYOUT);
                let element = self.nodes[node_id].element_data();
                let synthesizes_baseline = if element
                    .is_some_and(|el| el.name.local == markup5ever::local_name!("textarea"))
                {
                    true
                } else {
                    is_block_axis_scroll_container
                        && !element.is_some_and(|element| {
                            element.is_text_field()
                                || element.is_input_of_type(&["checkbox", "radio", "file"])
                        })
                };
                let exports_baseline = !(contain_layout
                    || (baseline_source == BaselineSource::Auto && synthesizes_baseline));
                let box_inputs = inline_box_inputs(style.size().width, margin, child_inputs);
                drop(style);

                let output = self.compute_child_layout(crate::taffy_node_id(node_id), box_inputs);
                ibox.width = (margin.left + margin.right + output.size.width) * scale;
                ibox.baseline = if exports_baseline {
                    let baseline = if uses_last_baseline {
                        output.baselines.last.or(output.baselines.first)
                    } else {
                        output.baselines.first.or(output.baselines.last)
                    };
                    baseline.map(|baseline| {
                        let baseline = if is_scroll_container {
                            baseline.clamp(0.0, output.size.height)
                        } else {
                            baseline
                        };
                        (margin.top + baseline) * scale
                    })
                } else {
                    None
                };
                let margin_box_height = margin.top + margin.bottom + output.size.height;
                ibox.height = if ibox.baseline.is_some() {
                    (margin_box_height * scale).min(f32::MAX)
                } else {
                    (margin_box_height.max(0.0) * scale).min(f32::MAX)
                };
            });
        }

        let text_indent = self
            .styles
            .primary_styles(node_id)
            .map_or_else(GenericTextIndent::zero, |s| s.slow_clone_text_indent());
        let indent_options = IndentOptions {
            each_line: text_indent.each_line,
            hanging: text_indent.hanging,
        };
        let drop_down = inline_layout
            .labels_width
            .zip(self.styles.primary_styles(node_id))
            .map(|(labels_width, style)| {
                let labels_width = if self.childless == Some(node_id) {
                    0.0
                } else {
                    labels_width / scale
                };
                DropDownBox::new(labels_width, &style)
            });
        let start_inset = drop_down.map_or(0.0, |drop_down| drop_down.start_inset);
        inline_layout.layout.set_text_indent(
            crate::stylo_taffy::convert::saturating_px(
                (start_inset + text_indent.length.resolve(CSSPixelLength::new(0.0)).px()) * scale,
            ),
            indent_options,
        );

        let pbw = container_pb.horizontal_components().sum();
        let width = known_dimensions
            .width
            .map_or_else(
                || {
                    let content_sizes = inline_layout.layout.calculate_content_widths();
                    let (min_content_width, max_content_width) = match drop_down {
                        Some(drop_down) => (drop_down.width, drop_down.width),
                        None => (content_sizes.min / scale, content_sizes.max / scale),
                    };

                    let float_width = match available_space.width {
                        AvailableSpace::MinContent => {
                            let mut width: f32 = 0.0;
                            for ibox in inline_layout.layout.floated_boxes() {
                                let node_id = inline_layout.boxes[ibox.id as usize].node_id;
                                let (width_style, margin) = {
                                    let style = self.child_layout_style(&self.nodes[node_id]);
                                    (
                                        style.size().width,
                                        style.margin().resolve_or_zero(
                                            inputs.parent_size,
                                            resolve_calc_value,
                                        ),
                                    )
                                };

                                let output = self.compute_child_layout(
                                    crate::taffy_node_id(node_id),
                                    float_box_inputs(width_style, margin, child_inputs),
                                );
                                width = width.max(output.size.width + margin.left + margin.right);
                            }

                            width
                        }
                        AvailableSpace::MaxContent | AvailableSpace::Definite(_) => {
                            let mut left_band: f32 = 0.0;
                            let mut right_band: f32 = 0.0;
                            let mut width: f32 = 0.0;
                            for ibox in inline_layout.layout.floated_boxes() {
                                let node_id = inline_layout.boxes[ibox.id as usize].node_id;
                                let (float, clear, width_style, margin) = {
                                    let style = self.child_layout_style(&self.nodes[node_id]);
                                    (
                                        style.float(),
                                        style.clear(),
                                        style.size().width,
                                        style.margin().resolve_or_zero(
                                            inputs.parent_size,
                                            resolve_calc_value,
                                        ),
                                    )
                                };

                                if matches!(clear, Clear::Left | Clear::Both) {
                                    left_band = 0.0;
                                }
                                if matches!(clear, Clear::Right | Clear::Both) {
                                    right_band = 0.0;
                                }

                                let output = self.compute_child_layout(
                                    crate::taffy_node_id(node_id),
                                    float_box_inputs(width_style, margin, child_inputs),
                                );
                                let box_width = output.size.width + margin.left + margin.right;

                                match float {
                                    Float::Left => left_band += box_width,
                                    Float::Right => right_band += box_width,
                                    Float::None => {}
                                }
                                width = width.max(left_band + right_band);
                            }

                            width
                        }
                    };

                    let computed_width = match available_space.width {
                        AvailableSpace::MinContent => min_content_width.max(float_width),
                        AvailableSpace::MaxContent => max_content_width + float_width,
                        AvailableSpace::Definite(limit) => limit
                            .min(max_content_width + float_width)
                            .max(min_content_width),
                    };

                    node_size
                        .width
                        .unwrap_or(computed_width + pbw)
                        .max(computed_width)
                        .maybe_clamp(node_min_size.width, node_max_size.width)
                        - pbw
                },
                |border_box_width| border_box_width - pbw,
            )
            .max(0.0);

        let is_bfc_root = block_ctx.is_bfc_root();
        if is_bfc_root {
            block_ctx.set_width(width + pbw);
        }

        let outer_block_ctx = block_ctx;
        let mut block_ctx = outer_block_ctx.sub_context(
            container_pb.top,
            FloatInsets::new(container_pb.left, container_pb.right),
        );

        if horizontal_measure {
            for (index, saved) in saved_inline_boxes.into_iter().enumerate() {
                inline_layout.layout.edit_inline_box(index, |ibox| {
                    ibox.width = saved.width;
                    ibox.height = saved.height;
                    ibox.baseline = saved.baseline;
                });
            }
            self.layout
                .set_inline_layout_data(node_id, Some(inline_layout));

            let measured_size = inputs
                .known_dimensions
                .unwrap_or(taffy::Size { width, height: 0.0 });

            let clamped_size = inputs
                .known_dimensions
                .or(node_size)
                .unwrap_or(measured_size + content_box_inset.sum_axes())
                .maybe_clamp(node_min_size, node_max_size)
                .maybe_max(container_pb.sum_axes().map(Some));

            return LayoutOutput::from_outer_size(clamped_size);
        }

        let resolved_text_indent = text_indent
            .length
            .resolve(CSSPixelLength::new(width.max(0.0)))
            .px();
        inline_layout.layout.set_text_indent(
            crate::stylo_taffy::convert::saturating_px(
                (start_inset + resolved_text_indent) * scale,
            ),
            indent_options,
        );

        let device_width = width * scale;
        let max_advance = {
            let max_content_width = inline_layout.layout.calculate_content_widths().max;
            let fit_width = device_width.max(max_content_width);
            let rounding_error = (fit_width + pbw * scale).abs() * 8.0 * f32::EPSILON;
            if (max_content_width - device_width).abs() <= rounding_error {
                fit_width + rounding_error
            } else {
                device_width
            }
        };
        let slack = max_advance - device_width;

        let (alignment, last_line_alignment) = self.styles.primary_styles(node_id).map_or(
            (parley::layout::Alignment::Start, None),
            |s| {
                (
                    stylo_to_parley::text_align(s.clone_text_align()),
                    stylo_to_parley::text_align_last(s.clone_text_align_last()),
                )
            },
        );

        // https://drafts.csswg.org/css-text-3/#justify-limits
        let last_line_alignment = match last_line_alignment {
            Some(parley::layout::Alignment::Justify)
                if !inline_layout.text.contains([' ', '\u{a0}']) =>
            {
                Some(parley::layout::Alignment::Center)
            }
            alignment => alignment,
        };

        inline_layout.layout.set_alignment(
            alignment,
            AlignmentOptions {
                align_when_overflowing: false,
                last_line_alignment,
            },
        );

        let mut oof_candidates = OofCandidates::new();

        let mut line_bottoms = [0.0f64; 2];
        let mut line_count_so_far = 0usize;

        let is_rtl = inline_layout.layout.is_rtl();
        let line_limit = clamp.as_ref().and_then(|clamp| clamp.line_limit());
        let has_boxes_after = line_limit.is_some()
            && clamp
                .as_ref()
                .is_some_and(|clamp| self.has_boxes_after(clamp.container, node_id));
        let mut ellipsis = line_limit
            .filter(|&limit| limit > 0)
            .and(clamp.as_ref())
            .and_then(|clamp| self.block_ellipsis_text(clamp.container, node_id, scale));
        let ellipsis_width = ellipsis.as_ref().map_or(0.0, parley::Layout::width);
        let mut clamp_phase = match line_limit {
            None => ClampPhase::Unlimited,
            Some(0) => ClampPhase::Clamped {
                limit: 0,
                placed_floats: SmallVec::new(),
                end: ClampedEnd::ZERO,
            },
            Some(limit) => ClampPhase::Counting {
                limit,
                last_line: None,
                placed_floats: SmallVec::new(),
            },
        };
        let mut clamped_slot = None;

        {
            let wraps = self.styles.primary_styles(node_id).is_none_or(|s| {
                s.clone_text_wrap_mode() == stylo_to_parley::stylo::TextWrapMode::Wrap
            });
            let mut breaker = inline_layout.layout.break_lines();
            let mut line_slot = block_ctx.find_content_slot(0.0, 0.0, Clear::None, None);
            let mut has_active_floats = line_slot.segment_id.is_some();
            let mut pending_floats: Vec<PendingFloat> = Vec::new();
            let state = breaker.state_mut();
            state.set_layout_max_advance(max_advance);
            set_line_slot(state, &line_slot, scale, slack);

            let mut line_start_state = has_active_floats.then(|| breaker.state().clone());
            if let ClampPhase::Counting {
                limit: 1,
                last_line,
                ..
            } = &mut clamp_phase
            {
                *last_line = Some(Box::new(breaker.state().clone()));
            }

            loop {
                let Some(yield_data) = breaker.break_next() else {
                    if let ClampPhase::LookingForLine {
                        resume,
                        passed_float: true,
                        ..
                    } = clamp_phase
                    {
                        breaker.revert_to(*resume);
                        clamp_phase = ClampPhase::Unlimited;
                        continue;
                    }
                    break;
                };
                match yield_data {
                    YieldData::LineBreak(line_break_data) => {
                        if let Some(saved_state) = line_start_state.take()
                            && let Some(retry_slot) = retry_line_slot(
                                &block_ctx,
                                &line_slot,
                                &line_break_data,
                                wraps,
                                scale,
                            )
                        {
                            pending_floats.clear();
                            line_slot = retry_slot;
                            has_active_floats = line_slot.segment_id.is_some();
                            breaker.revert_to(saved_state);
                            set_line_slot(breaker.state_mut(), &line_slot, scale, slack);
                            if clamp_phase.is_last_line(line_count_so_far) {
                                reserve_ellipsis(breaker.state_mut(), ellipsis_width, is_rtl);
                            }
                            line_start_state = has_active_floats.then(|| breaker.state().clone());
                            continue;
                        }

                        // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
                        let is_phantom = line_break_data.reason == BreakReason::None
                            && line_break_data.metrics.advance <= 0.0
                            && inline_layout.text.ends_with(is_segment_break);
                        clamp_phase = match clamp_phase {
                            ClampPhase::Counting {
                                limit,
                                last_line: Some(state),
                                placed_floats,
                            } if has_boxes_after
                                && !is_phantom
                                && line_count_so_far + 1 == limit =>
                            {
                                breaker.revert_to(*state);
                                ClampPhase::Clamped {
                                    limit,
                                    placed_floats,
                                    end: ClampedEnd::ZERO,
                                }
                            }
                            ClampPhase::LookingForLine {
                                limit,
                                last_line: state,
                                placed_floats,
                                ..
                            } if !is_phantom => {
                                breaker.revert_to(*state);
                                line_count_so_far = limit - 1;
                                ClampPhase::Clamped {
                                    limit,
                                    placed_floats,
                                    end: ClampedEnd::ZERO,
                                }
                            }
                            ClampPhase::LookingForLine { resume, .. } => {
                                breaker.revert_to(*resume);
                                clamp_phase = ClampPhase::Unlimited;
                                continue;
                            }
                            ClampPhase::Clamped {
                                limit,
                                placed_floats,
                                ..
                            } if line_count_so_far + 1 == limit => {
                                let metrics = &line_break_data.metrics;
                                let state = breaker.state();
                                let overflows = metrics.advance - metrics.hanging_advance
                                    > state.line_max_advance() + FIT_TOLERANCE * scale;
                                clamped_slot = Some(line_slot);
                                ClampPhase::Clamped {
                                    limit,
                                    placed_floats,
                                    end: ClampedEnd {
                                        top: line_break_data.line_y_start,
                                        bottom: line_break_data.line_y_end,
                                        overflowed: (overflows && ellipsis.is_some()).then(|| {
                                            let start = state.line_x();
                                            Range::from(start..start + state.line_max_advance())
                                        }),
                                    },
                                }
                            }
                            phase => phase,
                        };
                        if clamp_phase.is_last_line(line_count_so_far) && clamped_slot.is_none() {
                            pending_floats.clear();
                            let min_y = breaker.state().line_y() / f64::from(scale);
                            line_slot =
                                block_ctx.find_content_slot(min_y as f32, 0.0, Clear::None, None);
                            has_active_floats = line_slot.segment_id.is_some();
                            set_line_slot(breaker.state_mut(), &line_slot, scale, slack);
                            reserve_ellipsis(breaker.state_mut(), ellipsis_width, is_rtl);
                            line_start_state = has_active_floats.then(|| breaker.state().clone());
                            continue;
                        }

                        line_bottoms[line_count_so_far % 2] = line_break_data.line_y_end;
                        line_count_so_far += 1;

                        let state = breaker.state_mut();

                        if !pending_floats.is_empty() {
                            let min_y = state.line_y() as f32 / scale;
                            for float in pending_floats.drain(..) {
                                if let ClampPhase::Counting { placed_floats, .. } = &mut clamp_phase
                                {
                                    placed_floats.push(float.node_id);
                                }
                                self.place_inline_float(
                                    &mut block_ctx,
                                    float,
                                    min_y,
                                    container_pb,
                                    &mut oof_candidates,
                                    perform_layout,
                                );
                            }
                            has_active_floats = true;
                        }

                        if has_active_floats {
                            let min_y = state.line_y() / f64::from(scale);
                            line_slot =
                                block_ctx.find_content_slot(min_y as f32, 0.0, Clear::None, None);
                            has_active_floats = line_slot.segment_id.is_some();
                            set_line_slot(state, &line_slot, scale, slack);
                        } else {
                            state.set_line_x(0.0);
                            state.set_line_max_advance(max_advance);
                        }

                        line_start_state = has_active_floats.then(|| breaker.state().clone());
                        clamp_phase = match clamp_phase {
                            ClampPhase::Counting {
                                limit,
                                placed_floats,
                                ..
                            } if line_count_so_far + 1 == limit => ClampPhase::Counting {
                                limit,
                                last_line: Some(Box::new(breaker.state().clone())),
                                placed_floats,
                            },
                            ClampPhase::Counting {
                                limit,
                                last_line: Some(last_line),
                                placed_floats,
                            } if line_count_so_far == limit => ClampPhase::LookingForLine {
                                limit,
                                resume: Box::new(breaker.state().clone()),
                                last_line,
                                placed_floats,
                                passed_float: false,
                            },
                            phase => phase,
                        };
                    }
                    YieldData::MaxHeightExceeded(_data) => {}
                    YieldData::FloatedBox(box_break_data) => {
                        let state = breaker.state_mut();
                        let node_id = inline_layout.boxes[box_break_data.id as usize].node_id;

                        match &mut clamp_phase {
                            ClampPhase::LookingForLine { passed_float, .. } => {
                                *passed_float = true;
                                continue;
                            }
                            ClampPhase::Clamped { placed_floats, .. }
                                if placed_floats.contains(&node_id) =>
                            {
                                continue;
                            }
                            _ => {}
                        }

                        let (direction, clear, width_style, margin) = {
                            let style = self.child_layout_style(&self.nodes[node_id]);
                            let direction = match style.float() {
                                Float::Left => taffy::FloatDirection::Left,
                                Float::Right => taffy::FloatDirection::Right,
                                Float::None => unreachable!(),
                            };
                            (
                                direction,
                                style.clear(),
                                style.size().width,
                                style
                                    .margin()
                                    .resolve_or_zero(inputs.parent_size, resolve_calc_value),
                            )
                        };

                        let output = self.compute_child_layout(
                            crate::taffy_node_id(node_id),
                            float_box_inputs(width_style, margin, child_inputs),
                        );
                        if clamp_phase.is_past_clamp_point(line_count_so_far) {
                            if let Some(clamp) = clamp.as_mut().filter(|_| perform_layout) {
                                clamp.mark(node_id, ClampedKind::InvisibleInInline);
                                let location = taffy::Point {
                                    x: margin.left + container_pb.left,
                                    y: margin.top
                                        + container_pb.top
                                        + state.line_y() as f32 / scale,
                                };
                                let mut candidates = output.oof_candidates;
                                candidates.translate(location);
                                oof_candidates.append(&mut candidates);
                                let layout = self.layout.unrounded_layout_mut(node_id);
                                layout.size = output.size;
                                layout.location = location;
                                layout.margin = margin;
                            }
                            continue;
                        }
                        let float_width = output.size.width + margin.left + margin.right;
                        let float = PendingFloat {
                            node_id,
                            output,
                            margin,
                            direction,
                            clear,
                        };

                        let fits_on_line = pending_floats.is_empty()
                            && (box_break_data.advance <= 0.0
                                || box_break_data.advance + float_width * scale
                                    <= state.line_max_advance() + FIT_TOLERANCE * scale);
                        if fits_on_line {
                            if let ClampPhase::Counting { placed_floats, .. } = &mut clamp_phase {
                                placed_floats.push(node_id);
                            }
                            let min_y = state.line_y() as f32 / scale;
                            self.place_inline_float(
                                &mut block_ctx,
                                float,
                                min_y,
                                container_pb,
                                &mut oof_candidates,
                                perform_layout,
                            );

                            let min_y = state.line_y() / f64::from(scale);
                            line_slot =
                                block_ctx.find_content_slot(min_y as f32, 0.0, Clear::None, None);
                            has_active_floats = line_slot.segment_id.is_some();
                            set_line_slot(state, &line_slot, scale, slack);
                            if clamp_phase.is_last_line(line_count_so_far) {
                                reserve_ellipsis(state, ellipsis_width, is_rtl);
                            }

                            line_start_state = (has_active_floats && box_break_data.advance <= 0.0)
                                .then(|| breaker.state().clone());
                        } else {
                            pending_floats.push(float);
                        }
                    }
                }
            }
            breaker.finish();
        }

        let clamped = match clamp_phase {
            ClampPhase::Clamped { limit, end, .. } => Some((limit, end)),
            _ => None,
        };
        let mut is_displaced = false;
        inline_layout.clamped_lines = clamped.map(|(limit, end)| {
            let line = limit
                .checked_sub(1)
                .and_then(|last| inline_layout.layout.get(last));
            let mut cut = None;
            if let (Some(ellipsis), Some(line), Some(slot)) = (&mut ellipsis, line, &clamped_slot) {
                cut = end.overflowed.and_then(|available| {
                    last_fitting_edge(&line, available, is_rtl, FIT_TOLERANCE * scale)
                });
                is_displaced = if end.overflowed.is_some() {
                    cut.is_none()
                } else {
                    line_units(&line).iter().all(Range::is_empty)
                };
                let place = if is_displaced {
                    EllipsisPlace::OnEmptyLine {
                        top: end.top,
                        slot: Range::from(slot.x * scale..(slot.x + slot.width) * scale),
                    }
                } else {
                    EllipsisPlace::After { line: &line, cut }
                };
                place_ellipsis(ellipsis, &place, is_rtl);
            }
            ClampedLines {
                visible_lines: if is_displaced { limit - 1 } else { limit },
                cut,
                ellipsis: ellipsis.take(),
            }
        });
        let displaced_strut = inline_layout
            .clamped_lines
            .as_ref()
            .and_then(|clamped| clamped.ellipsis.as_ref())
            .filter(|_| is_displaced)
            .and_then(|ellipsis| ellipsis.get(0))
            .map(|line| (line.metrics().baseline, line.metrics().line_height));

        let float_height_contribution = block_ctx.floated_content_height_contribution();
        outer_block_ctx.add_child_floated_content_height_contribution(
            container_pb.top + float_height_contribution,
        );

        let has_inline_content =
            !inline_layout.text.is_empty() || inline_layout.layout.inline_boxes().len() > 0;

        let mut height = if has_inline_content {
            inline_layout.layout.height()
        } else {
            0.0
        };

        let line_count = inline_layout.layout.len();
        let mut trailing_empty_line = None;
        if line_count >= 2
            && let (Some(prev_line), Some(last_line)) = (
                inline_layout.layout.get(line_count - 2),
                inline_layout.layout.get(line_count - 1),
            )
            && prev_line.break_reason() == BreakReason::Explicit
            && last_line.text_range().is_empty()
            && last_line.items().next().is_none()
        {
            height -= last_line.metrics().line_height;
            trailing_empty_line = Some(line_count - 1);
        }

        {
            let counted_lines = match inline_layout.layout.get(line_count.wrapping_sub(1)) {
                Some(last_line) if last_line.is_empty() => line_count - 1,
                _ => trailing_empty_line.unwrap_or(line_count),
            };
            if has_inline_content
                && let Some(bottom) = counted_lines
                    .checked_sub(1)
                    .filter(|&last| last < line_count_so_far && last + 2 >= line_count_so_far)
                    .map(|last| line_bottoms[last % 2])
            {
                height = height.max(bottom as f32);
            }
            if let Some(clamp) = &mut clamp {
                clamp.take_lines(clamped.map_or(counted_lines, |(limit, ..)| limit));
            }
        }
        if let Some((_, end)) = clamped {
            // https://drafts.csswg.org/css-overflow-4/#block-ellipsis — a line whose whole content is displaced contains only a strut
            height = displaced_strut.map_or(end.bottom as f32, |(_, line_height)| {
                end.top as f32 + line_height
            });
        }

        let height = height / scale;
        let height = if is_bfc_root && clamped.is_none() {
            height.max(float_height_contribution)
        } else {
            height
        };

        let measured_size = taffy::Size { width, height };

        let content_width = f32_max(width, inline_layout.layout.width() / scale);

        let clamped_size = inputs
            .known_dimensions
            .or(node_size)
            .unwrap_or(measured_size + content_box_inset.sum_axes())
            .maybe_clamp(node_min_size, node_max_size);
        let final_size = Size {
            width: clamped_size.width,
            height: f32_max(
                clamped_size.height,
                aspect_ratio.map_or(0.0, |ratio| clamped_size.width / ratio),
            ),
        }
        .maybe_max(container_pb.sum_axes().map(Some));

        let container_direction = self.nodes[node_id]
            .layout_style(&self.styles, &self.layout)
            .direction();

        let align_content = BlockContainerStyle::align_content(
            &self.nodes[node_id].layout_style(&self.styles, &self.layout),
        );
        let free_space =
            final_size.height - content_box_inset.vertical_axis_sum() - measured_size.height;
        let block_offset = if align_content.keyword() != taffy::AlignContentKeyword::Normal {
            taffy::compute_block_align_content_offset(align_content, free_space)
        } else if self.nodes[node_id]
            .element_data()
            .is_some_and(crate::node::ElementData::is_drop_down_box)
        {
            free_space.max(0.0) / 2.0
        } else {
            0.0
        };
        if perform_layout {
            inline_layout.block_offset = block_offset;
        }
        let line_box_top = container_pb.top + block_offset;

        let mut span_cb_flags = StyleFlags::empty();
        if perform_layout {
            let container_content_size = final_size - content_box_inset.sum_axes();
            for index in 0..inline_layout.relative_inlines.len() {
                let node = &self.nodes[inline_layout.relative_inlines[index].node_id];
                let outer = node
                    .flat_parent(self.nodes)
                    .map_or(taffy::Point::ZERO, |parent| {
                        inline_layout.flow_relative_offset(self.nodes, &self.nodes[parent])
                    });
                let inset = self.relative_inset(node, container_content_size, container_direction);
                inline_layout.relative_inlines[index].offset = outer + inset;
            }

            for float in inline_layout.layout.floated_boxes() {
                let node_id = inline_layout.boxes[float.id as usize].node_id;
                let inset = self.relative_inset(
                    &self.nodes[node_id],
                    container_content_size,
                    container_direction,
                );
                let layout = self.layout.unrounded_layout_mut(node_id);
                layout.location = layout.location + inset;
            }

            if let Some(clamp) = &mut clamp {
                for float in inline_layout.layout.floated_boxes() {
                    let node_id = inline_layout.boxes[float.id as usize].node_id;
                    clamp.mark(node_id, ClampedKind::ClippedFloat);
                }
                if inline_layout.clamped_lines.is_some() {
                    self.hide_boxes_of_clamped_inlines(node_id, &inline_layout, clamp);
                }
            }

            let has_inline_boxes = inline_layout.layout.inline_boxes().len() > 0;
            let lines = has_inline_boxes.then(|| inline_layout.layout.lines());
            let visible_lines = inline_layout
                .clamped_lines
                .as_ref()
                .map_or(usize::MAX, |clamped| clamped.visible_lines);
            let last_line_cut = inline_layout
                .clamped_lines
                .as_ref()
                .and_then(|clamped| clamped.cut);
            for (line_index, line) in lines.into_iter().flatten().enumerate() {
                for item in line.items() {
                    if let parley::layout::PositionedLayoutItem::InlineBox(ibox) = item {
                        let InlineLayoutBox { node_id, kind, .. } =
                            inline_layout.boxes[ibox.id as usize];
                        if kind != InlineLayoutBoxKind::Inline {
                            continue;
                        }
                        let is_past_cut = line_index + 1 == visible_lines
                            && last_line_cut.is_some_and(|cut| {
                                if is_rtl { ibox.x < cut } else { ibox.x >= cut }
                            });
                        if (line_index >= visible_lines || is_past_cut)
                            && let Some(clamp) = &mut clamp
                        {
                            clamp.mark(node_id, ClampedKind::InvisibleInInline);
                        }
                        let node = &self.nodes[node_id];
                        let style = self.child_layout_style(node);
                        let padding = style
                            .padding()
                            .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);
                        let border = style
                            .border()
                            .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);
                        let margin = style
                            .margin()
                            .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);

                        drop(style);
                        let inset_offset =
                            self.relative_inset(node, container_content_size, container_direction);
                        let relative_offset =
                            node.flat_parent(self.nodes)
                                .map_or(taffy::Point::ZERO, |parent| {
                                    inline_layout
                                        .flow_relative_offset(self.nodes, &self.nodes[parent])
                                });
                        let width_style = self.child_layout_style(node).size().width;
                        let box_inputs = inline_box_inputs(width_style, margin, child_inputs);

                        let mut output =
                            self.compute_child_layout(crate::taffy_node_id(node_id), box_inputs);
                        let size = output.size;
                        let layout = self.layout.unrounded_layout_mut(node_id);
                        layout.size = size;
                        layout.scrollable_overflow_rect = output.scrollable_overflow_rect;
                        layout.location.x = (ibox.x / scale)
                            + margin.left
                            + container_pb.left
                            + inset_offset.x
                            + relative_offset.x;
                        layout.location.y = (ibox.y / scale)
                            + margin.top
                            + line_box_top
                            + inset_offset.y
                            + relative_offset.y;
                        layout.padding = padding; //.map(|p| p / scale);
                        layout.border = border; //.map(|p| p / scale);
                        layout.margin = margin;

                        if !output.oof_candidates.is_empty() {
                            let location = layout.location;
                            output.oof_candidates.translate(location);
                            oof_candidates.append(&mut output.oof_candidates);
                        }
                    }
                }
            }

            let mut preceding_inline_index = None;
            for (order, inline_box) in inline_layout.boxes.iter().enumerate() {
                if let InlineLayoutBoxKind::Edge(_) = inline_box.kind {
                    continue;
                }
                span_cb_flags |= self.inline_span_cb_flags(node_id, inline_box.node_id);
                if inline_box.kind == InlineLayoutBoxKind::Inline {
                    preceding_inline_index = Some(inline_box.text_index);
                    continue;
                }
                let style = self.child_layout_style(&self.nodes[inline_box.node_id]);
                if inline_box.kind == InlineLayoutBoxKind::Floated {
                    let padding = style
                        .padding()
                        .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);
                    let border = style
                        .border()
                        .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);
                    let margin = style
                        .margin()
                        .resolve_or_zero(child_inputs.parent_size, resolve_calc_value);
                    drop(style);
                    let layout = self.layout.unrounded_layout_mut(inline_box.node_id);
                    layout.padding = padding;
                    layout.border = border;
                    layout.margin = margin;
                    continue;
                }

                let position = style.position();
                let item_direction = style.direction();
                let justify_self =
                    OofItemStyle::justify_self(&style).unwrap_or(taffy::AlignItems::NORMAL);
                let align_self =
                    OofItemStyle::align_self(&style).unwrap_or(taffy::AlignItems::NORMAL);

                let is_inline_level =
                    style.style.get_box().original_display.outside() == DisplayOutside::Inline;

                drop(style);

                let Some((line, caret_x)) =
                    inline_layout.layout.primary_caret(inline_box.text_index)
                else {
                    continue;
                };
                let line_has_in_flow_content = !is_inline_level
                    && (preceding_inline_index
                        .is_some_and(|index| line.text_range().contains(&index))
                        || line.runs().any(|run| {
                            run.text_range().start < inline_box.text_index && run.advance() > 0.0
                        }));

                // https://www.w3.org/TR/css-position-3/#staticpos-rect
                let line_metrics = line.metrics();
                let line_top = (line_metrics.block_min_coord / scale) + line_box_top;
                let line_bottom = (line_metrics.block_max_coord / scale) + line_box_top;
                let (inline_area, block_area) = if is_inline_level {
                    let x = (caret_x / scale) + container_pb.left;
                    (
                        taffy::Line { start: x, end: x },
                        taffy::Line {
                            start: line_top,
                            end: line_bottom,
                        },
                    )
                } else {
                    let y = if line_has_in_flow_content {
                        line_bottom
                    } else {
                        line_top
                    };
                    (
                        taffy::Line {
                            start: container_pb.left,
                            end: final_size.width - container_pb.right,
                        },
                        taffy::Line { start: y, end: y },
                    )
                };

                oof_candidates.push(OofCandidate {
                    node: crate::taffy_node_id(inline_box.node_id),
                    order: order as u32,
                    position,
                    static_position: taffy::Point {
                        x: AxisStaticPosition::from_alignment(
                            justify_self.resolve_self_relative(
                                item_direction,
                                container_direction,
                                true,
                            ),
                            inline_area,
                            container_direction.is_rtl(),
                        ),
                        y: AxisStaticPosition::from_alignment(
                            align_self.resolve_self_relative(
                                item_direction,
                                container_direction,
                                false,
                            ),
                            block_area,
                            false,
                        ),
                    },
                });
            }
        }

        let line_baseline =
            |line: parley::Line<'_, _>| (line.metrics().baseline / scale) + line_box_top;
        let displaced_baseline =
            displaced_strut.map(|(baseline, _)| baseline / scale + line_box_top);
        let exports_baseline = has_inline_content && !suppresses_baseline;
        let first_baseline = exports_baseline
            .then(|| match clamped {
                Some((0, _)) => None,
                Some((1, _)) if displaced_baseline.is_some() => displaced_baseline,
                _ => inline_layout.layout.lines().next().map(line_baseline),
            })
            .flatten();
        let last_line_index = clamped
            .map(|(limit, ..)| limit)
            .or(trailing_empty_line)
            .unwrap_or(line_count)
            .checked_sub(1);
        let last_baseline = exports_baseline
            .then(|| {
                displaced_baseline.or_else(|| {
                    last_line_index
                        .and_then(|i| inline_layout.layout.get(i))
                        .map(line_baseline)
                })
            })
            .flatten();

        // https://drafts.csswg.org/css-overflow-3/#scrollable
        let inline_boxes_extent = if perform_layout {
            inline_layout.span_cb_flags = span_cb_flags;
            let fragments = InlineFragments {
                tree: self.nodes,
                styles: &self.styles,
                layout: &self.layout,
                root: &self.nodes[node_id],
                text: &inline_layout,
            };
            fragments
                .line_boxes(|node| inline_layout.flow_relative_offset(self.nodes, node))
                .into_iter()
                .map(|(_, rect)| rect)
                .reduce(|bounds, rect| taffy::Rect {
                    left: bounds.left.min(rect.left),
                    top: bounds.top.min(rect.top),
                    right: bounds.right.max(rect.right),
                    bottom: bounds.bottom.max(rect.bottom),
                })
        } else {
            None
        };

        if let Some((layout, clamped_lines)) = saved_layout {
            inline_layout.layout = layout;
            inline_layout.clamped_lines = clamped_lines;
        }
        self.layout
            .set_inline_layout_data(node_id, Some(inline_layout));

        let oof_position_inset = taffy::Rect {
            left: border.left,
            right: border.right + scrollbar_gutter.x,
            top: border.top,
            bottom: border.bottom + scrollbar_gutter.y,
        };

        LayoutOutput {
            size: final_size,
            scrollable_overflow_rect: {
                let content_extent = taffy::Size {
                    width: content_width,
                    height: measured_size.height,
                } + padding.sum_axes();
                let mut rect = taffy::Rect {
                    left: 0.0,
                    right: content_extent.width,
                    top: 0.0,
                    bottom: content_extent.height + block_offset.max(0.0),
                };
                if let Some(extent) = inline_boxes_extent {
                    rect.left = rect.left.min(extent.left + padding.left);
                    rect.top = rect.top.min(extent.top + padding.top);
                    rect.right = rect.right.max(extent.right + padding.left);
                    rect.bottom = rect.bottom.max(extent.bottom + padding.top);
                }
                let client_width =
                    final_size.width - border.left - border.right - scrollbar_gutter.x;
                let is_rtl = container_direction.is_rtl();
                if is_rtl {
                    rect.left = (client_width - rect.right).min(0.0);
                    rect.right = client_width.max(0.0);
                }
                if is_scroll_container {
                    rect.left = if is_rtl { rect.left } else { 0.0 };
                    rect.top = 0.0;
                }
                taffy::ScrollableOverflow::new(
                    rect,
                    taffy::Point {
                        x: is_scroll_container && is_rtl,
                        y: false,
                    },
                )
            },
            baselines: taffy::Baselines {
                first: first_baseline,
                last: last_baseline,
            },
            top_margin: CollapsibleMarginSet::ZERO,
            bottom_margin: CollapsibleMarginSet::ZERO,
            margins_can_collapse_through: !has_styles_preventing_being_collapsed_through
                && final_size.height == 0.0
                && measured_size.height == 0.0,
            oof_candidates,
            oof_positioning_area: Some(OofPositioningArea {
                size: final_size - oof_position_inset.sum_axes(),
                offset: Point {
                    x: oof_position_inset.left,
                    y: oof_position_inset.top,
                },
            }),
        }
    }
}

/// <https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/core/layout/layout_box.cc>
#[derive(Debug, Clone, Copy)]
struct DropDownBox {
    width: f32,
    start_inset: f32,
}

impl DropDownBox {
    fn new(labels_width: f32, style: &ComputedValues) -> Self {
        let zoom = if style.get_box().appearance == Appearance::None {
            0.0
        } else {
            style.effective_zoom.value()
        };
        Self {
            width: labels_width.ceil() + 20.0 * zoom,
            start_inset: 4.0 * zoom,
        }
    }
}

#[inline]
fn f32_max(a: f32, b: f32) -> f32 {
    a.max(b)
}
