use dom::{NodeId, NodeMap};
use parley::PositionedLayoutItem;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use style::line_clamp::{LineClamp, block_ellipsis, line_clamp};
use taffy::{
    BlockContext, CollapsibleMarginSet, CoreStyle as _, LayoutInput, LayoutOutput, MaybeMath as _,
    MaybeResolve as _, RequestedAxis, ResolveOrZero as _, RunMode, ScrollableOverflow, Size,
    SizingMode, compute_cached_layout,
};

use super::{LayoutPassState, dom_node_id, resolve_calc_value};
use crate::node::{InlineLayoutBoxKind, TextLayout};
use crate::parley_web::{InlineBuilder, InlineBuilderScratch};
use crate::stylo_taffy::CopyStyleGetters;
use crate::text::parley::{TextBrush, stylo_to_parley};
use crate::{LayoutNodeExt as _, LayoutTable};

/// <https://drafts.csswg.org/css-overflow-4/#valdef-continue-collapse>
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClampedKind {
    InvisibleBlock,
    InvisibleInInline,
    ClippedFloat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClampedBox {
    node_id: NodeId,
    kind: ClampedKind,
}

#[derive(Default)]
pub(crate) struct ClampedBoxes {
    of_container: NodeMap<Vec<ClampedBox>>,
    by_node: NodeMap<(ClampedKind, NodeId)>,
}

impl ClampedBoxes {
    fn kind(&self, node_id: NodeId) -> Option<ClampedKind> {
        self.by_node.get(node_id).map(|&(kind, _)| kind)
    }

    pub(crate) fn is_invisible(&self, node_id: NodeId) -> bool {
        self.kind(node_id)
            .is_some_and(|kind| kind != ClampedKind::ClippedFloat)
    }

    pub(crate) fn is_invisible_block(&self, node_id: NodeId) -> bool {
        self.kind(node_id) == Some(ClampedKind::InvisibleBlock)
    }

    fn container_clipping_float(&self, node_id: NodeId) -> Option<NodeId> {
        self.by_node
            .get(node_id)
            .filter(|(kind, _)| *kind == ClampedKind::ClippedFloat)
            .map(|&(_, container)| container)
    }

    fn of(&self, container: NodeId) -> &[ClampedBox] {
        self.of_container.get(container).map_or(&[], Vec::as_slice)
    }

    fn replace(&mut self, container: NodeId, boxes: Vec<ClampedBox>) -> bool {
        let old = self.of_container.remove(container).unwrap_or_default();
        for clamped in &old {
            self.by_node.remove(clamped.node_id);
        }
        for clamped in &boxes {
            self.by_node
                .insert(clamped.node_id, (clamped.kind, container));
        }
        let blocks = |boxes: &[ClampedBox]| -> Vec<NodeId> {
            boxes
                .iter()
                .filter(|clamped| clamped.kind == ClampedKind::InvisibleBlock)
                .map(|clamped| clamped.node_id)
                .collect()
        };
        let has_new_blocks = blocks(&old) != blocks(&boxes);
        if !boxes.is_empty() {
            self.of_container.insert(container, boxes);
        }
        has_new_blocks
    }

    pub(crate) fn remove(&mut self, node_id: NodeId) {
        self.replace(node_id, Vec::new());
        self.by_node.remove(node_id);
    }

    pub(crate) fn clear(&mut self) {
        self.of_container.clear();
        self.by_node.clear();
    }
}

/// <https://drafts.csswg.org/css-overflow-4/#clamp-point>
#[derive(Debug)]
pub(crate) struct ActiveLineClamp {
    pub(crate) container: NodeId,
    lines_left: Option<usize>,
    units_left: Option<usize>,
    units: usize,
    last_box: Option<NodeId>,
    boxes: Vec<ClampedBox>,
}

impl ActiveLineClamp {
    fn new(container: NodeId, lines: Option<usize>, units: Option<usize>) -> Self {
        Self {
            container,
            lines_left: lines,
            units_left: units,
            units: 0,
            last_box: None,
            boxes: Vec::new(),
        }
    }

    pub(crate) fn line_limit(&self) -> Option<usize> {
        match (self.lines_left, self.units_left) {
            (Some(lines), Some(units)) => Some(lines.min(units)),
            (lines, units) => lines.or(units),
        }
    }

    fn is_spent(&self) -> bool {
        self.line_limit() == Some(0)
    }

    pub(crate) fn take_lines(&mut self, count: usize) {
        self.lines_left = self.lines_left.map(|left| left.saturating_sub(count));
        self.units_left = self.units_left.map(|left| left.saturating_sub(count));
        self.units += count;
    }

    fn take_box(&mut self, node_id: NodeId) {
        if self.last_box.replace(node_id) != Some(node_id) {
            self.units_left = self.units_left.map(|left| left.saturating_sub(1));
            self.units += 1;
        }
    }

    pub(crate) fn mark(&mut self, node_id: NodeId, kind: ClampedKind) {
        if !self.boxes.iter().any(|clamped| clamped.node_id == node_id) {
            self.boxes.push(ClampedBox { node_id, kind });
        }
    }
}

struct StyledBlockSizes {
    size: Option<f32>,
    min: Option<f32>,
    max: Option<f32>,
}

impl LayoutTable {
    // https://drafts.csswg.org/css-overflow-4/#valdef-continue-collapse — floats are clipped to the block-end content edge
    pub(crate) fn line_clamp_float_clip(&self, node_id: NodeId) -> Option<taffy::Rect<f32>> {
        let container = self.clamped_boxes().container_clipping_float(node_id)?;
        let layout = self.final_layout(container);
        let mut origin = taffy::Point::ZERO;
        let mut current = self.containing_block(node_id)?;
        while current != container {
            origin = origin + self.painted_location(current);
            current = self.containing_block(current)?;
        }
        let mut clip = taffy::Rect {
            left: f32::NEG_INFINITY,
            right: f32::INFINITY,
            top: f32::NEG_INFINITY,
            bottom: f32::INFINITY,
        };
        let wm = self.layout_data(container).writing_mode;
        if !wm.is_vertical() {
            clip.bottom =
                layout.size.height - layout.border.bottom - layout.padding.bottom - origin.y;
        } else if wm.is_vertical_lr() {
            clip.right = layout.size.width - layout.border.right - layout.padding.right - origin.x;
        } else {
            clip.left = layout.border.left + layout.padding.left - origin.x;
        }
        Some(clip)
    }
}

const FIT_TOLERANCE: f32 = 0.01;
const MAX_PASSES: usize = 3;

impl LayoutPassState<'_> {
    pub(crate) fn line_clamp_of(&self, node_id: NodeId) -> Option<LineClamp> {
        line_clamp(&*self.styles.primary_styles(node_id)?)
    }

    // https://drafts.csswg.org/css-overflow-4/#continue
    pub(crate) fn compute_line_clamp_container(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        clamp: LineClamp,
    ) -> LayoutOutput {
        let container = dom_node_id(node_id);
        let measured_over = (inputs.run_mode != RunMode::PerformLayout)
            .then(|| self.layout.clamped_boxes().of(container).to_vec());
        let units = clamp
            .by_block_size
            .then(|| self.units_that_fit(node_id, inputs, clamp.lines))
            .flatten();
        let (output, _) = self.compute_clamped(node_id, inputs, clamp.lines, units);
        if let Some(boxes) = measured_over {
            self.layout.clamped_boxes_mut().replace(container, boxes);
        }
        output
    }

    pub(crate) fn forget_line_clamp(&mut self, node_id: NodeId) {
        if !self.layout.clamped_boxes().of(node_id).is_empty() {
            self.layout.clamped_boxes_mut().replace(node_id, Vec::new());
        }
    }

    fn compute_clamped(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        lines: Option<usize>,
        units: Option<usize>,
    ) -> (LayoutOutput, usize) {
        let container = dom_node_id(node_id);
        let mut passes = 0;
        loop {
            passes += 1;
            self.line_clamp = Some(ActiveLineClamp::new(container, lines, units));
            let output = self.compute_flow_layout(node_id, inputs, None);
            let clamp = self.line_clamp.take().unwrap();
            let has_new_blocks = self
                .layout
                .clamped_boxes_mut()
                .replace(container, clamp.boxes);
            if !has_new_blocks || passes == MAX_PASSES {
                return (output, clamp.units);
            }
        }
    }

    // https://drafts.csswg.org/css-overflow-4/#valdef-max-lines-auto
    fn units_that_fit(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        lines: Option<usize>,
    ) -> Option<usize> {
        let limit = self.definite_block_size(dom_node_id(node_id), inputs)? + FIT_TOLERANCE;
        let measure = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Both,
            ..inputs
        };
        let width = self
            .compute_clamped(node_id, measure, lines, None)
            .0
            .size
            .width;
        let unlimited = LayoutInput {
            sizing_mode: SizingMode::ContentSize,
            known_dimensions: Size {
                width: Some(width),
                height: None,
            },
            ..measure
        };
        let outer = self.natural_height_of.replace(dom_node_id(node_id));
        let (natural, count) = self.compute_clamped(node_id, unlimited, lines, None);
        let units = (count > 0 && natural.size.height > limit).then(|| {
            let (mut fits, mut overflows) = (0, count + 1);
            while overflows - fits > 1 {
                let middle = usize::midpoint(fits, overflows);
                let (clamped, _) = self.compute_clamped(node_id, unlimited, lines, Some(middle));
                if clamped.size.height <= limit {
                    fits = middle;
                } else {
                    overflows = middle;
                }
            }
            fits
        });
        self.natural_height_of = outer;
        units
    }

    fn definite_block_size(&self, node_id: NodeId, inputs: LayoutInput) -> Option<f32> {
        if let Some(height) = inputs.known_dimensions.height {
            return Some(height);
        }
        let StyledBlockSizes { size, min, max } = self.styled_block_sizes(node_id, inputs);
        size.or(max).maybe_min(max).maybe_max(min)
    }

    fn specified_block_size(&self, node_id: NodeId, inputs: LayoutInput) -> Option<f32> {
        if let Some(height) = inputs.known_dimensions.height {
            return Some(height);
        }
        let StyledBlockSizes { size, min, max } = self.styled_block_sizes(node_id, inputs);
        size.maybe_min(max).maybe_max(min)
    }

    fn styled_block_sizes(&self, node_id: NodeId, inputs: LayoutInput) -> StyledBlockSizes {
        let style = self.nodes[node_id].layout_style(&self.styles, &self.layout);
        let resolve = |size: Size<Option<f32>>| {
            let edges = style
                .padding()
                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                + style
                    .border()
                    .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
            let added = if style.box_sizing() == taffy::BoxSizing::ContentBox {
                edges.vertical_axis_sum()
            } else {
                0.0
            };
            size.height.map(|height| height + added)
        };
        let height = resolve(
            style
                .size()
                .maybe_resolve(inputs.parent_size, resolve_calc_value),
        );
        let max = resolve(
            style
                .max_size()
                .maybe_resolve(inputs.parent_size, resolve_calc_value),
        );
        let min = resolve(
            style
                .min_size()
                .maybe_resolve(inputs.parent_size, resolve_calc_value),
        );
        StyledBlockSizes {
            size: height,
            min,
            max,
        }
    }

    // https://drafts.csswg.org/css-overflow-4/#invisible-element — an absolutely positioned box is hidden only if its containing block is past the clamp point
    pub(crate) fn hide_boxes_of_clamped_inlines(
        &self,
        root: NodeId,
        text: &TextLayout,
        clamp: &mut ActiveLineClamp,
    ) {
        let inline_ancestors = |id: NodeId| {
            std::iter::successors(Some(id), |&id| self.nodes[id].flat_parent(self.nodes))
                .take_while(|&id| id != root)
        };
        let owner = |item: &PositionedLayoutItem<'_, TextBrush>| match item {
            PositionedLayoutItem::GlyphRun(run) => run.style().brush.id,
            PositionedLayoutItem::InlineBox(ibox) => text.placed_box(ibox).node_id,
        };
        for placed in &text.boxes {
            if placed.kind != InlineLayoutBoxKind::Absolute {
                continue;
            }
            let containing_inline = inline_ancestors(placed.node_id).skip(1).find(|&id| {
                self.styles
                    .primary_styles(id)
                    .is_some_and(|style| style.clone_position() != Position::Static)
            });
            let is_past_clamp_point = containing_inline.is_some_and(|inline| {
                !text
                    .visible_lines()
                    .flat_map(|line| line.items())
                    .any(|item| inline_ancestors(owner(&item)).any(|id| id == inline))
            });
            if is_past_clamp_point {
                clamp.mark(placed.node_id, ClampedKind::InvisibleInInline);
            }
        }
    }

    pub(crate) fn compute_in_line_clamp(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
        block_ctx: Option<&mut BlockContext<'_>>,
    ) -> LayoutOutput {
        let dom_id = dom_node_id(node_id);
        let measures_width =
            inputs.run_mode == RunMode::ComputeSize && inputs.axis == RequestedAxis::Horizontal;
        let (is_out_of_flow, is_floated) = {
            let style = self.nodes[dom_id].layout_style(&self.styles, &self.layout);
            (
                style.position().is_out_of_flow(),
                taffy::BlockItemStyle::float(&style).is_floated(),
            )
        };
        if is_out_of_flow || measures_width {
            return self.compute_outside_line_clamp(node_id, inputs);
        }
        let mut clamp = self.line_clamp.take().unwrap();
        if clamp.is_spent() {
            clamp.mark(dom_id, ClampedKind::InvisibleBlock);
            self.line_clamp = Some(clamp);
            self.layout.clear_layout_cache(dom_id);
            let output = self.compute_outside_line_clamp(node_id, inputs);
            return without_contribution(output);
        }
        if is_floated {
            clamp.mark(dom_id, ClampedKind::ClippedFloat);
        }
        let is_leaf = !self.nodes[dom_id].flags.is_inline_root()
            && !self
                .layout
                .layout_children(dom_id)
                .unwrap_or(&[])
                .iter()
                .any(|&id| self.is_in_flow_box(id));
        let is_independent = block_ctx.is_none();
        if (is_independent || is_leaf) && !is_floated {
            clamp.take_box(dom_id);
        }
        self.line_clamp = Some(clamp);
        if is_independent {
            return self.compute_outside_line_clamp(node_id, inputs);
        }
        self.layout.clear_layout_cache(dom_id);
        let known_height = (inputs.run_mode == RunMode::ComputeSize)
            .then(|| self.specified_block_size(dom_id, inputs))
            .flatten();
        let Some(height) = known_height else {
            return self.compute_child_layout_internal(node_id, inputs, block_ctx);
        };
        let content_inputs = LayoutInput {
            sizing_mode: SizingMode::ContentSize,
            known_dimensions: Size {
                width: inputs.known_dimensions.width,
                height: None,
            },
            ..inputs
        };
        let output = self.compute_child_layout_internal(node_id, content_inputs, block_ctx);
        LayoutOutput {
            size: Size {
                width: output.size.width,
                height,
            },
            margins_can_collapse_through: output.margins_can_collapse_through && height == 0.0,
            ..output
        }
    }

    fn compute_outside_line_clamp(
        &mut self,
        node_id: taffy::NodeId,
        inputs: LayoutInput,
    ) -> LayoutOutput {
        let clamp = self.line_clamp.take();
        let output = compute_cached_layout(self, node_id, inputs, |tree, node_id, inputs| {
            tree.compute_child_layout_internal(node_id, inputs, None)
        });
        self.line_clamp = clamp;
        output
    }

    // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
    pub(crate) fn has_boxes_after(&self, container: NodeId, last: NodeId) -> bool {
        let mut current = last;
        while current != container {
            let Some(parent) = self.layout.layout_parent(current) else {
                return false;
            };
            let has_box = self
                .layout
                .layout_children(parent)
                .unwrap_or(&[])
                .iter()
                .skip_while(|&&id| id != current)
                .skip(1)
                .any(|&id| self.is_in_flow_box(id));
            if has_box {
                return true;
            }
            current = parent;
        }
        false
    }

    fn is_in_flow_box(&self, node_id: NodeId) -> bool {
        let node = &self.nodes[node_id];
        let is_in_flow = self.styles.primary_styles(node_id).is_none_or(|style| {
            !style::style_is_out_of_flow(&style)
                && style.clone_float() == servo_style::values::computed::Float::None
                && !style.clone_display().is_none()
        });
        let is_phantom = node.flags.is_inline_root()
            && self
                .layout
                .inline_layout_data(node_id)
                .is_none_or(|text| text.text.is_empty());
        is_in_flow && !is_phantom
    }

    // https://drafts.csswg.org/css-overflow-4/#block-ellipsis
    pub(crate) fn block_ellipsis_text(
        &mut self,
        container: NodeId,
        inline_root: NodeId,
        scale: f32,
    ) -> Option<parley::Layout<TextBrush>> {
        let doc = &mut *self.doc.doc;
        let styles = &doc.styles;
        let container_style = styles.primary_styles(container)?;
        let text = block_ellipsis(&container_style)?;
        let root_style = styles.primary_styles(inline_root)?;
        let mut style = stylo_to_parley::style(inline_root, &root_style);
        style.white_space_collapse = parley::WhiteSpaceCollapse::Preserve;
        style.text_wrap_mode = parley::TextWrapMode::NoWrap;
        let mut font_ctx = doc.font_ctx.lock().unwrap();
        let mut scratch = InlineBuilderScratch::default();
        let mut builder = InlineBuilder::new(
            doc.layout_ctx.style_run_builder(&mut font_ctx, scale, true),
            &mut scratch,
            style,
            stylo_to_parley::case_transform(&root_style),
            String::new(),
        );
        builder.set_base_direction(stylo_to_parley::base_direction(
            root_style.clone_direction(),
            root_style.clone_unicode_bidi(),
        ));
        builder.push_text(inline_root.as_u64(), text);
        let mut layout = parley::Layout::new();
        builder.build_into(&mut layout);
        layout.break_all_lines(None);
        Some(layout)
    }
}

// https://drafts.csswg.org/css-overflow-4/#invisible-element
fn without_contribution(output: LayoutOutput) -> LayoutOutput {
    LayoutOutput {
        size: Size {
            width: output.size.width,
            height: 0.0,
        },
        scrollable_overflow_rect: ScrollableOverflow::ZERO,
        baselines: taffy::Baselines::NONE,
        top_margin: CollapsibleMarginSet::ZERO,
        bottom_margin: CollapsibleMarginSet::ZERO,
        margins_can_collapse_through: true,
        ..output
    }
}
